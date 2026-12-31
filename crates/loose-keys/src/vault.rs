//! The real Doma Keys, for what this crate moves itself and for the helpers of AWS and Docker.

use crate::helpers::{Given, Gives};
use crate::outside::{Compared, Entry, Sort, Trouble, Vault};
use doma_key_programs::keys::tidy;
use doma_keys::{Client, Find, Kind, NewEntry, Refusal, Wants, field};
use std::collections::BTreeSet;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

/// How to reach it. It ends a connection that is quiet for long, so each question has one of its own.
#[derive(Debug, Clone, Default)]
pub struct DomaKeys {
    /// Only in tests.
    socket: Option<PathBuf>,
}

impl DomaKeys {
    pub fn at(socket: PathBuf) -> DomaKeys {
        DomaKeys {
            socket: Some(socket),
        }
    }

    pub fn connect(&self) -> Result<Client, Refusal> {
        match &self.socket {
            Some(socket) => Client::at(socket),
            None => Client::connect(),
        }
    }
}

impl From<Refusal> for Trouble {
    fn from(why: Refusal) -> Trouble {
        match why {
            Refusal::NotThere => Trouble::Missing,
            Refusal::Locked => Trouble::Locked,
            why => Trouble::Other(why.to_string()),
        }
    }
}

/// These name the one value of an entry. Every other name is one that a program has for it in its environment.
const THE_VALUE: [&str; 3] = ["key", "password", "token"];

/// The server that a key is for, as a question names it. Nobody gets a key for another one.
fn server(purpose: &str) -> &str {
    match purpose.split_once(':') {
        Some(("aws", _)) => "amazonaws.com",
        Some(("hcloud", _)) => "api.hetzner.cloud",
        Some(("pypi", "pypi")) => "pypi.org",
        Some(("pypi", "testpypi")) => "test.pypi.org",
        Some(("docker" | "git" | "npm", server)) => server,
        _ => "",
    }
}

fn for_keys(entry: &Entry) -> Result<NewEntry, Trouble> {
    let kind = match entry.sort {
        Sort::Token => Kind::Token,
        Sort::Ssh => Kind::SshKey,
        Sort::File => Kind::Note,
    };
    let new = NewEntry::new(kind, &entry.name)
        .with(field::WEBSITE, server(&entry.purpose))
        .with(field::USER, entry.user.as_deref().unwrap_or_default())
        .moved_from(&entry.was_in);
    let mut new = match entry.sort {
        Sort::Ssh => new,
        _ => new.with(field::FROM, &entry.purpose),
    };
    // The text of a note is secret, and this one isn't one.
    if entry.sort != Sort::File {
        new = new.with(field::NOTE, &entry.note);
    }
    for (name, value) in &entry.values {
        let name = match entry.sort {
            Sort::Ssh => field::PRIVATE_KEY.into(),
            Sort::File => field::FILE.into(),
            Sort::Token if THE_VALUE.contains(&name.as_str()) => field::TOKEN.into(),
            Sort::Token => format!("{}{name}", field::VALUE),
        };
        new = new.with_secret(&name, value.clone());
    }
    if entry.sort == Sort::Ssh {
        // The same key is the same entry, wherever it was. Its public half says which one it is.
        tidy(&mut new).map_err(Trouble::Other)?;
    }
    Ok(new)
}

impl Vault for DomaKeys {
    fn is_open(&mut self) -> Result<(), Trouble> {
        match self.connect()?.status()?.is_open() {
            true => Ok(()),
            false => Err(Trouble::Locked),
        }
    }

    fn compare(&mut self, entry: &Entry) -> Result<Compared, Trouble> {
        let compared = self.connect()?.compare(for_keys(entry)?)?;
        Ok(Compared {
            is_same: compared.is_same,
            has_other: !compared.other.is_empty(),
            file_may_go: compared.file_may_go,
        })
    }

    fn keep(&mut self, entry: &Entry) -> Result<(), Trouble> {
        self.connect()?.keep(for_keys(entry)?, false)?;
        Ok(())
    }

    fn left_file(&mut self, entry: &Entry) -> Result<(), Trouble> {
        let mut keys = self.connect()?;
        if let Some(id) = keys.compare(for_keys(entry)?)?.id {
            keys.left_file(Some(&id), &entry.was_in)?;
        }
        Ok(())
    }
}

/// Tells Doma Keys what has left its file without a word: somebody has taken it out by hand, or a program has moved it. Nobody knows since when, so it
/// counts until now. `may_open` keeps this from opening a protected file.
pub fn tell_what_left(keys: &mut Client, home: &Path, may_open: impl Fn(&str) -> bool) {
    let names = keys.names().unwrap_or_default();
    let files = names.iter().flat_map(|name| &name.was_in);
    let files: BTreeSet<&str> = files
        .filter(|was| was.still)
        .filter_map(|was| was.file.strip_prefix("~/"))
        .collect();
    for file in files {
        let is_gone = match home.join(file).symlink_metadata() {
            Err(why) => why.kind() == ErrorKind::NotFound,
            Ok(_) => may_open(file) && crate::look::is_empty(home, file),
        };
        if is_gone {
            // Only the owner's own `doma` and the windows may say it.
            let _ = keys.left_file(None, &format!("~/{file}"));
        }
    }
}

impl Gives for DomaKeys {
    fn give(&mut self, purpose: &str, names: &[&str]) -> Result<Option<Given>, Trouble> {
        let mut keys = self.connect()?;
        // Looking at the names asks nobody. Docker wants to know about servers that need no password, too.
        let known = keys.names()?;
        let Some(there) = known.iter().find(|name| name.from == purpose) else {
            return Ok(None);
        };
        let mut fields = Vec::new();
        for name in names {
            match THE_VALUE.contains(name) {
                true => fields.push(field::TOKEN),
                false if there.values.iter().any(|own| own == name) => fields.push(name),
                false => {}
            }
        }
        let wants = || Wants::Server {
            name: server(purpose).into(),
        };
        let find = || Find::From(purpose.into());
        let with_user = [&[field::USER][..], &fields].concat();
        let values = match keys.give(find(), &with_user, wants()) {
            // It has no name of an account. That is seen before anybody is asked.
            Err(Refusal::NoSuchEntry) => keys.give(find(), &fields, wants())?,
            values => values?,
        };
        let (mut user, mut given) = (None, Vec::new());
        for (name, value) in values {
            match name.as_str() {
                field::USER => user = Some(value.reveal().to_owned()),
                field::TOKEN => given.push(("password".to_owned(), value)),
                _ => given.push((name, value)),
            }
        }
        Ok(Some(Given {
            user,
            values: given,
        }))
    }

    fn keep(&mut self, entry: &Entry) -> Result<(), Trouble> {
        // `docker login` again brings a new password for the same server, and the owner has just typed that one.
        let mut keys = self.connect()?;
        let new = for_keys(entry)?;
        match keys.keep(new.clone(), false) {
            Err(Refusal::OtherValue(_)) => keys.keep(new, true)?,
            kept => kept?,
        };
        Ok(())
    }
}
