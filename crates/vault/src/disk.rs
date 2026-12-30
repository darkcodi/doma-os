//! Files, written so that a power cut leaves either the old content or the new one.

use crate::{Error, Result};
use std::io::Write;
use std::path::{Path, PathBuf};
use zeroize::Zeroizing;

pub fn io(path: &Path) -> impl FnOnce(std::io::Error) -> Error {
    let path = path.to_owned();
    move |error| Error::Io { path, error }
}

pub fn read(path: &Path) -> Result<Vec<u8>> {
    std::fs::read(path).map_err(io(path))
}

pub fn make_folder(path: &Path) -> Result<()> {
    std::fs::create_dir_all(path).map_err(io(path))
}

/// Tests cut the power here.
fn step() -> std::io::Result<()> {
    #[cfg(test)]
    return doma_secrets::stops::step();
    #[cfg(not(test))]
    Ok(())
}

/// Beside its place first, and then there in one step.
pub fn write(path: &Path, content: &[u8]) -> Result<()> {
    let beside = beside(path)?;
    let mut file = std::fs::File::create(&beside).map_err(io(&beside))?;
    file.write_all(content).map_err(io(&beside))?;
    file.sync_data().map_err(io(&beside))?;
    step().map_err(io(path))?;
    std::fs::rename(&beside, path).map_err(io(path))?;
    // Only then the new name is on the disk, too. Somebody deletes an old file after this.
    let folder = path.parent().unwrap_or(Path::new("/"));
    let folder = std::fs::File::open(folder).map_err(io(folder))?;
    folder.sync_all().map_err(io(path))
}

/// The same for many files. The disk is asked once and not for each of them, which takes seconds with a few hundred.
pub fn write_all<'a>(
    folder: &Path,
    files: impl Iterator<Item = (&'a String, &'a Vec<u8>)> + Clone,
) -> Result<()> {
    if files.clone().next().is_none() {
        return Ok(());
    }
    for (path, content) in files.clone() {
        let beside = beside(&folder.join(path))?;
        std::fs::write(&beside, content).map_err(io(&beside))?;
    }
    let disk = std::fs::File::open(folder).map_err(io(folder))?;
    rustix::fs::syncfs(&disk).map_err(|e| io(folder)(e.into()))?;
    for (path, _) in files {
        let path = folder.join(path);
        step().map_err(io(&path))?;
        std::fs::rename(beside(&path)?, &path).map_err(io(&path))?;
    }
    // The new names.
    rustix::fs::syncfs(&disk).map_err(|e| io(folder)(e.into()))
}

fn beside(path: &Path) -> Result<PathBuf> {
    let folder = path.parent().unwrap_or(Path::new("/"));
    make_folder(folder)?;
    let mut name = std::ffi::OsString::from(".");
    name.push(path.file_name().unwrap_or_default());
    name.push(".new");
    Ok(folder.join(name))
}

/// Counts first. A list that grows leaves a copy of what is in it each time, and nobody wipes those.
pub fn json(what: &impl serde::Serialize) -> Result<Zeroizing<Vec<u8>>> {
    struct Count(usize);
    impl Write for Count {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0 += bytes.len();
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let failed = |e| Error::Other(format!("This can't be written: {e}."));
    let mut count = Count(0);
    serde_json::to_writer(&mut count, what).map_err(failed)?;
    let mut text = Zeroizing::new(Vec::with_capacity(count.0));
    serde_json::to_writer(&mut *text, what).map_err(failed)?;
    Ok(text)
}
