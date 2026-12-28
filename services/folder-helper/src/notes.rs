//! Notes about moves that are under way.
//!
//! A note is written before anything happens, and removed when everything has. Whoever finds one knows that the power
//! went out, and how far the move had come.

use crate::disk;
use crate::error::{Error, Result, Say};
use crate::job::Steps;
use crate::path::HomePath;
use rustix::fd::OwnedFd;
use rustix::fs::AtFlags;
use rustix::io::Errno;
use serde::{Deserialize, Serialize};

/// How far a move has come. Each step is on the disk before anything of the next one happens.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Stage {
    /// The copy may be half done. The original is complete, and nothing refers to the copy.
    Noted,
    /// The copy is complete and on the disk. Now it moves to its place.
    Copied,
    /// It is in its place and may be mounted, so programs may already have changed it.
    Mounted,
    /// The original was compared once more. Only the list is missing.
    Compared,
}

/// Which way the files go.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Kind {
    /// Into persistent storage.
    #[default]
    Keep,
    /// Out of it, to a previous root, because the rule went away.
    Clear,
}

/// `/persistent/doma/moves/<id>.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Note {
    pub version: u32,
    #[serde(default)]
    pub kind: Kind,
    pub user: String,
    pub uid: u32,
    /// Starts with `~/`.
    pub path: String,
    pub step: Stage,
    /// RFC 3339.
    pub started: String,
    /// [`Kind::Keep`]: the ID of the root that has the original. After a power cut, it is one of the previous roots.
    /// [`Kind::Clear`]: the name of the previous root that gets the files.
    pub root: String,
    /// The owner changed their mind after the copy was mounted. The folder stays until the next restart.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub stopped: bool,
    /// The folder is in the list that somebody edited, and nobody has clicked on anything. If it leaves the list again,
    /// the note goes too.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub listed: bool,
    /// The file's name without `.json`, and the name of the folder for the copy.
    #[serde(skip)]
    pub id: String,
}

impl Note {
    pub fn path(&self) -> Result<HomePath> {
        HomePath::parse(&self.path)
    }

    /// Writes the note, and returns once it is on the disk.
    pub fn save(&self, moves: &OwnedFd, steps: &dyn Steps) -> Result<()> {
        let say = || format!("The note about {} can't be saved", self.path);
        let (name, text) = self.as_file()?;
        disk::write_whole(moves, &name, &text, steps).or_say(say)
    }

    /// Saves several notes, and waits for the disk only once.
    pub fn save_all(notes: &[Note], moves: &OwnedFd, steps: &dyn Steps) -> Result<()> {
        let files: Vec<_> = notes.iter().map(Note::as_file).collect::<Result<_>>()?;
        disk::write_together(moves, &files, steps)
            .or_say(|| "The notes about the folders can't be saved".into())
    }

    fn as_file(&self) -> Result<(String, Vec<u8>)> {
        let text = serde_json::to_vec(self).map_err(|e| {
            Error::failed(format!("The note about {} can't be saved: {e}.", self.path))
        })?;
        Ok((format!("{}.json", self.id), text))
    }

    /// Says that the move has come this far.
    pub fn advance(&mut self, step: Stage, moves: &OwnedFd, steps: &dyn Steps) -> Result<()> {
        self.step = step;
        self.save(moves, steps)
    }

    /// Removes the note and then what is left of the copy. The other way round, a power cut in between would leave a
    /// note about a copy that isn't whole any more.
    pub fn remove(&self, moves: &OwnedFd) -> Result<()> {
        let say = || format!("The note about {} can't be removed", self.path);
        let name = disk::c_name(format!("{}.json", self.id).as_bytes()).or_say(say)?;
        match rustix::fs::unlinkat(moves, &*name, AtFlags::empty()) {
            Ok(()) | Err(Errno::NOENT) => {}
            Err(e) => return Err(e).or_say(say),
        }
        rustix::fs::fsync(moves).or_say(say)?;
        remove_copy(moves, &self.id);
        Ok(())
    }
}

/// Removes a copy that nobody needs. A failure only costs space until the next boot tries again.
pub fn remove_copy(moves: &OwnedFd, id: &str) {
    let removed = disk::c_name(id.as_bytes())
        .and_then(|name| disk::remove(moves, &name, &crate::job::NoSteps));
    if let Err(e) = removed {
        tracing::warn!("A copy that isn't needed any more can't be removed: {e}");
    }
}

/// The notes about keeping exactly this folder.
pub fn about(moves: &OwnedFd, user: &str, path: &HomePath) -> Result<Vec<Note>> {
    let mut notes = all(moves)?;
    notes.retain(|n| {
        n.kind == Kind::Keep && n.user == user && n.path().is_ok_and(|other| other == *path)
    });
    Ok(notes)
}

/// All notes, the oldest first. One that can't be read is left where it is, together with its copy.
pub fn all(moves: &OwnedFd) -> Result<Vec<Note>> {
    let say = || "The notes about moves can't be read".to_string();
    let mut notes = Vec::new();
    for name in disk::names(moves).or_say(say)? {
        let Some(id) = name.to_str().ok().and_then(|n| n.strip_suffix(".json")) else {
            continue;
        };
        let Some(text) = disk::read_whole(moves, &format!("{id}.json"), 1 << 20).or_say(say)?
        else {
            continue;
        };
        match serde_json::from_slice::<Note>(&text) {
            Ok(mut note) => {
                note.id = id.to_string();
                notes.push(note);
            }
            Err(e) => tracing::error!("The note {id} is damaged and stays as it is: {e}"),
        }
    }
    notes.sort_by(|a, b| (&a.started, &a.id).cmp(&(&b.started, &b.id)));
    Ok(notes)
}

/// Removes copies whose note is gone, and notes that never got their name.
pub fn sweep(moves: &OwnedFd) -> Result<()> {
    let names = disk::names(moves).or_say(|| "The notes about moves can't be read".into())?;
    for name in &names {
        let Ok(text) = name.to_str() else { continue };
        let has_note = names
            .iter()
            .any(|n| n.to_str() == Ok(format!("{text}.json").as_str()));
        if text.starts_with('.') || (!text.ends_with(".json") && !has_note) {
            remove_copy(moves, text);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::job::NoSteps;
    use std::fs;

    fn note(id: &str, started: &str) -> Note {
        Note {
            version: 1,
            kind: Kind::Keep,
            user: "amber".into(),
            uid: 1000,
            path: "~/Sample".into(),
            step: Stage::Noted,
            started: started.into(),
            root: "abc".into(),
            stopped: false,
            listed: false,
            id: id.into(),
        }
    }

    #[test]
    fn notes_are_found_again_and_leftovers_go() {
        let dir = tempfile::tempdir().unwrap();
        let moves = disk::open_own(dir.path()).unwrap();
        let mut second = note("a", "2026-12-24T12:00:01Z");
        let first = note("b", "2026-12-24T12:00:00Z");
        second.save(&moves, &NoSteps).unwrap();
        first.save(&moves, &NoSteps).unwrap();
        second.advance(Stage::Copied, &moves, &NoSteps).unwrap();
        fs::create_dir_all(dir.path().join("a/files")).unwrap();
        fs::create_dir_all(dir.path().join("orphan/files/x")).unwrap();
        fs::write(dir.path().join(".c.json.new"), "half").unwrap();
        fs::write(dir.path().join("d.json"), "{damaged").unwrap();
        fs::create_dir(dir.path().join("d")).unwrap();

        assert_eq!(all(&moves).unwrap(), [first.clone(), second.clone()]);
        sweep(&moves).unwrap();
        assert!(dir.path().join("a/files").exists());
        assert!(!dir.path().join("orphan").exists());
        assert!(!dir.path().join(".c.json.new").exists());
        assert!(dir.path().join("d").exists() && dir.path().join("d.json").exists());

        second.remove(&moves).unwrap();
        assert!(!dir.path().join("a").exists());
        assert_eq!(all(&moves).unwrap(), [first]);
    }

    #[test]
    fn looks_as_described() {
        let text = serde_json::to_string(&note("a", "2026-12-24T12:00:01Z")).unwrap();
        assert_eq!(
            text,
            r#"{"version":1,"kind":"keep","user":"amber","uid":1000,"path":"~/Sample","step":"noted","started":"2026-12-24T12:00:01Z","root":"abc"}"#
        );
        assert!(Stage::Noted < Stage::Copied && Stage::Mounted < Stage::Compared);
    }
}
