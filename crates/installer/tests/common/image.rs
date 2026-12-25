//! Puts what an image has onto the made-up drive.
#![allow(dead_code)]

use super::Computer;
use doma_installer::drive::{Manifest, Missing, Stored};
use doma_snapshot::bundle::{self, Extra, Item, What};
use sha2::{Digest, Sha256};
use std::fs;
use std::io::Read;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::Path;

pub const LOCK: &str = r#"{"nodes": {
  "doma": {"inputs": {"nixpkgs": "nixpkgs"},
    "locked": {"narHash": "sha256-AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=", "owner": "darkcodi", "repo": "doma",
      "rev": "1111111111111111111111111111111111111111", "type": "github"},
    "original": {"owner": "darkcodi", "repo": "doma", "type": "github"}},
  "nixpkgs": {
    "locked": {"narHash": "sha256-AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=", "owner": "NixOS", "repo": "nixpkgs",
      "rev": "2222222222222222222222222222222222222222", "type": "github"},
    "original": {"owner": "NixOS", "repo": "nixpkgs", "type": "github"}},
  "root": {"inputs": {"doma": "doma"}}}, "root": "root", "version": 7}"#;

/// A desktop from somebody else.
pub const SHARED: &str = r#"schema = 1
name = "Animation studio"
build = "1.0"

[appearance]
wallpaper = { file = "assets/harbor.jpg", fit = "fill" }

[software]
apps = [
  "firefox",
  "blender",
]

[keep]
folders = [
  "~/Documents",
  "~/.config",
  "~/.local/state",
  "~/.ssh",
]

[files]
"~/Documents/brushes.txt" = { include = true }
"~/tips.txt" = { include = true }
"#;

pub fn put(folder: &Path, path: &str, content: impl AsRef<[u8]>) {
    let path = folder.join(path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, content).unwrap();
}

/// The shared profile as a folder.
pub fn shared(folder: &Path) {
    put(folder, "doma.toml", SHARED);
    put(folder, "flake.lock", LOCK);
    put(folder, "assets/harbor.jpg", "a picture");
    put(folder, "home/Documents/brushes.txt", "round, flat");
    put(folder, "home/tips.txt", "save often");
}

fn items(folder: &Path, extra: bool) -> Vec<Item> {
    let mut items: Vec<Item> = walkdir::WalkDir::new(folder)
        .min_depth(1)
        .into_iter()
        .map(|entry| entry.unwrap())
        .filter(|entry| extra || !entry.file_type().is_dir())
        .map(|entry| {
            let about = entry.metadata().unwrap();
            let what = if about.is_dir() {
                What::Folder
            } else if about.is_symlink() {
                What::Link {
                    target: fs::read_link(entry.path())
                        .unwrap()
                        .as_os_str()
                        .as_bytes()
                        .to_vec(),
                }
            } else {
                let sha256 = Sha256::digest(fs::read(entry.path()).unwrap()).into();
                What::File {
                    size: about.len(),
                    sha256,
                }
            };
            Item {
                path: entry
                    .path()
                    .strip_prefix(folder)
                    .unwrap()
                    .as_os_str()
                    .as_bytes()
                    .to_vec(),
                mode: match what {
                    What::Link { .. } => 0o777,
                    What::File { .. } if !extra => 0o644,
                    _ => about.permissions().mode() & 0o777,
                },
                what,
                modified: extra.then(|| about.mtime()),
            }
        })
        .collect();
    items.sort_by(|a, b| a.path.cmp(&b.path));
    items
}

/// Writes everything that an image brings. `home` holds other files, with their passphrase if they are encrypted.
pub fn make(
    computer: &Computer,
    profile: &Path,
    home: Option<(&Path, Option<&str>)>,
    change: impl FnOnce(&mut Manifest),
) {
    let drive = &computer.places.drive;
    put(drive, "nix-store.squashfs", vec![7; 3 << 20]);
    let open = |root: &Path| {
        let root = root.to_owned();
        move |item: &Item| -> Result<Box<dyn Read>, bundle::Error> {
            Ok(Box::new(
                fs::File::open(root.join(std::ffi::OsStr::from_bytes(&item.path))).unwrap(),
            ))
        }
    };
    let passphrase = home
        .and_then(|(_, passphrase)| passphrase)
        .map(age::secrecy::SecretString::from);
    let others = home.map(|(home, _)| (items(home, true), open(home)));
    let mut others = others;
    let extra = others.as_mut().map(|(items, open)| Extra {
        items,
        open,
        passphrase: passphrase.as_ref(),
    });
    fs::create_dir_all(drive.join("doma")).unwrap();
    let file = fs::File::create(drive.join("doma/desktop.doma")).unwrap();
    bundle::write(
        file,
        &items(profile, false),
        &mut open(profile),
        extra,
        &mut |_| true,
    )
    .unwrap();

    let files = [
        ("nix-store.squashfs", "the system"),
        ("doma/desktop.doma", "your desktop"),
    ]
    .map(|(path, title)| {
        let content = fs::read(drive.join(path)).unwrap();
        Stored {
            path: path.into(),
            title: title.into(),
            size: content.len() as u64,
            sha256: hex::encode(Sha256::digest(&content)),
        }
    });
    let mut manifest = Manifest {
        format: 1,
        platform: format!("{}-linux", std::env::consts::ARCH),
        snapshot: format!("sha256-{}", "0".repeat(64)),
        system_bytes: 9_000_000_000,
        files: files.into(),
        missing: Vec::new(),
        caches: Vec::new(),
    };
    change(&mut manifest);
    put(
        drive,
        "doma/drive.json",
        serde_json::to_vec(&manifest).unwrap(),
    );
}

pub fn missing(path: &str, content: &[u8]) -> Missing {
    Missing {
        path: path.into(),
        size: content.len() as u64,
        sha256: hex::encode(Sha256::digest(content)),
    }
}
