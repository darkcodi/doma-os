//! The hash that Nix gives to a folder, so that a lock file can pin one without asking Nix.
//!
//! Nix hashes a folder as one stream, a [NAR](https://nix.dev/manual/nix/stable/store/file-system-object/content-address.html).
//! It holds names in order, contents, links as they are, and whether a file can be executed. Times and other rights
//! aren't in it.

use crate::error::{Error, Result};
use base64::Engine;
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::Read;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

/// `sha256-…` in base64, as in a lock file.
pub fn hash(folder: &Path) -> Result<String> {
    let mut hash = Sha256::new();
    text(&mut hash, b"nix-archive-1");
    entry(&mut hash, folder)?;
    let hash = base64::engine::general_purpose::STANDARD.encode(hash.finalize());
    Ok(format!("sha256-{hash}"))
}

fn entry(hash: &mut Sha256, place: &Path) -> Result<()> {
    let io = |error| Error::io(place, error);
    let found = std::fs::symlink_metadata(place).map_err(io)?;
    text(hash, b"(");
    text(hash, b"type");
    if found.is_symlink() {
        text(hash, b"symlink");
        text(hash, b"target");
        text(
            hash,
            std::fs::read_link(place)
                .map_err(io)?
                .as_os_str()
                .as_bytes(),
        );
    } else if found.is_dir() {
        text(hash, b"directory");
        let entries = std::fs::read_dir(place).map_err(io)?;
        let mut names = Vec::new();
        for entry in entries {
            names.push(entry.map_err(io)?.file_name());
        }
        names.sort();
        for name in names {
            text(hash, b"entry");
            text(hash, b"(");
            text(hash, b"name");
            text(hash, name.as_bytes());
            text(hash, b"node");
            entry(hash, &place.join(&name))?;
            text(hash, b")");
        }
    } else {
        text(hash, b"regular");
        if found.permissions().mode() & 0o100 != 0 {
            text(hash, b"executable");
            text(hash, b"");
        }
        text(hash, b"contents");
        contents(hash, place, found.len()).map_err(io)?;
    }
    text(hash, b")");
    Ok(())
}

fn contents(hash: &mut Sha256, place: &Path, size: u64) -> std::io::Result<()> {
    hash.update(size.to_le_bytes());
    let mut file = File::open(place)?;
    let mut part = vec![0; 128 * 1024];
    let mut read = 0;
    loop {
        match file.read(&mut part)? {
            0 => break,
            count => {
                hash.update(&part[..count]);
                read += count as u64;
            }
        }
    }
    if read != size {
        return Err(std::io::Error::other("it changed while it was read"));
    }
    pad(hash, size);
    Ok(())
}

/// The length, the bytes, and zeros up to a multiple of eight.
fn text(hash: &mut Sha256, bytes: &[u8]) {
    hash.update((bytes.len() as u64).to_le_bytes());
    hash.update(bytes);
    pad(hash, bytes.len() as u64);
}

fn pad(hash: &mut Sha256, length: u64) {
    hash.update(&[0; 8][..(length.wrapping_neg() % 8) as usize]);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::symlink;

    #[test]
    fn the_same_hash_as_nix() {
        let folder = tempfile::tempdir().unwrap();
        let folder = folder.path().join("source");
        fs::create_dir_all(folder.join("nix/empty")).unwrap();
        fs::write(folder.join("flake.nix"), "{ outputs = _: { }; }\n").unwrap();
        fs::write(folder.join("nix/run"), "12345678").unwrap();
        fs::set_permissions(folder.join("nix/run"), fs::Permissions::from_mode(0o555)).unwrap();
        fs::write(folder.join("Z"), "").unwrap();
        symlink("nix/run", folder.join("link")).unwrap();
        // From `nix hash path` 2.36 for these files.
        assert_eq!(
            hash(&folder).unwrap(),
            "sha256-B5ZvManuy7oOpQHf1u/VtFX2PEtTyS9c5dIgHHBbRxE="
        );
    }
}
