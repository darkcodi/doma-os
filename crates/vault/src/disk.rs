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
    put(path, content).map_err(io(path))
}

/// The same, for whoever wants to know what the disk has said.
pub fn put(path: &Path, content: &[u8]) -> std::io::Result<()> {
    let folder = path.parent().unwrap_or(Path::new("/"));
    let new: Vec<&Path> = folder.ancestors().take_while(|one| !one.exists()).collect();
    std::fs::create_dir_all(folder)?;
    for above in new.iter().filter_map(|one| one.parent()) {
        std::fs::File::open(above)?.sync_all()?;
    }
    let beside = name_beside(path);
    let mut file = std::fs::File::create(&beside)?;
    let written = file
        .write_all(content)
        .and_then(|()| file.sync_data())
        .and_then(|()| step())
        .and_then(|()| std::fs::rename(&beside, path));
    if written.is_err() {
        // With a full disk, half a file would only be in the way of the next one.
        let _ = std::fs::remove_file(&beside);
        return written;
    }
    // Only then the new name is on the disk, too. Somebody deletes an old file after this.
    std::fs::File::open(folder)?.sync_all()
}

/// The same for many files, and **a power cut leaves all of them or none.** The disk is asked once and not for each of them, which takes
/// seconds with a few hundred.
///
/// `Ok` means that all of them are on the disk, and not that each is in its place. Call [`go_on`] before anything else gets written there.
pub fn write_all<'a>(
    folder: &Path,
    files: impl Iterator<Item = (&'a String, &'a Vec<u8>)> + Clone,
) -> Result<()> {
    let mut some = files.clone();
    match (some.next(), some.next()) {
        (None, _) => return Ok(()),
        (Some((path, content)), None) => return write(&folder.join(path), content),
        _ => {}
    }
    let names = || files.clone().map(|(path, _)| path.as_str());
    let prepare = || -> Result<()> {
        for (path, content) in files.clone() {
            let beside = beside(&folder.join(path))?;
            std::fs::write(&beside, content).map_err(io(&beside))?;
        }
        sync(folder)?;
        let list: Vec<&str> = names().collect();
        write(&folder.join(ON_THEIR_WAY), list.join("\n").as_bytes())
    };
    if let Err(error) = prepare() {
        // The disk is full, for example, and nobody would ever take these away.
        for path in names() {
            let _ = beside(&folder.join(path)).map(std::fs::remove_file);
        }
        return Err(error);
    }
    // From here on, nobody can take it back: the next start would do it in any case. So whoever hears of an error here would hear something wrong.
    let _ = into_place(folder, names()).and_then(|()| arrived(folder));
    Ok(())
}

/// The names of files that are whole on the disk, but not all of them in their places yet.
const ON_THEIR_WAY: &str = ".on-their-way";

fn into_place<'a>(folder: &Path, names: impl Iterator<Item = &'a str>) -> Result<()> {
    for path in names {
        let path = folder.join(path);
        let beside = beside(&path)?;
        step().map_err(io(&path))?;
        std::fs::rename(&beside, &path).map_err(io(&path))?;
    }
    // The new names.
    sync(folder)
}

fn arrived(folder: &Path) -> Result<()> {
    let list = folder.join(ON_THEIR_WAY);
    step().map_err(io(&list))?;
    std::fs::remove_file(&list).map_err(io(&list))?;
    let folder = std::fs::File::open(folder).map_err(io(folder))?;
    folder.sync_all().map_err(io(&list))
}

fn sync(folder: &Path) -> Result<()> {
    let disk = std::fs::File::open(folder).map_err(io(folder))?;
    rustix::fs::syncfs(&disk).map_err(|e| io(folder)(e.into()))
}

/// What [`write_all`] was putting into its place gets there. **Before anything newer is written:** otherwise the next start would put this over it.
pub fn go_on(folder: &Path, is_one: impl Fn(&str) -> bool) -> Result<()> {
    match std::fs::read(folder.join(ON_THEIR_WAY)) {
        Ok(list) => {
            let list = String::from_utf8_lossy(&list);
            let waits = |path: &&str| {
                let beside = beside(&folder.join(path));
                is_one(path) && beside.is_ok_and(|beside| beside.exists())
            };
            into_place(folder, list.lines().filter(waits))?;
            arrived(folder)
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(io(folder)(error)),
    }
}

/// After a power cut: the same, and what is only half written goes away. The files are in the folders in each `inside`.
pub fn finish(folder: &Path, inside: &[&str], is_one: impl Fn(&str) -> bool) -> Result<()> {
    go_on(folder, is_one)?;
    let folders = inside
        .iter()
        .flat_map(|inside| std::fs::read_dir(folder.join(inside)).into_iter().flatten());
    let files = folders
        .flatten()
        .flat_map(|folder| std::fs::read_dir(folder.path()).into_iter().flatten());
    for file in files.flatten() {
        let name = file.file_name();
        let name = name.to_string_lossy();
        if name.starts_with('.') && name.ends_with(NEW) {
            let _ = std::fs::remove_file(file.path());
        }
    }
    Ok(())
}

/// How the names of files end that aren't in their places yet.
const NEW: &str = ".new";

fn beside(path: &Path) -> Result<PathBuf> {
    make_folder(path.parent().unwrap_or(Path::new("/")))?;
    Ok(name_beside(path))
}

fn name_beside(path: &Path) -> PathBuf {
    let mut name = std::ffi::OsString::from(".");
    name.push(path.file_name().unwrap_or_default());
    name.push(NEW);
    path.with_file_name(name)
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
