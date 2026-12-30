//! What a bad package could read, and which keys to replace after it.

use super::{Places, Trace, What};
use jiff::Timestamp;
use serde::Serialize;
use std::path::{Path, PathBuf};

/// A key that a program could take along.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub struct Key {
    /// In a sentence: `the token of gh`, `github.com "PC"`.
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub place: Option<PathBuf>,
    /// When the file was written. The same key can have been in an older file at this place.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub since: Option<Timestamp>,
}

/// What Doma knows about keys beside the files themselves. Protected files and Doma Keys answer that, where they are there.
pub trait Keys: Sync {
    /// Whether only programs on a short list could open this file, all of that time.
    fn is_protected(&self, _file: &Path, _from: Timestamp, _to: Timestamp) -> bool {
        false
    }

    /// Entries of Doma Keys that one of these programs has used in that time: a build script, or whatever ran in one of these folders.
    fn used(&self, _folders: &[String], _from: Timestamp, _to: Timestamp) -> Vec<Key> {
        Vec::new()
    }
}

/// Knows nothing, so every key in a file counts.
#[derive(Debug, Clone, Copy, Default)]
pub struct Unprotected;

impl Keys for Unprotected {}

/// Where programs keep their keys, and what to call them. The files themselves are never opened.
const PLACES: [(&str, &str); 23] = [
    (".ssh/id_ed25519", "your SSH key id_ed25519"),
    (".ssh/id_ed25519_sk", "your SSH key id_ed25519_sk"),
    (".ssh/id_ecdsa", "your SSH key id_ecdsa"),
    (".ssh/id_ecdsa_sk", "your SSH key id_ecdsa_sk"),
    (".ssh/id_rsa", "your SSH key id_rsa"),
    (".config/gh/hosts.yml", "the token of gh"),
    (".cargo/credentials.toml", "the token of crates.io"),
    (".git-credentials", "the passwords of Git"),
    (".npmrc", "the token of npm"),
    (".pypirc", "the token of PyPI"),
    (".netrc", "the passwords in ~/.netrc"),
    (".aws/credentials", "the keys of AWS"),
    (
        ".config/gcloud/credentials.db",
        "the sign-in of Google Cloud",
    ),
    (".azure/msal_token_cache.json", "the sign-in of Azure"),
    (".kube/config", "the keys of Kubernetes"),
    (".docker/config.json", "the sign-ins of Docker"),
    (".gnupg/private-keys-v1.d", "your GPG keys"),
    (".claude/.credentials.json", "the sign-in of Claude Code"),
    (".codex/auth.json", "the sign-in of Codex"),
    (".mozilla/firefox", "the passwords in Firefox"),
    (".config/mozilla/firefox", "the passwords in Firefox"),
    (".local/share/keyrings", "the passwords of apps"),
    (
        ".local/share/TelegramDesktop/tdata",
        "the sign-in of Telegram",
    ),
];

/// Folders that only have keys. Nobody looks for projects there, because Doma may ask the owner about each program that opens one.
pub(crate) fn folders(home: &Path) -> Vec<PathBuf> {
    let own = [
        ".ssh",
        ".gnupg",
        ".password-store",
        ".config/1Password",
        ".config/op",
    ];
    let places = PLACES.iter().map(|(place, _)| *place);
    own.into_iter()
        .chain(places)
        .map(|place| home.join(place))
        .collect()
}

/// What a program could read that a trace is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Reach {
    /// It was only named or fetched, as far as anybody can see.
    #[default]
    Nothing,
    /// It was built where nothing but the project can be seen. If somebody then started a program with it, that saw everything.
    Project,
    /// It ran as every other program of the owner does.
    Home,
    /// It runs as root.
    Everything,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "kebab-case")]
pub struct Exposed {
    pub could_read: Reach,
    /// Those that it could read or use, or could have if somebody started a program with it.
    pub keys: Vec<Key>,
    /// Names of keys that were protected all of that time.
    pub protected: Vec<String>,
}

pub(crate) fn exposed(traces: &[Trace], places: &Places, keys: &dyn Keys) -> Exposed {
    let reach = |trace: &Trace| match trace.what {
        What::Named | What::Downloaded => Reach::Nothing,
        What::Built | What::Ran if trace.is_closed => Reach::Project,
        What::Built | What::Ran => Reach::Home,
        What::Program if trace.is_root => Reach::Everything,
        // In the store, but nothing leads to it and nobody runs it. It may have been started earlier.
        What::Program => Reach::Home,
    };
    let mut exposed = Exposed::default();
    let ran: Vec<&Trace> = traces
        .iter()
        .filter(|trace| reach(trace) > Reach::Nothing)
        .collect();
    exposed.could_read = ran
        .iter()
        .map(|trace| reach(trace))
        .max()
        .unwrap_or_default();
    if ran.is_empty() {
        return exposed;
    }
    let from = ran.iter().filter_map(|trace| trace.from).min();
    let from = from.unwrap_or(Timestamp::UNIX_EPOCH);
    // What is still there may run until today.
    let end = |trace: &&&Trace| {
        if trace.is_there {
            places.now
        } else {
            trace.to.unwrap_or(places.now)
        }
    };
    let to = ran
        .iter()
        .map(|trace| end(&trace))
        .max()
        .unwrap_or(places.now)
        .max(from);
    for (place, name) in PLACES {
        let place = places.home.join(place);
        let Ok(known) = place.symlink_metadata() else {
            continue;
        };
        // Nothing is closed to root.
        let is_closed = exposed.could_read < Reach::Everything;
        if is_closed && keys.is_protected(&place, from, to) {
            exposed.protected.push(name.into());
            continue;
        }
        let since = known
            .modified()
            .ok()
            .and_then(|time| Timestamp::try_from(time).ok());
        exposed.keys.push(Key {
            name: name.into(),
            place: Some(place),
            since,
        });
    }
    let folders: Vec<String> = ran
        .iter()
        .flat_map(|trace| trace.worktree.iter().chain(&trace.project))
        .cloned()
        .collect();
    for key in keys.used(&folders, from, to) {
        if !exposed.keys.contains(&key) {
            exposed.keys.push(key);
        }
    }
    exposed
}
