//! Finishes the image of a release that Nix has built: adds the profile that a new computer starts with (docs/INSTALLER.md,
//! "Making an image"). What it adds is described in [`crate::drive`], and `nix/iso/default.nix` says what the folder from Nix holds.

use crate::drive::{self, Manifest, Missing, Stored, hash};
use crate::error::{Error, Kind, Result, at};
use crate::folder::copy_all;
use crate::job::{Job, Meter};
use crate::places::Places;
use crate::programs::Call;
use crate::{cache, words};
use doma_snapshot::bundle::{self, Item, What};
use doma_snapshot::{Computer, Options, Snapshot, Source, resolve_with};
use serde::Deserialize;
use std::ffi::OsStr;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

/// The live system's store, as one file.
const SYSTEM: &str = "nix-store.squashfs";
/// An image is made of blocks of this size.
const BLOCK: u64 = 2048;

/// What goes into an image.
pub struct Contents<'a> {
    /// The folder that Nix has built for the snapshot.
    pub built: &'a Path,
    /// The ID of the snapshot, and its folder.
    pub snapshot: (&'a str, &'a Path),
    /// The profile, as a bundle.
    pub bundle: &'a Path,
}

/// `image.json`
#[derive(Deserialize)]
#[serde(rename_all = "kebab-case")]
struct About {
    platform: String,
    system_bytes: u64,
    caches: Vec<String>,
}

/// Writes the finished image to `to`, which must not exist yet, and returns its SHA-256. `work` is an empty folder on the
/// same disk for what is needed on the way.
///
/// For a lightweight image, it asks the package caches what they have. Everything else goes along.
pub fn finish(contents: &Contents, to: &Path, work: &Path, job: &Job) -> Result<[u8; 32]> {
    let places = Places {
        programs: Some(contents.built.join("bin")),
        work: work.to_owned(),
        ..Places::default()
    };
    if to.exists() {
        return Err(Error::other(format!("{} is there already.", to.display()))
            .with_fix("Choose another name."));
    }
    let list = contents.built.join("image.json");
    let about: About = std::fs::read(&list)
        .map_err(at(&list))
        .and_then(|text| serde_json::from_slice(&text).map_err(|error| odd(&error.to_string())))?;

    let doma = work.join("doma");
    let (id, snapshot) = contents.snapshot;
    let frozen = doma.join("snapshots").join(id);
    copy_all(snapshot, &frozen, |_| !job.is_stopped())?;
    let bundle = doma.join("desktop.doma");
    if std::fs::hard_link(contents.bundle, &bundle).is_err() {
        std::fs::copy(contents.bundle, &bundle).map_err(at(&bundle))?;
    }
    let mut missing: Vec<Missing> = Vec::new();
    let target = contents.built.join("target");
    if target.exists() {
        let live = contents.built.join("live");
        missing = cache::split(&places, &target, &live, &about.caches, &doma, job)?;
    }

    let iso = contents.built.join("doma.iso");
    let mut files = vec![system(&places, &iso, job)?];
    for entry in walkdir::WalkDir::new(&doma).sort_by_file_name() {
        let entry = entry.map_err(|error| Error::other(error.to_string()))?;
        if !entry.file_type().is_file() {
            continue;
        }
        let inside = entry.path().strip_prefix(work).unwrap_or(entry.path());
        let path = inside
            .to_str()
            .ok_or_else(|| odd("a file has a name that isn't text"))?;
        let title = match path {
            _ if entry.path() == bundle => "the desktop",
            _ if entry.path().starts_with(&frozen) => "the setup",
            _ => "a part of the system",
        };
        files.push(stored(entry.path(), path, title, job)?);
    }
    let manifest = Manifest {
        format: drive::FORMAT,
        platform: about.platform,
        snapshot: id.to_owned(),
        system_bytes: about.system_bytes,
        files,
        missing,
        caches: about.caches,
    };
    let list = work.join(drive::LIST);
    let text = serde_json::to_vec(&manifest).map_err(|error| odd(&error.to_string()))?;
    std::fs::write(&list, text).map_err(at(&list))?;

    readable(&doma)?;
    let part = work.join("doma.iso");
    write(&places, &iso, &doma, &part, job)?;
    let mut meter = Meter::new(job, size_of(&part)?);
    meter.text("Checking the image");
    let file = File::open(&part).map_err(at(&part))?;
    let (_, sum) = hash(&file, |bytes| meter.add(bytes))
        .map_err(at(&part))?
        .ok_or_else(Error::cancelled)?;
    file.sync_all().map_err(at(&part))?;
    match std::fs::hard_link(&part, to) {
        Ok(()) => {}
        // Another disk, or one that has no such links.
        Err(error) if error.kind() != std::io::ErrorKind::AlreadyExists => {
            let copied = std::fs::copy(&part, to).and_then(|_| File::open(to)?.sync_all());
            if let Err(error) = copied {
                let _ = std::fs::remove_file(to);
                return Err(at(to)(error));
            }
        }
        Err(error) => return Err(at(to)(error)),
    }
    let mut digest = [0; 32];
    hex::decode_to_slice(sum, &mut digest).map_err(|error| odd(&error.to_string()))?;
    Ok(digest)
}

/// Makes an image from the profile in a folder and from what Nix has built for it, in `built`. Writes it to `to`, which must not
/// exist yet, with its checksum beside it. `work` is an empty folder on the same disk.
///
/// If the folder has a `setup.json`, that is what `built` was made from, and it has to be the setup that the profile leads to.
pub fn from_folder(profile: &Path, built: &Path, to: &Path, work: &Path, job: &Job) -> Result<()> {
    let (snapshot, bundle) = freeze(profile, work, job)?;
    let contents = Contents {
        built,
        snapshot: (&snapshot.id, &snapshot.folder),
        bundle: &bundle,
    };
    let folder = work.join("image");
    std::fs::create_dir(&folder).map_err(at(&folder))?;
    let digest = hex::encode(finish(&contents, to, &folder, job)?);
    // As `sha256sum --check` reads it.
    let name = to.file_name().unwrap_or_default().to_string_lossy();
    let mut beside = to.as_os_str().to_owned();
    beside.push(".sha256");
    let beside = PathBuf::from(beside);
    std::fs::write(&beside, format!("{digest}  {name}\n")).map_err(at(&beside))
}

/// Deletes the folder that [`from_folder`] worked in. The snapshot in it can't be written to, and so can't be deleted just like that.
pub fn clean(work: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    for entry in walkdir::WalkDir::new(work) {
        let entry = entry?;
        if entry.file_type().is_dir() {
            std::fs::set_permissions(entry.path(), PermissionsExt::from_mode(0o700))?;
        }
    }
    std::fs::remove_dir_all(work)
}

const SETUP: &str = "setup.json";

/// The snapshot of a profile, and the profile itself as a bundle.
fn freeze(profile: &Path, work: &Path, job: &Job) -> Result<(Snapshot, PathBuf)> {
    let source = Source::Folder {
        path: profile.to_owned(),
        entry: None,
    };
    let options = Options {
        computer: Computer::Common,
        along: Some(false),
        ..Options::default()
    };
    let snapshot = resolve_with(&source, &work.join("snapshots"), &options)?;
    let beside = profile.join(SETUP);
    if beside.exists() {
        let read = |path: &Path| -> Result<serde_json::Value> {
            let text = std::fs::read(path).map_err(at(path))?;
            serde_json::from_slice(&text).map_err(|error| odd(&error.to_string()))
        };
        if read(&beside)? != read(&snapshot.folder.join(SETUP))? {
            return Err(odd("setup.json isn't what doma.toml beside it leads to"));
        }
    }
    let bundle = work.join("profile.doma");
    pack(profile, &bundle, job)?;
    Ok((snapshot, bundle))
}

/// Everything in the folder of a profile, except for its history.
fn pack(profile: &Path, to: &Path, job: &Job) -> Result<()> {
    let mut items = Vec::new();
    let all = walkdir::WalkDir::new(profile).min_depth(1).into_iter();
    for entry in all.filter_entry(|entry| entry.file_name() != ".git") {
        let entry = entry.map_err(|error| Error::other(error.to_string()))?;
        let path = entry.path().strip_prefix(profile).unwrap_or(entry.path());
        if entry.file_type().is_dir() || path == Path::new(SETUP) {
            continue;
        }
        if !entry.file_type().is_file() {
            return Err(odd(&format!("{} isn't a file", path.display())));
        }
        let file = File::open(entry.path()).map_err(at(entry.path()))?;
        let (size, sum) = hash(file, |_| !job.is_stopped())
            .map_err(at(entry.path()))?
            .ok_or_else(Error::cancelled)?;
        let mut sha256 = [0; 32];
        hex::decode_to_slice(sum, &mut sha256).map_err(|error| odd(&error.to_string()))?;
        items.push(Item {
            path: path.as_os_str().as_bytes().to_vec(),
            what: What::File { size, sha256 },
            mode: 0o644,
            modified: None,
        });
    }
    items.sort_by(|a, b| a.path.cmp(&b.path));
    let mut open = |item: &Item| -> std::result::Result<Box<dyn Read>, bundle::Error> {
        let path = profile.join(OsStr::from_bytes(&item.path));
        match File::open(&path) {
            Ok(file) => Ok(Box::new(file)),
            Err(error) => Err(bundle::Error::Io { path, error }),
        }
    };
    let file = File::create_new(to).map_err(at(to))?;
    bundle::write(file, &items, &mut open, &mut |_| !job.is_stopped())?
        .sync_all()
        .map_err(at(to))
}

/// The live desktop runs as somebody else than whoever made the image.
fn readable(folder: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    for entry in walkdir::WalkDir::new(folder) {
        let entry = entry.map_err(|error| Error::other(error.to_string()))?;
        let mode = match entry.file_type() {
            kind if kind.is_dir() => 0o755,
            kind if kind.is_file() => 0o644,
            _ => continue,
        };
        std::fs::set_permissions(entry.path(), std::fs::Permissions::from_mode(mode))
            .map_err(at(entry.path()))?;
    }
    Ok(())
}

fn odd(why: &str) -> Error {
    Error::other(format!("The image can't be finished: {why}."))
}

fn size_of(path: &Path) -> Result<u64> {
    Ok(path.metadata().map_err(at(path))?.len())
}

fn stored(file: &Path, path: &str, title: &str, job: &Job) -> Result<Stored> {
    let open = File::open(file).map_err(at(file))?;
    let (size, sha256) = hash(open, |_| !job.is_stopped())
        .map_err(at(file))?
        .ok_or_else(Error::cancelled)?;
    Ok(Stored {
        path: path.into(),
        title: title.into(),
        size,
        sha256,
    })
}

/// The live system inside the image from Nix. It is one piece there, so nothing has to be taken out to read it.
fn system(places: &Places, iso: &Path, job: &Job) -> Result<Stored> {
    let found = Call::new("xorriso")
        .args(["-abort_on", "FAILURE", "-indev"])
        .arg(disk(iso))
        .args(["-find", &format!("/{SYSTEM}"), "-exec", "report_lba"])
        .run(places, job, "read the image")?
        .text();
    let (start, size) = place(&found).ok_or_else(|| odd("it has no system in it"))?;
    let mut file = File::open(iso).map_err(at(iso))?;
    file.seek(SeekFrom::Start(start)).map_err(at(iso))?;
    let mut meter = Meter::new(job, size);
    meter.text("Reading the system");
    let (read, sha256) = hash(file.take(size), |bytes| meter.add(bytes))
        .map_err(at(iso))?
        .ok_or_else(Error::cancelled)?;
    if read != size {
        return Err(odd("it is too short"));
    }
    Ok(Stored {
        path: SYSTEM.into(),
        title: "the system".into(),
        size,
        sha256,
    })
}

/// Where a file begins and how long it is. A large one has a line for every 4 GB, one after the other:
/// `File data lba:  0 ,      312 ,  1948260 , 3990035456 , '/nix-store.squashfs'`
fn place(text: &str) -> Option<(u64, u64)> {
    let mut found: Option<(u64, u64)> = None;
    for line in text.lines() {
        let Some(line) = line.strip_prefix("File data lba:") else {
            continue;
        };
        let numbers: Vec<u64> = line
            .split(',')
            .take(4)
            .map(|number| number.trim().parse().ok())
            .collect::<Option<_>>()?;
        let [_, start, blocks, size] = numbers[..] else {
            return None;
        };
        found = Some(match found {
            None => (start * BLOCK, size),
            Some((first, before)) if first + before == start * BLOCK => {
                // Newer versions give the size of the whole file in every line.
                (first, before + size.min(blocks * BLOCK))
            }
            Some(_) => return None,
        });
    }
    found
}

fn disk(path: &Path) -> PathBuf {
    let mut name = std::ffi::OsString::from("stdio:");
    name.push(path);
    name.into()
}

/// Writes the image once more with the folder `doma` in it. It starts in all the ways that the first one does.
fn write(places: &Places, iso: &Path, doma: &Path, to: &Path, job: &Job) -> Result<()> {
    job.at("Writing the image", Some(0));
    Call::new("xorriso")
        .args(["-abort_on", "FAILURE", "-indev"])
        .arg(disk(iso))
        .arg("-outdev")
        .arg(disk(to))
        .args(["-boot_image", "any", "replay", "-joliet", "on"])
        .arg("-map")
        .arg(doma)
        .arg("/doma")
        // Whose files they were means nothing on another computer.
        .args(["-chown_r", "0", "/doma", "--"])
        .args(["-chgrp_r", "0", "/doma", "--"])
        .args(["-commit", "-end"])
        .follow(places, job, "write the image", |line| {
            // `xorriso : UPDATE :  42.17% done, estimate finish …`
            let percent = line
                .split_once('%')
                .and_then(|(before, _)| before.rsplit(' ').next()?.parse::<f32>().ok());
            if let Some(percent) = percent {
                job.at("Writing the image", Some(percent.clamp(0.0, 99.0) as u8));
            }
        })
        .map_err(|error| match error.details.contains("No space left") {
            true => Error::new(
                Kind::Other,
                format!(
                    "There isn't enough room for the image. It has {}.",
                    words::size(size_of(iso).unwrap_or(0))
                ),
                "Make room, or choose another place.",
            )
            .with_details(error.details),
            false => error,
        })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The two profiles that images are made of, `nix/iso/from-source.nix` and its tests.
    #[test]
    fn the_profiles_for_images_can_be_frozen() {
        for name in ["nix/starter", "nix/tests/lib/drive"] {
            let from = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../..")
                .join(name);
            let place = tempfile::tempdir().unwrap();
            let profile = place.path().join("profile");
            let copy = std::process::Command::new("cp")
                .arg("-r")
                .args([&from, &profile])
                .status();
            assert!(copy.unwrap().success());
            let lock = "{\"nodes\":{\"root\":{}},\"root\":\"root\",\"version\":7}";
            std::fs::write(profile.join("flake.lock"), lock).unwrap();
            let (snapshot, bundle) = freeze(&profile, place.path(), &Job::quiet()).unwrap();
            assert!(
                bundle.exists() && snapshot.folder.join(SETUP).exists(),
                "{name}"
            );
            // Whoever changes only one of the two files gets no image.
            std::fs::write(profile.join(SETUP), "{}").unwrap();
            let again = place.path().join("again");
            std::fs::create_dir(&again).unwrap();
            assert!(freeze(&profile, &again, &Job::quiet()).is_err(), "{name}");
            // Nothing of that stays beside the image.
            clean(place.path()).unwrap();
            assert!(!place.path().exists(), "{name}");
        }
    }

    /// What is packed is what the installer reads.
    #[test]
    fn a_profile_becomes_a_bundle_without_its_history() {
        let place = tempfile::tempdir().unwrap();
        let profile = place.path().join("profile");
        for (path, text) in [
            ("doma.toml", "schema = 1\n"),
            ("setup.json", "{}"),
            ("home/Documents/tips.txt", "save often"),
            (".git/HEAD", "x"),
        ] {
            let path = profile.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        let to = place.path().join("a.doma");
        pack(&profile, &to, &Job::quiet()).unwrap();
        let into = place.path().join("into");
        bundle::unpack(File::open(&to).unwrap(), &into, &mut |_| true).unwrap();
        let there = |path: &str| into.join(path).exists();
        assert!(there("doma.toml") && there("home/Documents/tips.txt"));
        assert!(!there("setup.json") && !there(".git"));
    }

    #[test]
    fn a_large_file_is_one_piece() {
        let small = "Report layout: xt , Startlba ,   Blocks , Filesize , ISO image path\n\
                     File data lba:  0 ,      100 ,        3 ,     5000 , '/nix-store.squashfs'\n";
        assert_eq!(place(small), Some((204_800, 5000)));
        let large = "File data lba:  0 ,      100 ,  2097151 , 4294965248 , '/a'\n\
                     File data lba:  1 ,  2097251 ,        1 ,       10 , '/a'\n";
        assert_eq!(place(large), Some((204_800, 4_294_965_258)));
        let apart =
            "File data lba:  0 , 1 , 1 , 2048 , '/a'\nFile data lba:  1 , 9 , 1 , 10 , '/a'\n";
        assert_eq!(place(apart), None);
        assert_eq!(place(""), None);
    }
}
