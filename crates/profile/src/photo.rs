//! A photo of somebody's own, which stands beside their name instead of one of Doma's drawings.
//!
//! It is no setting, on purpose. Doma 0.2.2 and older refuse a whole profile if `account.picture` has a value that they don't
//! know, and every setting with a new name, too. So the file itself says it: if there is one with this name, it counts. An
//! older Doma has a file there that nobody names, and shows the drawing that was chosen before.

use crate::load::Profile;
use std::path::Path;

/// Where the photo for all computers is, relative to the profile's root. One that is only for one computer has the same
/// place in that computer's folder.
pub const PHOTO: &str = "assets/account-photo.png";

/// How wide and high Doma makes it. That is enough for four times the size at the sign-in.
pub const PHOTO_SIDE: u32 = 256;

/// More than such a photo ever has.
pub const PHOTO_LARGEST: usize = 1 << 20;

/// What the profile service makes of it for the greeter and the lock screen, beside `greeter.json`: a square of pixels, row by
/// row, red, green, blue and opacity. So nobody has to decode anything there.
pub const PHOTO_PIXELS: &str = "photo";

/// The setting with the drawing. Whatever is said about the photo is said under this name.
pub const PICTURE_KEY: &str = "account.picture";

/// The place of a photo, for all computers or for one.
pub fn photo_place(computer: Option<&str>) -> String {
    match computer {
        Some(name) => format!("hosts/{name}/{PHOTO}"),
        None => PHOTO.into(),
    }
}

/// The photo that counts for a computer, relative to the root. What a computer has for itself comes first, and that can be
/// a drawing: `own_drawing` says so.
pub fn photo_in(root: &Path, computer: Option<&str>, own_drawing: bool) -> Option<String> {
    let there = |place: &String| {
        // Not through a link: whoever pushes to a repository can't name another file of this computer.
        std::fs::symlink_metadata(root.join(place)).is_ok_and(|about| about.is_file())
    };
    let own = computer.map(|name| photo_place(Some(name))).filter(there);
    own.or_else(|| Some(photo_place(None)).filter(|place| !own_drawing && there(place)))
}

impl Profile {
    /// The same, from the files of this profile.
    pub fn photo(&self, computer: Option<&str>) -> Option<String> {
        let own_drawing = computer.is_some()
            && self.files.iter().any(|file| {
                file.computer.as_deref() == computer
                    && !file.hardware
                    && file
                        .document
                        .get("account")
                        .and_then(|account| account.get("picture"))
                        .is_some()
            });
        photo_in(&self.root, computer, own_drawing)
    }
}

/// Whether a file can be such a photo: a small square PNG with nothing in it but the picture, so that no place and no date
/// goes along with it. Nothing is decoded here.
pub fn check_photo(bytes: &[u8]) -> Result<(), &'static str> {
    const NOT: &str = "This isn't a photo as Control Panel makes it.";
    /// Everything that is about pixels and colors, and nothing else.
    const FINE: [&[u8]; 7] = [
        b"IHDR", b"PLTE", b"tRNS", b"sRGB", b"gAMA", b"IDAT", b"IEND",
    ];
    if bytes.len() > PHOTO_LARGEST {
        return Err("This photo is too large.");
    }
    let mut rest = bytes.strip_prefix(b"\x89PNG\r\n\x1a\n").ok_or(NOT)?;
    let mut first = true;
    loop {
        let (long, after) = rest.split_first_chunk::<4>().ok_or(NOT)?;
        let (kind, after) = after.split_first_chunk::<4>().ok_or(NOT)?;
        let long = u32::from_be_bytes(*long) as usize;
        // The four bytes after it are its checksum.
        let (inside, after) = after.split_at_checked(long).ok_or(NOT)?;
        let (_, after) = after.split_first_chunk::<4>().ok_or(NOT)?;
        if first != (kind == b"IHDR") || !FINE.contains(&kind.as_slice()) {
            return Err(NOT);
        }
        if first {
            let side = |at: usize| {
                let bytes = inside.get(at..at + 4)?;
                Some(u32::from_be_bytes(bytes.try_into().ok()?))
            };
            let (width, height) = (side(0).ok_or(NOT)?, side(4).ok_or(NOT)?);
            if width != height || !(1..=PHOTO_SIDE).contains(&width) {
                return Err(NOT);
            }
            first = false;
        }
        if kind == b"IEND" {
            return after.is_empty().then_some(()).ok_or(NOT);
        }
        rest = after;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn png(side: (u32, u32), more: &[(&[u8; 4], &[u8])]) -> Vec<u8> {
        let mut bytes = b"\x89PNG\r\n\x1a\n".to_vec();
        let mut part = |kind: &[u8; 4], inside: &[u8]| {
            bytes.extend((inside.len() as u32).to_be_bytes());
            bytes.extend(kind);
            bytes.extend(inside);
            bytes.extend([0; 4]);
        };
        let mut head = [side.0.to_be_bytes(), side.1.to_be_bytes()].concat();
        head.extend([8, 2, 0, 0, 0]);
        part(b"IHDR", &head);
        for (kind, inside) in more {
            part(kind, inside);
        }
        part(b"IDAT", b"pixels");
        part(b"IEND", b"");
        bytes
    }

    #[test]
    fn only_a_small_square_without_notes_is_a_photo() {
        let good = png((256, 256), &[]);
        assert_eq!(check_photo(&good), Ok(()));
        assert_eq!(check_photo(&png((9, 9), &[(b"sRGB", b"\0")])), Ok(()));
        for bad in [
            png((256, 128), &[]),
            png((0, 0), &[]),
            png((512, 512), &[]),
            png((64, 64), &[(b"eXIf", b"where it was taken")]),
            png((64, 64), &[(b"tEXt", b"when")]),
            [good.clone(), b"more".to_vec()].concat(),
            good[..good.len() - 6].to_vec(),
            b"-----BEGIN OPENSSH PRIVATE KEY-----".to_vec(),
            Vec::new(),
        ] {
            assert!(check_photo(&bad).is_err());
        }
        let long = png((64, 64), &[(b"tRNS", &[0; PHOTO_LARGEST])]);
        assert!(check_photo(&long).is_err());
    }

    #[test]
    fn what_a_computer_has_for_itself_comes_first() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        let write = |path: &str, text: &str| {
            fs::create_dir_all(root.join(path).parent().unwrap()).unwrap();
            fs::write(root.join(path), text).unwrap();
        };
        write(
            "doma.toml",
            "schema = 1\nname = \"Studio\"\nbuild = \"1.0\"\n[account]\nname = \"ana\"\npicture = \"cat\"\n",
        );
        write("hosts/desktop/doma.toml", "");
        write(
            "hosts/thinkpad/doma.toml",
            "[account]\npicture = \"duck\"\n",
        );
        let photos = || {
            // The file is nothing that anybody has to know about.
            let profile = Profile::load(root, None).unwrap();
            assert_eq!(profile.notices(Some("desktop")), []);
            assert!(profile.assets(Some("desktop")).is_empty());
            ["desktop", "thinkpad"].map(|name| profile.photo(Some(name)))
        };
        assert_eq!(photos(), [None, None]);
        write(PHOTO, "all");
        assert_eq!(photos(), [Some(PHOTO.into()), None]);
        let own = photo_place(Some("thinkpad"));
        write(&own, "one");
        assert_eq!(photos(), [Some(PHOTO.into()), Some(own.clone())]);
        // A link in a repository leads nowhere.
        fs::remove_file(root.join(PHOTO)).unwrap();
        std::os::unix::fs::symlink(root.join("doma.toml"), root.join(PHOTO)).unwrap();
        assert_eq!(photos(), [None, Some(own)]);
    }
}
