//! A full pin names each program by content. Older app-only pins describe
//! replacements relative to one checked base. Only new bytes are staged.
mod archive;
mod firmware;
pub use archive::check_firmware;
pub use firmware::same_boot_inputs;
#[path = "../../../services/build-server/src/folder/guard.rs"]
mod guard;
mod manifest;
#[path = "../../../services/build-server/src/folder/recipe.rs"]
pub mod recipe;
mod system;
pub use manifest::{Manifest, Program};
pub use system::{EFI, System, linux, pack_system};

// The pre-push hook reads the same list from the commit being pushed.
pub const METADATA: &str = include_str!("../metadata.txt");

use anyhow::{Context, Result, ensure};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

pub struct Pack<'a> {
    pub version: &'a str,
    pub base: &'a str,
    pub base_nar_hash: &'a str,
    pub source: &'a str,
    pub bucket: &'a str,
    pub base_bin: &'a Path,
    pub previous: Option<&'a Path>,
    pub out: &'a Path,
    pub binaries: &'a [PathBuf],
}

pub fn pack(args: Pack<'_>) -> Result<Manifest> {
    let mut manifest = Manifest {
        format: 1,
        version: args.version.to_owned(),
        system: "x86_64-linux".to_owned(),
        base: args.base.to_owned(),
        base_nar_hash: args.base_nar_hash.to_owned(),
        source: args.source.to_owned(),
        programs: BTreeMap::new(),
    };
    manifest.validate()?;
    manifest::check_bucket(args.bucket)?;
    manifest.programs = manifest.previous(args.previous)?;
    ensure!(!args.out.try_exists()?, "output already exists");
    let stage = tempfile::tempdir_in(args.out.parent().context("missing output parent")?)?;
    let mut seen = BTreeSet::new();
    for input in args.binaries {
        let name = input
            .file_name()
            .and_then(|s| s.to_str())
            .context("invalid program name")?;
        manifest::check_name(name)?;
        ensure!(seen.insert(name), "duplicate binary {name}");
        let replacement = archive::prepare(
            name,
            input,
            &args.base_bin.join(name),
            manifest.programs.get(name),
            args.bucket,
            stage.path(),
        )
        .with_context(|| format!("packing {name}"))?;
        match replacement {
            Some(record) => {
                manifest.programs.insert(name.to_owned(), record);
            }
            None => {
                manifest.programs.remove(name);
            }
        }
    }
    manifest.validate()?;
    finish(stage, args.out, &manifest)?;
    Ok(manifest)
}

fn finish(stage: tempfile::TempDir, out: &Path, manifest: &Manifest) -> Result<()> {
    let mut data = serde_json::to_vec_pretty(manifest)?;
    data.push(b'\n');
    fs::write(stage.path().join("programs.json"), data)?;
    fs::rename(stage.path(), out)?;
    Ok(())
}

/// PINNED is the copy from the candidate commit. PREVIOUS is the last published
/// manifest on this same base. Only that exact set of files may be uploaded.
pub fn verify(pinned: &Path, previous: Option<&Path>, out: &Path) -> Result<Manifest> {
    let pin = manifest::bytes(pinned)?;
    let manifest = Manifest::parse(&pin)?;
    let before = manifest.previous(previous)?;
    let mut staged = BTreeSet::new();
    ensure!(
        out.symlink_metadata()?.is_dir(),
        "expected an archive directory"
    );
    for entry in fs::read_dir(out)? {
        let entry = entry?;
        ensure!(entry.file_type()?.is_file(), "unexpected directory or link");
        staged.insert(entry.file_name());
    }
    ensure!(
        staged.remove(std::ffi::OsStr::new("programs.json"))
            && manifest::bytes(&out.join("programs.json"))? == pin,
        "programs.json does not match the pinned manifest"
    );
    for (name, record) in &manifest.programs {
        if let Some(old) = before.get(name)
            && old.binary_sha256 == record.binary_sha256
        {
            ensure!(record == old, "changed metadata for unchanged {name}");
            continue;
        }
        ensure!(
            staged.remove(std::ffi::OsStr::new(&record.archive)),
            "missing archive for {name}"
        );
        archive::verify(name, record, out).with_context(|| format!("checking {name}"))?;
    }
    ensure!(
        staged.is_empty(),
        "unexpected files in upload folder: {staged:?}"
    );
    Ok(manifest)
}

#[cfg(test)]
mod tests;
