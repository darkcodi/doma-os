//! The token of `gh`, those of Cargo, and the values of a `.env` move into Doma Keys, and **back again**.
//!
//! A [`Plan`] says what would change, and touches nothing. [`Plan::run`] does it:
//!
//! 1. Doma Keys keeps the values, and says that it has exactly these.
//! 2. The program that needs them learns to ask Doma Keys.
//! 3. The file is still as it was read. Only then the values go out of it.
//!
//! So a stop at any point leaves them in the file, in Doma Keys, or in both, and doing it again ends the same way. **Before the 24 words are
//! typed, nothing changes in any file,** because one forgotten password would lose everything ([`Moved::waits_for_words`]).
//!
//! The way back is a plan without entries: [`back`] for the window, and one function for each kind.

mod cargo;
mod env;
mod gh;

pub(crate) use cargo::cargo_has_a_token;
pub use cargo::{cargo, cargo_asks_doma, cargo_back, cargo_is, cargo_origins};
pub use env::{Which, env, env_back, env_origin};
pub use gh::{gh, gh_asks_doma, gh_back, gh_is};

use crate::env::{Value, reference, values, written};
use crate::files::{self, Text};
use doma_keys::{Client, Details, NewEntry, Refusal, Secret, field};
use std::io;
use std::path::{Path, PathBuf};
use zeroize::Zeroizing;

/// Where the programs of the owner have their settings.
#[derive(Debug, Clone)]
pub struct Places {
    pub home: PathBuf,
    /// `~/.config`
    pub config: PathBuf,
    /// The folder of `gh`.
    pub gh: PathBuf,
    /// The folder of Cargo.
    pub cargo: PathBuf,
    /// Where `gh` finds Doma Keys.
    pub socket: PathBuf,
}

impl Places {
    /// The usual ones in this home folder.
    pub fn below(home: &Path) -> Places {
        Places {
            home: home.into(),
            config: home.join(".config"),
            gh: home.join(".config/gh"),
            cargo: home.join(".cargo"),
            socket: "/run/doma-keys/gh".into(),
        }
    }

    /// Those of whoever has started this program. `None` without a home folder.
    pub fn of_the_owner() -> Option<Places> {
        let named = |name: &str| {
            let folder = PathBuf::from(std::env::var_os(name)?);
            folder.is_absolute().then_some(folder)
        };
        let usual = Places::below(&named("HOME")?);
        let config = named("XDG_CONFIG_HOME").unwrap_or(usual.config);
        Some(Places {
            gh: named("GH_CONFIG_DIR").unwrap_or_else(|| config.join("gh")),
            config,
            cargo: named("CARGO_HOME").unwrap_or(usual.cargo),
            socket: doma_keys::door::folder().map_or(usual.socket, |folder| folder.join("gh")),
            home: usual.home,
        })
    }

    /// `~/.cargo/credentials.toml`, for people and for [`field::WAS_IN`].
    pub fn short(&self, path: &Path) -> String {
        match path.strip_prefix(&self.home) {
            Ok(rest) => format!("~/{}", rest.display()),
            Err(_) => path.display().to_string(),
        }
    }

    /// The other way round.
    fn whole(&self, short: &str) -> PathBuf {
        match short.strip_prefix("~/") {
            Some(rest) => self.home.join(rest),
            None => short.into(),
        }
    }
}

/// Where a program gets its token. Looking doesn't ask anybody, and doesn't open the keyring.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Uses {
    /// It has none, or it is somewhere else.
    Nothing,
    DomaKeys,
    /// In this file, as people write it. `gh auth login` writes one there again.
    AFile(String),
    /// Or it puts one there, if it finds one. It asks for it by itself, and sees it.
    TheKeyring,
}

/// Why there is no plan, or why it stopped. Each is a sentence for people, and none has a value in it.
#[derive(Debug, thiserror::Error)]
pub enum Failed {
    #[error("{0}")]
    Keys(#[from] Refusal),
    /// The name of the entry.
    #[error("“{0}” in Doma Keys has another value than the file. One of the two would be lost.")]
    OtherValue(String),
    #[error("{0} has changed in the meantime. Try it again.")]
    Meanwhile(String),
    #[error("{0} can't be changed: {1}.")]
    File(String, #[source] io::Error),
    #[error("{0}")]
    Odd(String),
    /// Only in tests.
    #[error("stopped")]
    Stopped,
}

fn odd<T>(why: impl Into<String>) -> Result<T, Failed> {
    Err(Failed::Odd(why.into()))
}

/// What becomes of a file.
enum After {
    Text(Zeroizing<String>),
    /// These places get a reference to the value of that name.
    References(Vec<(std::ops::Range<usize>, String)>),
    Gone,
}

struct Change {
    path: PathBuf,
    before: Option<Text>,
    after: After,
    says: String,
}

/// A file that is about to change, and what is in it now.
struct Open {
    path: PathBuf,
    before: Option<Text>,
}

impl Open {
    fn at(places: &Places, path: &Path) -> Result<Open, Failed> {
        let failed = |error| Failed::File(places.short(path), error);
        let path = files::real(path).map_err(failed)?;
        let before = files::read(&path).map_err(failed)?;
        Ok(Open { path, before })
    }

    fn text(&self) -> &str {
        self.before
            .as_ref()
            .map_or("", |before| before.text.as_str())
    }

    /// `None` if it would stay the same.
    fn change(self, text: impl Into<Zeroizing<String>>, says: String) -> Option<Change> {
        let text = text.into();
        (*text != self.text()).then_some(Change {
            path: self.path,
            before: self.before,
            after: After::Text(text),
            says,
        })
    }
}

/// What a move is about to do. Nothing of it has happened yet.
#[derive(Default)]
pub struct Plan {
    entries: Vec<NewEntry>,
    /// The settings first, and then the file that has the values.
    changes: Vec<Change>,
    /// `gh` has its token in the keyring. It takes it out itself, once everything else is done: the program, and the account.
    signs_out: Option<(PathBuf, String)>,
    notes: Vec<String>,
}

/// What came of it.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Moved {
    /// The names of the entries in Doma Keys.
    pub entries: Vec<String>,
    /// The values are in Doma Keys, and stay in their file too, until the owner has typed the 24 words. A button should lead there.
    pub waits_for_words: bool,
    /// `gh` couldn't take its token out of the keyring, so a copy is still there.
    pub stays_in_the_keyring: bool,
}

impl Plan {
    /// Nothing to do: there is nothing to move, or it has moved already.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty() && self.changes.is_empty()
    }

    pub fn entries(&self) -> &[NewEntry] {
        &self.entries
    }

    /// Each change as a sentence, for the window or the terminal, before or after it is done.
    pub fn says(&self) -> impl Iterator<Item = &str> {
        self.changes.iter().map(|change| change.says.as_str())
    }

    /// What stays as it is, and what somebody should know.
    pub fn notes(&self) -> impl Iterator<Item = &str> {
        self.notes.iter().map(String::as_str)
    }

    /// Puts the values into Doma Keys and takes them out of their files. With `replaces`, they take the place of another value there, which
    /// stays among the earlier ones. A program hears a question for each entry, and a window of Doma doesn't.
    pub fn run(&self, keys: &mut Client, replaces: bool) -> Result<Moved, Failed> {
        self.run_until(keys, replaces, &mut || true)
    }

    fn run_until(
        &self,
        keys: &mut Client,
        replaces: bool,
        goes_on: &mut dyn FnMut() -> bool,
    ) -> Result<Moved, Failed> {
        let mut may_go = true;
        let mut titles = Vec::new();
        let mut was_in = Vec::new();
        for entry in &self.entries {
            let title = entry.plain(field::TITLE);
            match keys.keep(entry.clone(), replaces) {
                Err(Refusal::OtherValue(_)) => return Err(Failed::OtherValue(title.into())),
                kept => was_in.push((kept?.id, entry)),
            }
            if !goes_on() {
                return Err(Failed::Stopped);
            }
        }
        for entry in &self.entries {
            may_go &= match keys.compare(entry.clone()) {
                Ok(compared) if !compared.is_same => {
                    return Err(Failed::OtherValue(entry.plain(field::TITLE).into()));
                }
                Ok(compared) => compared.file_may_go,
                // A program may not compare, but it has just heard that these values are on the disk.
                Err(Refusal::NotForYou) => keys.status()?.files_may_go(),
                Err(why) => return Err(why.into()),
            };
        }
        if !self.entries.is_empty() {
            // It may have another name there, and a reference needs that one.
            let names = keys.names()?;
            for entry in &self.entries {
                let from = entry.plain(field::FROM);
                let there = names.iter().find(|name| name.from == from);
                let title = there.map_or(entry.plain(field::TITLE), |name| name.title.as_str());
                titles.push(title.to_owned());
            }
        }
        let mut stays_in_the_keyring = false;
        if may_go {
            self.change_files(titles.first().map_or("", String::as_str), goes_on)?;
            if let Some((program, account)) = &self.signs_out {
                stays_in_the_keyring = !gh::sign_out(program, account, &self.changes);
            }
            for (id, entry) in &was_in {
                for file in entry.was_in() {
                    // A program may not say it. Then `doma hit` finds out later, and counts the days until that.
                    let _ = keys.left_file(Some(id), file);
                }
            }
        }
        Ok(Moved {
            entries: titles,
            waits_for_words: !may_go,
            stays_in_the_keyring,
        })
    }

    /// Changes only the files, for a plan that has no entries: the way back.
    pub fn write(&self) -> Result<(), Failed> {
        match self.entries.is_empty() {
            true => self.change_files("", &mut || true),
            false => odd("These values have to be in Doma Keys first."),
        }
    }

    fn change_files(&self, title: &str, goes_on: &mut dyn FnMut() -> bool) -> Result<(), Failed> {
        for change in &self.changes {
            let failed = |error| Failed::File(change.path.display().to_string(), error);
            let before = change.before.as_ref();
            if !files::is_as_before(&change.path, before).map_err(failed)? {
                return Err(Failed::Meanwhile(change.path.display().to_string()));
            }
            let text = match &change.after {
                After::Gone => None,
                After::Text(text) => Some(text.clone()),
                After::References(cuts) => {
                    let mut text = Zeroizing::new(before.map_or("", |it| &it.text).to_owned());
                    // From the end, so that the places before stay right.
                    for (range, name) in cuts.iter().rev() {
                        text.replace_range(range.clone(), &reference(title, name));
                    }
                    Some(text)
                }
            };
            let mode = before.map_or(0o600, |before| before.mode);
            files::write(&change.path, text.as_ref().map(|text| text.as_str()), mode)
                .map_err(failed)?;
            if !goes_on() {
                return Err(Failed::Stopped);
            }
        }
        Ok(())
    }
}

/// The way back for one entry of the window, for **Put everything back…**. `value` fetches a value ([`doma_keys::Reason::File`]).
///
/// `None` for an entry that isn't of these kinds, such as an SSH key. The entry itself stays in Doma Keys. For Cargo, all registries should go
/// back together: the first one already tells Cargo not to ask Doma Keys any more.
pub fn back(
    places: &Places,
    details: &Details,
    mut value: impl FnMut(&str) -> Result<Secret, Refusal>,
) -> Result<Option<Plan>, Failed> {
    let row = &details.row;
    let from = row.from.as_str();
    if from == doma_keys::github::TOKEN {
        let token = value(field::TOKEN)?;
        return gh_back(places, &row.user, &token).map(Some);
    }
    if let Some(registry) = from.strip_prefix("cargo:") {
        let token = value(field::TOKEN)?;
        return cargo_back(places, &[(registry, token)]).map(Some);
    }
    let Some(origin) = from.strip_prefix("project:") else {
        return Ok(None);
    };
    let was_in = details
        .fields
        .iter()
        .filter(|field| field.name.starts_with(field::WAS_IN));
    let was_in = was_in.filter_map(|field| field.value.as_deref());
    let file = env::file_of(places, origin, was_in);
    let mut own = Vec::new();
    for name in &row.values {
        own.push((name.clone(), value(&format!("{}{name}", field::VALUE))?));
    }
    env_back(places, &file?, &row.title, &own).map(Some)
}

/// A name from a file, as the name of an entry.
fn title(text: &str) -> String {
    doma_guard::clean(text, 60)
}

#[cfg(test)]
mod tests;
