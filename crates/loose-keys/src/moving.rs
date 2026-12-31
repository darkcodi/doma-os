//! The move of a key into Doma Keys.
//!
//! 1. Doma Keys keeps it, and says that it has exactly this value.
//! 2. The program that needs the key learns to ask Doma Keys.
//! 3. What has to stand beside the file is there: a note.
//! 4. The file is still as it was read. Only then the key goes out of it.
//! 5. The list says where it went.
//!
//! So a stop at any point leaves the key in the file, in Doma Keys, or in both, and doing it again ends the same way. Nothing makes a
//! copy of the file: it would have the key in it. **Before the owner has typed the 24 words, nothing changes in any file:** one forgotten
//! password would lose the key.
//!
//! The tokens of Cargo and `gh`, a `.env` and the keys in `~/.ssh` move in other ways, see [`Way::mover`](crate::Way::mover).

use crate::kinds::{self, At, Beside, Left, Needs, Odd};
use crate::outside::{Entry, Trouble, Vault};
use crate::way::{self, Mover};
use crate::{List, read};
use std::io;
use std::path::{Path, PathBuf};
use zeroize::Zeroizing;

const LARGEST: u64 = 32 * 1024 * 1024;

/// What has just been done. For tests, which let the power fail there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Kept,
    Compared,
    SetUp,
    Beside,
    Changed,
    Noted,
}

#[derive(Debug, thiserror::Error)]
pub enum Failed {
    #[error("{0}")]
    Vault(#[from] Trouble),
    #[error("{0}")]
    Odd(#[from] Odd),
    #[error("Doma Keys has another value than the file. The file stays as it is.")]
    Different,
    #[error(
        "There is another key for “{0}” already, and Doma can't tell which one counts. The file stays as it is."
    )]
    Other(String),
    #[error("The file has changed in the meantime. Try it again.")]
    Meanwhile,
    #[error(
        "The settings of AWS get this key from another program already. The file stays as it is."
    )]
    Taken,
    /// The key is still in the file.
    #[error("{0} can't be changed: {1}")]
    File(String, #[source] io::Error),
    #[error("stopped")]
    Stopped,
}

/// Where a move leads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Done {
    /// The names of the entries in Doma Keys.
    pub to: Vec<String>,
    /// The key is in Doma Keys, and stays in its file, too, until the owner has typed the 24 words.
    pub waits_for_words: bool,
}

pub struct Move<'a> {
    pub home: &'a Path,
    pub state: &'a Path,
    pub path: &'a str,
    pub what: &'a str,
}

impl Move<'_> {
    pub fn run(&self, vault: &mut dyn Vault) -> Result<Done, Failed> {
        self.run_until(vault, &mut |_| true)
    }

    /// `goes_on` says after each step whether there is a next one.
    pub fn run_until(
        &self,
        vault: &mut dyn Vault,
        goes_on: &mut dyn FnMut(Step) -> bool,
    ) -> Result<Done, Failed> {
        let mut step = |step| {
            if goes_on(step) {
                Ok(())
            } else {
                Err(Failed::Stopped)
            }
        };
        let way = way::way_of(self.path, self.what);
        vault.is_open()?;
        if way.mover(self.path) != Some(Mover::Here) {
            return Err(Trouble::Other("This key can't move.".into()).into());
        }
        let file = self.home.join(self.path);
        let failed = |error| Failed::File(self.name(), error);
        let content = read::read(&file, LARGEST).map_err(failed)?;
        let at = At {
            home: self.home,
            path: self.path,
            what: self.what,
        };
        let taken = kinds::take(way, &at, &content.bytes)?;

        // Neither in the file nor in Doma Keys may another key be for the same thing.
        for (number, entry) in taken.entries.iter().enumerate() {
            let is_twice =
                |other: &Entry| other.purpose == entry.purpose && other.values != entry.values;
            if taken.entries[..number].iter().any(is_twice) || vault.compare(entry)?.has_other {
                return Err(Failed::Other(crate::words::clean(&entry.name)));
            }
        }
        for entry in &taken.entries {
            vault.keep(entry)?;
        }
        step(Step::Kept)?;
        let mut may_go = true;
        for entry in &taken.entries {
            let compared = vault.compare(entry)?;
            if !compared.is_same {
                return Err(Failed::Different);
            }
            may_go &= compared.file_may_go;
        }
        step(Step::Compared)?;
        let names = taken.entries.iter().map(|entry| entry.name.clone());
        let to: Vec<String> = names.collect();
        if !may_go {
            return Ok(Done {
                to,
                waits_for_words: true,
            });
        }
        self.set_up(&taken.needs)?;
        step(Step::SetUp)?;

        let text = match &taken.left {
            Left::Text(text) => Some(Zeroizing::new(text.clone().into_bytes())),
            Left::Bytes(bytes) => Some(Zeroizing::new(bytes.clone())),
            Left::Gone(beside) => {
                put_beside(beside).map_err(failed)?;
                None
            }
        };
        step(Step::Beside)?;
        let now = read::read(&file, LARGEST).map_err(failed)?;
        if now.bytes != content.bytes || now.stamp.file != content.stamp.file {
            return Err(Failed::Meanwhile);
        }
        match &text {
            Some(bytes) => read::replace(&file, bytes, content.mode).map_err(failed)?,
            None => read::remove(&file).map_err(failed)?,
        }
        step(Step::Changed)?;
        // One out of the middle of a text has no file that it could go back to, and Doma Keys knows of none.
        let has_file = |entry: &&Entry| !entry.was_in.is_empty();
        for entry in taken.entries.iter().filter(has_file) {
            // Without it, `doma hit` counts until somebody looks again.
            if let Err(why) = vault.left_file(entry) {
                tracing::warn!("Doma Keys doesn't know when a key has left its file: {why:?}");
            }
        }
        let noted = List::change(self.state, |list| {
            list.note_move(self.path, self.what, &to.join(", "))
        });
        // The key is where it belongs. Only the note about it is missing.
        if let Err(error) = noted {
            tracing::warn!("The list of keys can't be changed: {error}");
        }
        step(Step::Noted)?;
        Ok(Done {
            to,
            waits_for_words: false,
        })
    }

    fn name(&self) -> String {
        crate::words::place(self.path)
    }

    fn set_up(&self, needs: &Needs) -> Result<(), Failed> {
        match needs {
            Needs::Nothing => {}
            Needs::Aws(profiles) => {
                for profile in profiles {
                    let file = self.home.join(".aws/config");
                    let edited = edit(self.home, &file, |text| kinds::aws_settings(text, profile));
                    if !edited.map_err(|error| Failed::File("~/.aws/config".into(), error))? {
                        return Err(Failed::Taken);
                    }
                }
            }
            Needs::Git(servers) => {
                // Git writes into the second one only where the first one is missing.
                let (first, second) = (
                    self.home.join(".gitconfig"),
                    self.home.join(".config/git/config"),
                );
                let file = if first.symlink_metadata().is_err() && second.symlink_metadata().is_ok()
                {
                    second
                } else {
                    first
                };
                for server in servers {
                    let edited = edit(self.home, &file, |text| {
                        Some(kinds::git_settings(text, server))
                    });
                    edited.map_err(|error| Failed::File("The settings of Git".into(), error))?;
                }
            }
        }
        Ok(())
    }
}

/// Changes the settings of a program. Returns false if `change` doesn't want to.
fn edit(home: &Path, file: &Path, change: impl FnOnce(&str) -> Option<String>) -> io::Result<bool> {
    let odd = |why: &str| io::Error::new(io::ErrorKind::InvalidInput, why);
    // Some people keep their settings in another folder and link them. Only inside of the home folder, somebody may change them there.
    let file: PathBuf = match file.symlink_metadata() {
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            read::folder_for(file)?;
            let text = change("").ok_or_else(|| odd("nothing fits"))?;
            return read::replace(file, text.as_bytes(), 0o600).map(|()| true);
        }
        Err(error) => return Err(error),
        Ok(_) => file.canonicalize()?,
    };
    if !file.starts_with(home.canonicalize()?) {
        return Err(odd("it is a link to a file outside of your home folder"));
    }
    let content = read::read(&file, 4 * 1024 * 1024)?;
    let text = std::str::from_utf8(&content.bytes).map_err(|_| odd("it isn't text"))?;
    let Some(new) = change(text) else {
        return Ok(false);
    };
    if new != text {
        read::replace(&file, new.as_bytes(), content.mode)?;
    }
    Ok(true)
}

/// Puts what belongs beside the file there. What is there already stays.
fn put_beside(beside: &Beside) -> io::Result<()> {
    match beside {
        Beside::Note(path, text) if path.symlink_metadata().is_err() => {
            read::replace(path, text.as_bytes(), 0o600)
        }
        _ => Ok(()),
    }
}
