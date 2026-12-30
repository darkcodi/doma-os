//! The move of a key into Doma Keys.
//!
//! 1. Doma Keys keeps it, and says that it has exactly this value.
//! 2. The program that needs the key learns to ask Doma Keys.
//! 3. What has to stand beside the file is there: the public half of an SSH key, or a note.
//! 4. The file is still as it was read. Only then the key goes out of it.
//! 5. The list says where it went.
//!
//! So a stop at any point leaves the key in the file, in Doma Keys, or in both, and doing it again ends the same way. Nothing makes a
//! copy of the file: it would have the key in it.

use crate::kinds::{self, At, Beside, Left, Needs, Odd};
use crate::outside::{Entry, Kept, Trouble, Vault};
use crate::{List, read, way};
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
        "SSH needs the public half beside this key, and it is missing or belongs to another one. The file stays as it is."
    )]
    WithoutPublic,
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
        if !way.moves() || !vault.serves(way) {
            return Err(Trouble::Other("Doma Keys can't do that for this key yet.".into()).into());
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
            if taken.entries[..number].iter().any(is_twice) || vault.has_other(entry)? {
                return Err(Failed::Other(crate::words::clean(&entry.name)));
            }
        }
        let mut kept: Vec<Kept> = Vec::new();
        for entry in &taken.entries {
            kept.push(vault.keep(entry)?);
        }
        step(Step::Kept)?;
        for (entry, kept) in taken.entries.iter().zip(&kept) {
            if !vault.holds(&kept.id, entry)? {
                return Err(Failed::Different);
            }
        }
        step(Step::Compared)?;
        self.set_up(&taken.needs, vault)?;
        step(Step::SetUp)?;

        let text = match &taken.left {
            Left::Text(text) => Some(Zeroizing::new(text.clone().into_bytes())),
            Left::Bytes(bytes) => Some(Zeroizing::new(bytes.clone())),
            Left::References(text, cuts) => {
                // From the end, so that the places before stay right.
                let mut text = Zeroizing::new(text.clone());
                let mut cuts: Vec<_> = cuts.iter().collect();
                cuts.sort_by_key(|cut| std::cmp::Reverse(cut.range.start));
                for cut in cuts {
                    let reference = vault.reference(&kept[0].id, &taken.entries[0], &cut.name);
                    text.replace_range(cut.range.clone(), &reference);
                }
                Some(Zeroizing::new(text.as_bytes().to_vec()))
            }
            Left::Gone(beside) => {
                let public = kept[0].public.as_ref().or(taken.entries[0].public.as_ref());
                put_beside(beside, public).map_err(|error| error.unwrap_or_else(failed))?;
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
        let to: Vec<String> = taken
            .entries
            .iter()
            .map(|entry| entry.name.clone())
            .collect();
        let noted = List::change(self.state, |list| {
            list.note_move(self.path, self.what, &to.join(", "))
        });
        // The key is where it belongs. Only the note about it is missing.
        if let Err(error) = noted {
            tracing::warn!("The list of keys can't be changed: {error}");
        }
        step(Step::Noted)?;
        Ok(Done { to })
    }

    fn name(&self) -> String {
        crate::words::place(self.path)
    }

    fn set_up(&self, needs: &Needs, vault: &mut dyn Vault) -> Result<(), Failed> {
        match needs {
            Needs::Nothing => {}
            Needs::Vault(way) => vault.set_up(*way)?,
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
fn put_beside(beside: &Beside, public: Option<&String>) -> Result<(), Result<Failed, io::Error>> {
    let (path, text, mode) = match beside {
        Beside::Nothing => return Ok(()),
        Beside::Note(path, text) => (path, text.clone(), 0o600),
        Beside::Public(path) => (path, String::new(), 0o644),
    };
    if path.symlink_metadata().is_ok() {
        // The second word is the key. The third is only a remark.
        let is_same = |public: &String| {
            let there = std::fs::read_to_string(path).unwrap_or_default();
            there.split_whitespace().nth(1) == public.split_whitespace().nth(1)
        };
        return match (beside, public) {
            (Beside::Public(_), Some(public)) if !is_same(public) => Err(Ok(Failed::WithoutPublic)),
            _ => Ok(()),
        };
    }
    let text = match beside {
        Beside::Public(_) => format!("{}\n", public.ok_or(Ok(Failed::WithoutPublic))?.trim_end()),
        _ => text,
    };
    read::replace(path, text.as_bytes(), mode).map_err(Err)
}
