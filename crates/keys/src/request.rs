//! What Doma Keys can be asked over its socket, and what it answers. [`crate::may`] says who may ask for what.
//!
//! A connection has one question after the other, each with one answer. After [`Request::Watch`] or [`Request::Desk`], only [`Event`]s
//! come. **Only add, never rename or remove,** because an older program may still run while a newer service arrives.
//!
//! The enums have the name of what they are around their content, and not beside it (`#[serde(tag)]`, `flatten`). That way, serde reads a
//! secret straight into its place, and keeps no copy of it.

use crate::entry::{Details, NewEntry, Row};
use crate::firefox::{Move, Offer};
use crate::status::{Asking, Computer, Hint, Status, Why};
use crate::{Digits, Id, Secret};
use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::collections::BTreeMap;
use std::fmt;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", rename_all_fields = "kebab-case")]
pub enum Request {
    // ---- For everybody ----
    /// [`Reply::Status`]
    Status,
    /// The password of the owner, or the one from before, if it was changed meanwhile. [`Reply::Status`], also for a wrong one. Wrong ones
    /// take longer and longer.
    Unlock {
        password: Secret,
    },
    Lock,
    /// From now on, only [`Event`]s come: the present state first, then what changes.
    Watch,

    // ---- For programs, which hear a question first ----
    /// SSH keys, tokens and projects by their names. [`Reply::Names`]
    Names,
    /// [`Reply::Values`]. Programs find only what [is for them](crate::Kind::is_for_programs).
    Give {
        find: Find,
        /// The fields. Empty for all values of the entry.
        #[serde(default)]
        fields: Vec<String>,
        wants: Wants,
    },
    /// Puts something in. The same [`field::FROM`](crate::field::FROM) again leads to the same entry, and more values join it. If one of the
    /// values is another one than there, nothing happens ([`Refusal::OtherValue`]), unless `replaces`. [`Reply::Kept`]
    Keep {
        entry: NewEntry,
        #[serde(default)]
        replaces: bool,
    },
    /// Whether an entry with the same [`field::FROM`](crate::field::FROM) has the same values. For whoever has them already.
    /// [`Reply::Compared`]
    Compare {
        entry: NewEntry,
    },

    // ---- For the window ----
    /// All of them, also deleted ones, without the passwords of apps. [`Reply::Rows`]
    Rows {
        /// The passwords of apps, instead of all others.
        #[serde(default)]
        apps: bool,
    },
    /// [`Reply::Details`]
    Details {
        id: Id,
    },
    /// A click on **Show**, **Copy** or **Edit…**. It gets into the log. [`Reply::Secret`]
    Show {
        id: Id,
        field: String,
        /// 0 is what counts now, 1 the value before it.
        #[serde(default)]
        earlier: usize,
        why: Reason,
    },
    /// The one-time code of this moment. Looking at it isn't logged, because the window shows it by itself. [`Reply::Digits`]
    Digits {
        id: Id,
        /// It was copied.
        #[serde(default)]
        copied: bool,
    },
    /// Sets fields, or takes them away. The values before stay as earlier ones.
    Change {
        id: Id,
        fields: Vec<(String, Option<Secret>)>,
    },
    /// Makes an Ed25519 key that never leaves the service. [`Reply::Kept`]
    MakeSshKey {
        title: String,
    },
    /// They can come back for 30 days.
    Delete {
        ids: Vec<Id>,
    },
    BringBack {
        ids: Vec<Id>,
    },
    /// What is deleted goes for good. Git's history of the owner's repository still has it, sealed.
    Erase {
        ids: Vec<Id>,
    },
    ForgetEarlier {
        id: Id,
    },
    /// [`Reply::Hints`]
    ToLookAt,
    /// Doesn't show this hint again until something about the entry changes.
    Ignore {
        hint: Hint,
    },
    /// Everything that a window has read out of a file. All of it or nothing. [`Reply::Imported`]
    Import {
        entries: Vec<NewEntry>,
    },
    /// [`Reply::Exported`]
    Export {
        how: How,
    },
    /// Opens passwords of apps from before Doma Keys with the password that they had.
    OldPassword {
        password: Secret,
    },

    // ---- For the window about both computers ----
    /// [`Reply::Computers`]
    Computers,
    /// The 24 words, typed by the owner. Sets this up, or enters what another computer has set up.
    Words {
        words: Secret,
    },
    /// Without the words: asks the other computer. [`Reply::Text`] is the code for both screens.
    AskToEnter,
    LetIn {
        name: String,
        code: String,
    },
    SendAway {
        name: String,
        code: String,
    },
    /// It is lost or sold. There is another key from now on, and [`crate::About::KnownTo`] says what to change.
    RemoveComputer {
        name: String,
    },
    /// The line for the Git host, with which the 24 words alone can read the repository. [`Reply::Text`]
    GitKey,
    /// *Only I can read this repository*, for a server that can't be asked.
    OnlyIReadIt {
        yes: bool,
    },

    // ---- For whoever carries the entries to the repository ----
    /// The set as it is there. [`Reply::Exchange`] says what it should be instead.
    Exchange {
        there: Files,
    },
    /// It is there now.
    Sent {
        files: Files,
    },
    /// Nothing can be sent, and why.
    Stays {
        why: Why,
    },

    // ---- For the part that is on the desktop ----
    /// With the open connection to the session bus as the first file, and then the files of oo7. Afterwards come [`Event`]s.
    Desk,
    /// A click in a list. `None` if it was closed.
    Chosen {
        offer: u64,
        #[serde(default)]
        row: Option<usize>,
    },

    // ---- For the part that talks to GitHub ----
    /// With the process of `gh` as a file. [`Reply::Secret`]
    GitHubToken {
        /// `gh pr list`, for the owner.
        #[serde(default)]
        command: String,
        method: String,
        path: String,
        /// The change in GraphQL by its name there, such as `createPullRequest`.
        #[serde(default)]
        change: Option<String>,
        only_reads: bool,
    },
}

/// How a program names an entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Find {
    Id(Id),
    /// `shop`, as in `doma://shop/DATABASE_URL`
    Title(String),
    /// See [`field::FROM`](crate::field::FROM).
    From(String),
    /// The project in this folder or in one around it.
    Folder(String),
}

/// What a program does with it, for the question. It is only what the program says.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", rename_all_fields = "kebab-case")]
pub enum Wants {
    /// `doma keys run -- cargo run`
    Start { command: String },
    Publish {
        what: String,
        package: String,
        registry: String,
    },
    /// For Docker, AWS, or Git over https.
    Server { name: String },
    /// `doma keys get`
    Print,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Reason {
    Show,
    Copy,
    /// For the window that changes the entry.
    Edit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum How {
    /// Only the 24 words open it.
    Sealed,
    /// For other password managers. Everybody who gets the file can read it.
    Table,
}

/// The files of a set, by their paths, see `crates/vault`. All of them are sealed.
#[derive(Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Files(pub BTreeMap<String, Bytes>);

impl fmt::Debug for Files {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Files({})", self.0.len())
    }
}

/// Bytes that aren't secret. In a message they are Base64.
#[derive(Clone, PartialEq, Eq, Default)]
pub struct Bytes(pub Vec<u8>);

impl fmt::Debug for Bytes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Bytes({})", self.0.len())
    }
}

impl Serialize for Bytes {
    fn serialize<S: Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
        to.serialize_str(&BASE64_STANDARD.encode(&self.0))
    }
}

impl<'de> Deserialize<'de> for Bytes {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Bytes, D::Error> {
        let bytes = BASE64_STANDARD.decode(String::deserialize(from)?);
        bytes.map(Bytes).map_err(serde::de::Error::custom)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", rename_all_fields = "kebab-case")]
pub enum Reply {
    Done,
    Status(Status),
    Names(Vec<Name>),
    /// By the names that the program knows: `DATABASE_URL`, or a field such as `token`.
    Values(Vec<(String, Secret)>),
    Kept(Kept),
    Compared(Compared),
    Rows(Vec<Row>),
    Details(Box<Details>),
    Secret(Secret),
    Digits(Digits),
    Hints(Vec<Hint>),
    Imported {
        new: usize,
        changed: usize,
        same: usize,
    },
    Exported {
        /// Sealed, or a table that is secret itself.
        file: Exported,
        /// So many entries have no place in a table.
        left_out: usize,
    },
    Computers {
        list: Vec<Computer>,
        #[serde(default)]
        asking: Vec<Asking>,
    },
    Text(String),
    /// `None` if the set is right as it is.
    Exchange {
        files: Option<Files>,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Exported {
    Sealed(Bytes),
    Table(Secret),
}

/// What every program may know about an entry that is for programs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Name {
    pub kind: crate::Kind,
    pub title: String,
    /// Only the names of the values, for a project.
    #[serde(default)]
    pub values: Vec<String>,
    #[serde(default)]
    pub ends: Option<jiff::civil::Date>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Kept {
    pub id: Id,
    pub is_new: bool,
    /// The public half of an SSH key, for the file beside it and for the server.
    #[serde(default)]
    pub public: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Compared {
    /// The entry with the same origin.
    pub id: Option<Id>,
    /// It has every value, and each is the same.
    pub is_same: bool,
    /// Fields for which it has another value. One of the two would be lost.
    pub other: Vec<String>,
}

impl Compared {
    /// `own` has the values of the entry with the same origin.
    pub fn of<'a>(
        id: Option<Id>,
        entry: &NewEntry,
        own: impl Fn(&str) -> Option<&'a Secret>,
    ) -> Compared {
        let secret = |(name, _): &&(String, Secret)| crate::is_secret(&entry.kind, name);
        let mut compared = Compared {
            is_same: id.is_some(),
            id,
            other: Vec::new(),
        };
        for (name, value) in entry.fields.iter().filter(secret) {
            match own(name) {
                Some(own) if own == value => {}
                Some(_) => {
                    compared.is_same = false;
                    compared.other.push(name.clone());
                }
                None => compared.is_same = false,
            }
        }
        compared
    }
}

/// What comes without a question.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", rename_all_fields = "kebab-case")]
pub enum Event {
    Status(Status),
    /// Something about the entries is different: ask again for what shows. Also for the carrier, which sends 30 seconds after the last one.
    Changed,
    // For the part on the desktop.
    /// Shows this list, in place of one that is open.
    Offer(Offer),
    /// A key that Firefox has passed on, because the list never takes the keyboard.
    Key {
        offer: u64,
        key: Move,
    },
    Gone {
        offer: u64,
    },
    /// Opens the window, at this entry if there is one.
    Open {
        #[serde(default)]
        id: Option<Id>,
    },
}

/// Why something didn't happen. [`fmt::Display`] is the sentence for people.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Refusal {
    /// No service answers.
    NotThere,
    Locked,
    NoSuchEntry,
    /// Several entries fit, and nobody can say which one is meant.
    Several,
    /// The owner said no.
    No,
    /// Nobody answered the question.
    Nobody,
    /// This program may not ask for that at all.
    NotForYou,
    /// There is another value already in these fields.
    OtherValue(Vec<String>),
    WrongWords,
    /// A sentence of the service.
    Other(String),
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Refusal::NotThere => "Doma Keys isn't there.",
            Refusal::Locked => "Doma Keys is locked.",
            Refusal::NoSuchEntry => "Doma Keys has nothing by that name.",
            Refusal::Several => "Doma Keys has several entries by that name.",
            Refusal::No => "You didn't allow it.",
            Refusal::Nobody => "Nobody answered the question in Doma's window.",
            Refusal::NotForYou => "Only the window of Doma Keys may do this.",
            Refusal::OtherValue(_) => "Doma Keys has another value for this already.",
            Refusal::WrongWords => "These aren't the 24 words of your computers.",
            Refusal::Other(text) => text,
        })
    }
}

impl std::error::Error for Refusal {}
