//! Files that the owner picks, for everything that goes in or out.

use crate::part::Msg;
use doma_portal::dialogs::{Answer, Asking, FilesRequest, Purpose, Request};
use doma_toolkit::Cx;
use std::cell::RefCell;
use std::collections::VecDeque;
use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// What is asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ask {
    /// One file to read.
    Open { title: &'static str },
    /// A name and a place for a new one. The dialog asks before one is replaced.
    Save { title: &'static str, name: String },
    /// A folder for several new ones.
    Folder { title: &'static str },
}

/// The answer to [`choose`], in [`Msg::Done`]. Empty if somebody closed the dialog.
pub struct Chosen(pub Result<Vec<PathBuf>, String>);

thread_local! {
    static NEXT: RefCell<VecDeque<Vec<PathBuf>>> = const { RefCell::new(VecDeque::new()) };
}

/// What the owner picks in the next dialog of this thread, for tests.
#[doc(hidden)]
pub fn will_choose(files: Vec<PathBuf>) {
    NEXT.with_borrow_mut(|next| next.push_back(files));
}

/// Shows the dialog that all apps have. It is a process of its own.
pub fn choose(cx: &mut Cx<Msg>, to: &'static str, what: u32, ask: Ask) {
    let next = NEXT.with_borrow_mut(VecDeque::pop_front);
    cx.work(move || Msg::Done {
        to,
        what,
        done: Box::new(Chosen(match next {
            Some(files) => Ok(files),
            None => dialog(&ask),
        })),
    });
}

fn dialog(ask: &Ask) -> Result<Vec<PathBuf>, String> {
    let failed = |error: io::Error| format!("The dialog didn't start: {error}");
    let program = doma_beside::program().map_err(failed)?;
    let mut dialog = Command::new(program.with_file_name("doma-portal"))
        .arg("dialog")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(failed)?;
    if let Some(mut to) = dialog.stdin.take() {
        let line = serde_json::to_string(&question(ask)).map_err(|e| failed(e.into()))?;
        to.write_all(line.as_bytes()).map_err(failed)?;
        to.write_all(b"\n").map_err(failed)?;
    }
    let done = dialog.wait_with_output().map_err(failed)?;
    let line = done.stdout.split(|byte| *byte == b'\n').next();
    match serde_json::from_slice(line.unwrap_or_default()) {
        Ok(Answer::Files { files, .. }) => Ok(files),
        Ok(_) => Ok(Vec::new()),
        Err(_) => Err("The dialog ended without an answer.".into()),
    }
}

fn question(ask: &Ask) -> Request {
    let (title, accept, purpose) = match ask {
        Ask::Open { title } => {
            let (multiple, folders) = (false, false);
            (title, "Open", Purpose::Open { multiple, folders })
        }
        Ask::Save { title, name } => (title, "Save", Purpose::Save { name: name.clone() }),
        Ask::Folder { title } => {
            let (multiple, folders) = (false, true);
            (title, "Save here", Purpose::Open { multiple, folders })
        }
    };
    let home = home();
    let folder = match ask {
        Ask::Open { .. } => home.join("Downloads"),
        _ => home.join("Documents"),
    };
    Request::Files(FilesRequest {
        asking: Asking {
            id: "keys".into(),
            name: "Doma Keys".into(),
            window: String::new(),
        },
        title: (*title).into(),
        accept: Some(accept.into()),
        purpose,
        folder: Some(if folder.is_dir() { folder } else { home }),
        filters: Vec::new(),
        filter: None,
        choices: Vec::new(),
        room: false,
    })
}

pub fn home() -> PathBuf {
    std::env::home_dir().unwrap_or_else(|| "/".into())
}

/// `~/Downloads/a.csv`, for people and for `was-in`.
pub fn shown(path: &Path) -> String {
    let text = match path.strip_prefix(home()) {
        Ok(rest) => Path::new("~").join(rest),
        Err(_) => path.to_owned(),
    };
    text.to_string_lossy().into_owned()
}

/// Which file it was. Another one can have taken its name since.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Same {
    device: u64,
    number: u64,
    size: u64,
    changed: (i64, i64),
}

impl Same {
    fn of(file: &File) -> io::Result<Same> {
        let about = file.metadata()?;
        Ok(Same {
            device: about.dev(),
            number: about.ino(),
            size: about.size(),
            changed: (about.mtime(), about.mtime_nsec()),
        })
    }
}

/// Opens a file of the owner, and nothing else that could have such a name.
pub fn open(path: &Path) -> Result<(File, Same), String> {
    // Without waiting for whoever is behind a pipe.
    let flags = rustix::fs::OFlags::NONBLOCK | rustix::fs::OFlags::NOCTTY;
    let mut options = OpenOptions::new();
    let file = options
        .read(true)
        .custom_flags(flags.bits() as i32)
        .open(path)
        .map_err(|error| match error.kind() {
            io::ErrorKind::NotFound => "This file isn't there any more.".to_owned(),
            io::ErrorKind::PermissionDenied => "You aren't allowed to open this file.".into(),
            _ => "This file can't be opened.".into(),
        })?;
    let unread = |_| "This file can't be read.".to_owned();
    if !file.metadata().map_err(unread)?.is_file() {
        return Err("This isn't a file.".into());
    }
    let same = Same::of(&file).map_err(unread)?;
    Ok((file, same))
}

/// Deletes what was read, if it is still that. It doesn't go into the Trash, because it would lie around there. Behind a link, the file itself
/// goes as well.
pub fn delete(path: &Path, was: Same) -> Result<(), String> {
    let (_, same) = open(path)?;
    if same != was {
        return Err("Another file has this name now, so it stays.".into());
    }
    let failed = |_| "This file can't be deleted.".to_owned();
    let real = path.canonicalize().map_err(failed)?;
    std::fs::remove_file(&real).map_err(failed)?;
    if path.is_symlink() {
        std::fs::remove_file(path).map_err(failed)?;
    }
    Ok(())
}

/// Writes a file that only the owner can read, beside its place first. With `is_new`, one that is there already stays.
pub fn write(path: &Path, content: &[u8], is_new: bool) -> Result<(), String> {
    let failed = |error: io::Error| match error.kind() {
        io::ErrorKind::StorageFull => "The disk is full.".to_owned(),
        io::ErrorKind::PermissionDenied => "You aren't allowed to write there.".into(),
        io::ErrorKind::AlreadyExists => format!("There is a file {} already.", shown(path)),
        _ => format!("{} can't be written.", shown(path)),
    };
    let folder = path.parent().unwrap_or(Path::new("/"));
    let mut name = std::ffi::OsString::from(".");
    name.push(path.file_name().unwrap_or_default());
    name.push(".new");
    let beside = folder.join(name);
    let write = || -> io::Result<()> {
        // Left over from a power cut.
        let _ = std::fs::remove_file(&beside);
        let mut options = OpenOptions::new();
        let mut file = options
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&beside)?;
        file.write_all(content)?;
        file.sync_all()?;
        match is_new {
            true => rename_to_new(&beside, path)?,
            false => std::fs::rename(&beside, path)?,
        }
        File::open(folder)?.sync_all()
    };
    let done = write().map_err(failed);
    if is_new || done.is_err() {
        let _ = std::fs::remove_file(&beside);
    }
    done
}

/// Never over a file that is there. A drive with FAT knows no second name for a file, and a few network drives don't know this kind of
/// renaming. All of them know one of both.
fn rename_to_new(from: &Path, to: &Path) -> io::Result<()> {
    use rustix::fs::{CWD, RenameFlags, renameat_with};
    match renameat_with(CWD, from, CWD, to, RenameFlags::NOREPLACE) {
        Err(rustix::io::Errno::INVAL) => std::fs::hard_link(from, to),
        done => Ok(done?),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn only_the_owner_reads_it_and_only_the_same_file_goes() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("a.csv");
        write(&file, b"one", true).unwrap();
        let mode = std::fs::metadata(&file).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        assert!(
            write(&file, b"two", true)
                .unwrap_err()
                .starts_with("There is a file")
        );
        assert_eq!(std::fs::read(&file).unwrap(), b"one");
        let (_, was) = open(&file).unwrap();
        write(&file, b"two", false).unwrap();
        assert!(delete(&file, was).is_err());
        let (_, was) = open(&file).unwrap();
        delete(&file, was).unwrap();
        assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 0);
        // The passwords are behind the link, and not in it.
        let real = folder.path().join("real.csv");
        write(&real, b"three", true).unwrap();
        std::os::unix::fs::symlink(&real, &file).unwrap();
        let (_, was) = open(&file).unwrap();
        delete(&file, was).unwrap();
        assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 0);
        assert!(open(folder.path()).is_err());
        assert!(write(&folder.path().join("no/x"), b"", true).is_err());
    }
}
