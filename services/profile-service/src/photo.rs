//! A photo of the owner's own beside their name. [`doma_profile::PHOTO`] says why it is a file and no setting.
//!
//! Control Panel cuts it out and hands it over as if it were a value of `account.picture`: a whole path. Nobody here decodes
//! it with the owner's rights. `doma-picture-reader` does that once, for the pixels that the sign-in shows.

use crate::error::{Failure, Result};
use crate::others::place::way;
use crate::own::Outside;
use crate::places::Places;
use crate::upkeep::write_for_all;
use doma_profile::{
    Change, Computers, PHOTO_LARGEST, PHOTO_PIXELS, PHOTO_SIDE, PICTURE_KEY, Profile, check_photo,
    photo_place,
};
use serde_json::Value as Json;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

/// The photo that counts for this computer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Photo {
    /// Relative to the profile's root.
    pub place: String,
    /// 16 digits that are others for another photo.
    pub id: String,
}

impl Photo {
    pub fn of(places: &Places, profile: &Profile, computer: Option<&str>) -> Option<Photo> {
        let place = profile.photo(computer)?;
        let mut bytes = Vec::new();
        let file = std::fs::File::open(places.active().join(&place)).ok()?;
        file.take(PHOTO_LARGEST as u64)
            .read_to_end(&mut bytes)
            .ok()?;
        let id = hex::encode(&Sha256::digest(&bytes)[..8]);
        Some(Photo { place, id })
    }
}

/// Whether a computer has a photo that is only for it.
pub fn is_own(places: &Places, computer: &str) -> bool {
    let place = places.active().join(photo_place(Some(computer)));
    std::fs::symlink_metadata(place).is_ok_and(|about| about.is_file())
}

/// What some changes do to the photos of the profile. Nothing happens before [`Photos::carry_out`].
#[derive(Debug, Default)]
pub struct Photos(BTreeMap<String, Option<Vec<u8>>>);

impl Photos {
    /// Notes what a change does to the photos. Returns whether that was all of it: a photo is no setting, and a drawing is
    /// one.
    pub fn take(&mut self, outside: &Outside, profile: &Profile, change: &Change) -> Result<bool> {
        let (value, computers) = match change {
            Change::Set {
                key,
                value,
                computers,
            } if key == PICTURE_KEY => (Some(value), computers),
            Change::Unset { key, computers } if key == PICTURE_KEY => (None, computers),
            _ => return Ok(false),
        };
        let file = value.and_then(Json::as_str).and_then(|path| match path {
            _ if path.starts_with("~/") => Some((outside.places().at_home(path), path)),
            _ if path.starts_with('/') => Some((PathBuf::from(path), path)),
            _ => None,
        });
        let photo = match file {
            None => None,
            Some((file, named)) => {
                // Before anybody reads it: it can be a film.
                if std::fs::metadata(&file).is_ok_and(|about| about.len() > PHOTO_LARGEST as u64) {
                    return Err(Failure::refused("This photo is too large."));
                }
                let bytes = outside.read(&file, named)?;
                check_photo(&bytes).map_err(Failure::refused)?;
                Some(bytes)
            }
        };
        let is_photo = photo.is_some();
        let known = profile.computers();
        match computers {
            Computers::Only(names) if !known.iter().all(|name| names.contains(name)) => {
                for name in names {
                    self.0.insert(photo_place(Some(name)), photo.clone());
                }
            }
            // For every computer by its name is the same as for all.
            all => {
                if matches!(all, Computers::Only(_)) {
                    let own = known.iter().map(|name| photo_place(Some(name)));
                    self.0.extend(own.map(|place| (place, None)));
                }
                self.0.insert(photo_place(None), photo);
            }
        }
        Ok(is_photo)
    }

    /// Leaves out what is so already. Returns the places where something changes.
    pub fn differ(&mut self, places: &Places) -> Vec<String> {
        self.0.retain(|place, photo| {
            let place = places.active().join(place);
            match std::fs::symlink_metadata(&place) {
                Err(_) => photo.is_some(),
                // Another file may have been put there, or a link, which nobody follows.
                Ok(about) if !about.is_file() || about.len() > PHOTO_LARGEST as u64 => true,
                Ok(_) => std::fs::read(&place).ok() != *photo,
            }
        });
        self.0.keys().cloned().collect()
    }

    pub fn carry_out(self, outside: &Outside) -> Result<()> {
        for (place, photo) in self.0 {
            let path = Path::new(&place);
            let above = path.parent().unwrap_or(Path::new(""));
            let folder = outside.folder(above)?;
            let place = way(&folder, path.file_name().unwrap_or_default());
            match photo {
                Some(bytes) => write(&place, &bytes)?,
                None => std::fs::remove_file(&place).map_err(Failure::io(path))?,
            }
        }
        Ok(())
    }
}

/// The folder is there, and held open.
fn write(place: &Path, bytes: &[u8]) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let folder = place.parent().unwrap_or(Path::new("/"));
    let mut file = tempfile::Builder::new()
        .prefix(".doma-")
        .permissions(std::fs::Permissions::from_mode(0o644))
        .tempfile_in(folder)
        .map_err(Failure::io(place))?;
    file.write_all(bytes)
        .and_then(|()| file.as_file().sync_all())
        .map_err(Failure::io(place))?;
    let done = file.persist(place).map(drop);
    done.map_err(|error| Failure::io(place)(error.error))
}

/// Puts the pixels of a photo beside `greeter.json`, unless they are there already: `known` is what stands in there now.
/// Returns what belongs into it. Whatever is wrong with the file, the greeter then has the drawing.
pub fn for_greeter(
    folder: &Path,
    profile: &Path,
    photo: Option<&Photo>,
    known: Option<&str>,
) -> Option<String> {
    let photo = photo?;
    let pixels = folder.join(PHOTO_PIXELS);
    if known == Some(&photo.id) && pixels.is_file() {
        return Some(photo.id.clone());
    }
    let written = doma_pictures::square(&profile.join(&photo.place), PHOTO_SIDE)
        .map_err(|problem| problem.to_string())
        .and_then(|small| {
            write_for_all(&pixels, small.pixels.as_flattened()).map_err(|e| e.to_string())
        });
    match written {
        Ok(()) => Some(photo.id.clone()),
        Err(why) => {
            tracing::warn!(
                "The sign-in goes on without the photo {}: {why}",
                photo.place
            );
            None
        }
    }
}

/// Takes the pixels away once nobody has a photo any more.
pub fn forget(folder: &Path) {
    let pixels = folder.join(PHOTO_PIXELS);
    if let Err(error) = std::fs::remove_file(&pixels)
        && error.kind() != std::io::ErrorKind::NotFound
    {
        tracing::warn!("{}: {error}", pixels.display());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What reads the pictures of these tests, started by them.
    #[test]
    fn reads_pictures() {
        doma_picture_reader::testing::reader();
    }

    #[test]
    fn the_greeter_gets_pixels_and_nothing_of_the_file() {
        doma_picture_reader::testing::read_here("photo::tests::reads_pictures");
        let folder = tempfile::tempdir().unwrap();
        let (greeter, profile) = (folder.path().join("greeter"), folder.path().join("profile"));
        std::fs::create_dir(&greeter).unwrap();
        std::fs::create_dir(&profile).unwrap();
        let photo = |place: &str, id: &str| Photo {
            place: place.into(),
            id: id.into(),
        };
        let pixels = || std::fs::read(greeter.join(PHOTO_PIXELS)).ok();
        let red = image::RgbImage::from_pixel(8, 8, image::Rgb([200, 10, 20]));
        red.save(profile.join("red.png")).unwrap();
        let red = photo("red.png", "1f");
        let tell = |photo: &Photo, known: Option<&str>| {
            for_greeter(&greeter, &profile, Some(photo), known)
        };
        assert_eq!(tell(&red, None).as_deref(), Some("1f"));
        assert_eq!(pixels().unwrap(), [200, 10, 20, 255].repeat(64));
        // Nobody reads it twice.
        std::fs::write(greeter.join(PHOTO_PIXELS), "as it was").unwrap();
        assert_eq!(tell(&red, Some("1f")).as_deref(), Some("1f"));
        assert_eq!(pixels().unwrap(), b"as it was");
        // Somebody else may have pushed anything to the repository.
        for (name, bytes) in [
            (
                "broken.png",
                &b"\x89PNG\r\n\x1a\nand then something else"[..],
            ),
            ("key.png", b"-----BEGIN OPENSSH PRIVATE KEY-----"),
            ("empty.png", b""),
        ] {
            std::fs::write(profile.join(name), bytes).unwrap();
            assert_eq!(tell(&photo(name, name), None), None, "{name}");
            assert_eq!(pixels().unwrap(), b"as it was");
        }
        // Larger than Doma makes one, and wider than high: its middle, made smaller.
        let wide = image::RgbImage::from_fn(900, 600, |x, _| {
            image::Rgb([if (150..750).contains(&x) { 90 } else { 0 }, 0, 0])
        });
        wide.save(profile.join("wide.png")).unwrap();
        assert!(tell(&photo("wide.png", "2f"), Some("1f")).is_some());
        let bytes = pixels().unwrap();
        let side = (bytes.len() / 4).isqrt();
        assert!(side * side * 4 == bytes.len() && side <= PHOTO_SIDE as usize);
        assert_eq!(bytes[(side / 2 * side + side / 2) * 4], 90);
        forget(&greeter);
        assert_eq!(pixels(), None);
        assert_eq!(for_greeter(&greeter, &profile, None, Some("1f")), None);
    }
}
