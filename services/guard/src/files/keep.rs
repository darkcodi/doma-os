//! What outlives this service: the list on the disk, and beside it in memory what holds until the computer starts again.

use super::kernel::Key;
use doma_guard::files::{InRoom, Rules};
use doma_guard::{Grant, files::Program};
use jiff::Timestamp;
use rustix::fs::{Mode, OFlags};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Write};
use std::os::fd::AsFd;
use std::path::{Path, PathBuf};

/// `/var/lib/doma/guard/files.json`: the copy of the list that counts.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Kept {
    pub rules: Rules,
    /// What the profile said the last time, or nothing if that was never.
    pub last: Option<Rules>,
    /// Something was protected on this computer before.
    pub has_begun: bool,
    /// What the profile said when nobody answered. It counts as seen when it says the same again.
    pub open: Option<Rules>,
    /// The usual things that were there when this began on this computer.
    pub began_with: Vec<String>,
    /// What is in the Trash, by where it really is there.
    pub in_trash: BTreeMap<PathBuf, Trashed>,
    /// Where each folder of the list has really been since it is protected, if a link led there: all of these stay protected. Every program can
    /// change that link, so the last one alone could be a decoy. The owner lets go of them by taking the line off the list.
    pub led_to: BTreeMap<String, Vec<PathBuf>>,
    /// Since when each thing on the list has been protected without a gap, for `doma hit`. **A visit to an older Doma isn't in here,** because
    /// nobody writes that down.
    pub since: BTreeMap<String, Timestamp>,
}

/// Something that Explorer has moved to the Trash.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Trashed {
    /// The thing that it was from.
    pub thing: String,
    /// The folder `files` of its Trash. Without that one, it isn't gone, but out of reach.
    pub trash: PathBuf,
}

/// `/run/doma-guard/files.json`: which processes may open something. All of them are gone after the next start of the computer.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Running {
    /// Explorer and the profile service, and how far that reaches.
    pub here: Vec<(Key, u8)>,
    pub rooms: Vec<OpenRoom>,
    pub picked: Vec<Picked>,
    pub given: Vec<Given>,
}

/// An app that runs in its room.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct OpenRoom {
    /// `doma-room`, which everything in there comes from.
    pub who: Key,
    pub room: InRoom,
    /// Its package is the one that it says.
    pub is_real: bool,
    /// Checked against the live process on every start of the guard. This right never comes from the disk.
    #[serde(skip)]
    pub supervisor: Option<PathBuf>,
    /// Only the first refused inspection of this room goes to the journal.
    #[serde(skip)]
    pub refused_inspection: bool,
}

impl OpenRoom {
    pub fn supervisor(&self) -> Option<&Path> {
        let program = self.supervisor.as_deref()?;
        let listed = self.room.listed();
        (self.is_real && matches!(listed, Program::Package { .. }) && self.room.is(&listed))
            .then_some(program)
    }
}

/// Files that the owner has picked in a dialog, for one process.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Picked {
    pub thing: String,
    pub files: Vec<PathBuf>,
    pub who: Key,
    pub reach: u8,
}

/// Something that is allowed for a while.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Given {
    pub thing: String,
    pub who: Key,
    pub reach: u8,
    /// In milliseconds since the computer started.
    pub until: u64,
    /// As the list **Allowed now** has it. Its number is another one after a restart of this service.
    pub grant: Grant,
}

/// A program and what people call it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Known {
    pub name: String,
    pub icon: String,
    pub program: Option<Program>,
}

/// Writes a file anew and only then puts it in the place of the old one. So a full disk or a power cut leaves the old one as it was.
pub fn write(file: &Path, text: &[u8]) -> io::Result<()> {
    let new = file.with_extension("new");
    let done = (|| {
        let mut to = fs::File::create(&new)?;
        to.write_all(text)?;
        to.sync_all()?;
        fs::rename(&new, file)?;
        let folder = file.parent().unwrap_or("/".as_ref());
        let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC;
        rustix::fs::fsync(rustix::fs::open(folder, flags, Mode::empty())?.as_fd())?;
        Ok(())
    })();
    if done.is_err() {
        let _ = fs::remove_file(&new);
    }
    done
}

pub fn save(file: &Path, what: &impl Serialize) -> io::Result<()> {
    write(
        file,
        &serde_json::to_vec_pretty(what).map_err(io::Error::other)?,
    )
}

/// What a file says. `None` if there is none. One that nobody can read is put aside, and then it is as if there were none.
pub fn load<T: DeserializeOwned>(file: &Path) -> Option<T> {
    let text = match fs::read(file) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return None,
        Err(error) => {
            tracing::error!("{} can't be read: {error}", file.display());
            return None;
        }
    };
    match serde_json::from_slice(&text) {
        Ok(read) => Some(read),
        Err(error) => {
            let broken = file.with_extension("json.broken");
            tracing::error!(
                "{} is damaged, and is {} now: {error}",
                file.display(),
                broken.display()
            );
            let _ = fs::rename(file, broken);
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_damaged_file_is_put_aside() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("files.json");
        assert_eq!(load::<Kept>(&file), None);
        let mut kept = Kept::default();
        let of = Trashed {
            thing: "~/Documents".into(),
            trash: "/home/sam".into(),
        };
        kept.in_trash.insert("/home/sam/x".into(), of);
        kept.rules.on = false;
        save(&file, &kept).unwrap();
        assert_eq!(load(&file), Some(kept.clone()));
        fs::write(&file, "{\"rules\":").unwrap();
        assert_eq!(load::<Kept>(&file), None);
        assert!(!file.exists() && folder.path().join("files.json.broken").exists());
        // A newer one can have more, and an older one less.
        fs::write(&file, r#"{"rules":{"on":false},"new":1}"#).unwrap();
        assert!(!load::<Kept>(&file).unwrap().rules.on);
    }

    #[test]
    fn a_file_that_cant_be_written_stays_as_it_was() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("files.json");
        write(&file, b"old").unwrap();
        fs::create_dir(folder.path().join("files.new")).unwrap();
        assert!(write(&file, b"new").is_err());
        assert_eq!(fs::read(&file).unwrap(), b"old");
        assert!(write(&folder.path().join("none/x"), b"").is_err());
    }
}
