//! What Doma Keys can be asked over its socket, and what it answers. [`crate::may`] says who may ask for what.
//!
//! A connection has one question after the other, each with one answer. After [`Request::Watch`] or [`Request::Desk`], only [`Event`]s
//! come. **Only add, never rename or remove,** because an older program may still run while a newer service arrives.
//!
//! The enums have the name of what they are around their content, and not beside it (`#[serde(tag)]`, `flatten`). That way, serde reads a
//! secret straight into its place, and keeps no copy of it.

use crate::entry::{Details, NewEntry, Row};
use crate::firefox::Offer;
use crate::newer::or_newer;
use crate::status::{Asking, Computer, Hint, Status, Why};
use crate::{Digits, Id, Secret};
use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use jiff::Timestamp;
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
    /// take longer and longer, for each [role](crate::Role) by itself, so nobody can hold up the owner.
    Unlock {
        password: Secret,
    },
    /// Anybody may, but a program only once in 10 minutes, and it is in the log.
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
    ///
    /// A program may only bring what [is for programs](crate::Kind::is_for_programs), and whatever touches an entry that is there already
    /// asks and names that one. It can't say where an entry belongs, whether it asks, or whether it signs, and it hears about another
    /// value only after a yes.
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
        /// The earlier value from this time, as [`crate::Earlier`] has it. Without it, the one that counts now. A place in a list could
        /// mean another value once the other computer has sent something.
        #[serde(default)]
        since: Option<Timestamp>,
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
    /// What this entry has isn't in this file of this computer any more, such as `~/.ssh/id_ed25519`. `doma hit` counts from here, so **say it after
    /// the file has changed,** and not before. A program can't, because a bad one would hide what it could read.
    ///
    /// Without an `id`, no entry is in there any more: somebody has taken the file away by hand.
    LeftFile {
        #[serde(default)]
        id: Option<Id>,
        file: String,
    },
    /// [`Reply::Hints`]
    ToLookAt,
    /// Doesn't show these again until something about their entry changes. Many at once, because a lost computer knew hundreds.
    Ignore {
        hints: Vec<Hint>,
    },
    /// Everything that a window has read out of a file. All of it or nothing. [`Reply::Imported`]
    Import {
        entries: Vec<NewEntry>,
    },
    /// [`Reply::Exported`]
    Export {
        how: How,
    },
    /// An encrypted copy comes back, and becomes one with what is here. An old one undoes nothing. [`Reply::Imported`]
    BringCopy {
        file: Bytes,
        words: Secret,
    },
    /// What to ask the list of leaked passwords about: five letters of a checksum for each, which fit hundreds of passwords.
    /// [`Reply::Leaks`]. Only after a click, because it is the one thing that asks somebody on the internet.
    LeakQuestions,
    /// The answer to one of them, as it came. The comparison happens in the service, so the window never knows which one was meant.
    Leaked {
        question: String,
        answer: String,
    },
    /// Every password that was in one of the lists when somebody has looked last, **also one whose line the owner has ignored:** whoever asks
    /// anew wants to know. [`Reply::Hints`]
    FoundLeaks,
    /// What somebody has half typed, when [`Event::Closing`] comes. It is sealed, and the window has it again after unlocking. `None` takes
    /// it away.
    KeepDraft {
        draft: Option<Secret>,
    },
    /// [`Reply::Secret`], empty if there is none.
    Draft,
    /// Opens passwords of apps from before Doma Keys with the password that they had. [`Refusal::Other`] if that one doesn't open them.
    OldPassword {
        password: Secret,
    },
    /// The files of oo7 as they were, by their names, such as `login.keyring`. For **Put everything back…**, which writes them into
    /// `~/.local/share/keyrings/v1` before the owner goes to an older Doma. The password that they had still opens them. [`Reply::Files`]
    OldFiles,
    /// Only while nobody can open what is there ([`Status::is_stuck`]). Puts it aside, deletes nothing, and makes a new one.
    StartAnew,

    // ---- For the window about both computers ----
    /// [`Reply::Computers`]
    Computers,
    /// The 24 words, typed by the owner. Sets this up, or enters what another computer has set up. They also open what
    /// [no password opens any more](Status::is_stuck).
    Words {
        words: Secret,
    },
    /// Without the words: asks the other computer. [`Reply::Text`] is the code for both screens.
    AskToEnter,
    /// The owner says on the computer that asks that the other screen shows this code, too. **Nothing comes in before that.** Whoever has the
    /// repository could answer the question as well, and would have another code.
    SameCode {
        code: String,
    },
    LetIn {
        name: String,
        code: String,
    },
    SendAway {
        name: String,
        code: String,
    },
    /// It is lost or sold. There is another key from now on, and [`crate::About::KnownTo`] says what to change.
    ///
    /// With the words, a computer that comes later believes the new key. Without them it goes on right away, and the hint
    /// [`crate::About::NoWords`] asks for them.
    RemoveComputer {
        name: String,
        #[serde(default)]
        words: Option<Secret>,
    },
    /// The line for the Git host, with which the 24 words alone can read the repository. [`Reply::Text`]
    GitKey,
    /// *Only I can read this repository*, for a server that can't be asked.
    OnlyIReadIt {
        yes: bool,
    },
    /// Looks into the set in the repository with the words, and takes nothing of it. The owner sees whose it is before [`Request::Words`].
    /// [`Reply::Inside`]
    LookInside {
        words: Secret,
    },
    /// Another paper takes the place of the old one, which was lost or seen by somebody.
    NewWords {
        words: Secret,
    },
    /// This computer has taken the place of one with the same name, and that one was lost or stolen. [`crate::About::KnownTo`] then says
    /// what to change.
    WasLost {
        name: String,
    },
    /// What the Git host has to know, and what it should forget. [`Reply::AtHost`]
    AtHost,
    /// The owner, or the window after it has asked the host, says whether that knows a key.
    IsAtHost {
        key: HostKey,
        yes: bool,
    },
    /// The window has opened: go and see what the other computers have done.
    Look,

    // ---- For the window about 1Password ----
    /// Everything about 1Password. [`Reply::OnePassword`] says how things are afterwards.
    OnePassword(crate::one_password::Wish),

    // ---- For whoever carries the entries to the repository ----
    /// The set as it is there. [`Reply::Exchange`] says what it should be instead.
    Exchange {
        there: Files,
    },
    /// The server has taken it. It counts as arrived once a later [`Request::Exchange`] brings it back.
    Sent {
        files: Files,
    },
    /// Nothing can be sent, and why.
    Stays {
        why: Why,
    },
    /// The public half of the key with which this computer reads and writes the repository. So another one can take it away at the Git host
    /// when this one is lost.
    OwnKey {
        line: String,
    },

    // ---- For the portal ----
    /// The key of an app in a room, which has no way to the Secret Service. It seals its own passwords with that (libsecret and Chromium do),
    /// and they stay in its room. The first time, a new one is made. [`Reply::Secret`]
    RoomKey {
        /// The ID that the session manager has given the room.
        app: String,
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

    // ---- For the part that reaches the app of 1Password ----
    /// From now on, the service asks and this program answers, see [`crate::link`].
    Link,

    // ---- For the part that talks to GitHub ----
    /// With the process of `gh` as the first file. That one is asked about. **Once** counts until it ends. [`Reply::Secret`]
    GitHubToken {
        /// `gh pr list`, for the owner.
        #[serde(default)]
        command: String,
        method: String,
        path: String,
        /// The text of a request to `/graphql`, without its variables. [`crate::github::does`] reads it.
        #[serde(default)]
        query: Option<String>,
    },
}

/// A key at the Git host.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum HostKey {
    /// The one that follows from the 24 words, see [`Request::GitKey`].
    Paper,
    /// That of a computer that was removed.
    Computer(String),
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
    /// Only for a token of a registry. The registry comes from the entry.
    Publish {
        what: String,
        package: String,
        /// Where the token goes. If the entry belongs somewhere else, the answer is [`Refusal::OtherServer`]. A project can bring a registry
        /// of its own under a name that the owner uses.
        #[serde(default)]
        server: Option<String>,
    },
    /// For Docker, AWS, Git over https, or to read from a registry that isn't public. If the entry belongs somewhere else, the answer is
    /// [`Refusal::OtherServer`].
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
    /// The window writes it into a file of the owner: an SSH key, or everything that goes back to where it was.
    File,
    /// From a newer window.
    #[serde(other)]
    Other,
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

/// How an encrypted copy begins, see [`How::Sealed`]. After that comes [`Files`] as JSON.
pub const COPY_START: &[u8] = b"DOMA KEYS COPY 1\n";

/// Whether a file with this beginning is an encrypted copy, also one of a newer Doma. The 24 words open it.
pub fn is_a_copy(first: &[u8]) -> bool {
    first.starts_with(b"DOMA KEYS COPY ")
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
    /// It is on the disk, like everything that [`Reply::Kept`] and [`Reply::Done`] say.
    Imported {
        new: usize,
        changed: usize,
        same: usize,
        /// The owner has deleted them here, so they stay deleted.
        #[serde(default)]
        deleted: usize,
        /// So many entries of an encrypted copy don't open. They are damaged, or from a newer Doma.
        #[serde(default)]
        unread: usize,
    },
    Leaks(Vec<String>),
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
    OnePassword(Box<crate::one_password::OnePassword>),
    /// `None` if there is no set of another computer.
    Inside(Option<Inside>),
    AtHost(AtHost),
    Files(Files),
    /// `None` if the set is right as it is.
    Exchange {
        files: Option<Files>,
        /// See [`Request::OnlyIReadIt`].
        #[serde(default)]
        only_i_read_it: bool,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Exported {
    Sealed(Bytes),
    Table(Secret),
}

/// What the 24 words show of a set before anything of it is taken.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Inside {
    /// Who has written it last, and when. Empty if nobody knows.
    pub by: String,
    pub at: Option<Timestamp>,
    pub computers: Vec<String>,
    pub entries: usize,
    /// One of these computers or the words themselves have made its key. **Otherwise it can be from a stranger.**
    pub is_vouched: bool,
    /// One of the computers has the name of this one, which takes its place.
    pub takes_a_place: bool,
}

/// What the Git host has to know, and what it should forget.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct AtHost {
    /// `None` before the words are typed.
    pub paper: Option<Paper>,
    /// Computers that were removed, and that the host may still let in.
    pub removed: Vec<GoneComputer>,
}

/// The paper with the 24 words.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Paper {
    /// The computer on which the words were typed the first time.
    pub by: String,
    /// The mark on the paper, `7C429B16D830`.
    pub mark: String,
    /// See [`Request::GitKey`].
    pub line: String,
    /// `None` if the owner hasn't said anything yet.
    pub is_at_host: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct GoneComputer {
    pub name: String,
    pub at: Option<Timestamp>,
    /// Its key, if it has said so.
    pub line: Option<String>,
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
    /// See [`field::FROM`](crate::field::FROM). A helper looks here whether there is anything for it, before it asks for a value.
    #[serde(default)]
    pub from: String,
    /// The files on this computer that it was in before. `doma hit` has to know what lay around until when.
    #[serde(default)]
    pub was_in: Vec<WasIn>,
}

/// See [`field::WAS_IN`](crate::field::WAS_IN).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct WasIn {
    /// `~/.cargo/credentials.toml`
    pub file: String,
    /// When it has left that file. That can be long after Doma Keys had it, because the file stays until the 24 words are typed.
    pub until: Timestamp,
    /// Nobody has said yet that it has left the file, see [`Request::LeftFile`]. `until` is now then.
    #[serde(default)]
    pub still: bool,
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
    /// **Only now may the file go that it was in:** the entry is the same, it is on the disk, and the 24 words are typed. See
    /// [`Status::files_may_go`].
    pub file_may_go: bool,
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
            file_may_go: false,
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
    /// Something about the entries is different, or one was used: ask again for what shows.
    Changed,
    /// In a second it is locked. Whoever has something half typed hands it over now, with [`Request::KeepDraft`].
    Closing,
    // For the carrier. Only these two make it do something.
    /// This computer has something that the repository doesn't have. It goes 30 seconds after the last one of these.
    Send,
    /// Go and see what is there: the window has opened, the words are typed, or this computer has asked to be let in.
    Look,
    // For the part on the desktop.
    /// Shows this list, in place of another one of the [same sort](crate::firefox::Place::is_balloon). A list never closes a balloon.
    Offer(Offer),
    /// More rows for the list that is open, at its end.
    Rows {
        offer: u64,
        more: Vec<crate::firefox::Choice>,
    },
    Gone {
        offer: u64,
    },
    /// Opens the window, at this entry if there is one.
    Open {
        #[serde(default)]
        id: Option<Id>,
        /// At the field for the password, because somebody wants to go on where they are.
        #[serde(default)]
        unlocks: bool,
    },
    /// Somebody wanted to use something while nobody was there: the question closed without an answer, or the screen is locked. A balloon says
    /// it, in place of the one before. **It offers nothing,** because every program can fake a click there.
    Unanswered {
        /// See [`crate::unanswered`].
        said: String,
    },
    /// Somebody has clicked **Save** or **New password...**, and it isn't on the disk. Otherwise they would rely on it.
    NotSaved {
        /// *sam at shop.example isn't in Doma Keys. The disk is full.*
        said: String,
    },
    /// The files of oo7 can leave the home folder: they have been here for 30 days, and the 24 words are typed. These are the checksums of
    /// what may go ([`crate::apps::checksum`]). A file that is another one by now stays, because an older Doma has written it.
    OldMayGo {
        files: Vec<String>,
    },
}

/// Why something didn't happen. [`fmt::Display`] is the sentence for people.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", remote = "Self")]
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
    /// The entry belongs to another server than the program says, or is for something else.
    OtherServer,
    /// Too many in a short time.
    TooOften,
    /// The program is newer than the service, which doesn't know this request.
    NotKnown,
    /// A sentence of the service.
    Other(String),
}
or_newer!(
    Refusal,
    Refusal::Other("Doma Keys said no, for a reason that this program doesn't know.".into())
);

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
            Refusal::OtherServer => "This entry of Doma Keys is for something else.",
            Refusal::TooOften => "That was too often. Try again in a while.",
            Refusal::NotKnown => "Doma Keys is older than this program and doesn't know that yet.",
            Refusal::Other(text) => text,
        })
    }
}

impl std::error::Error for Refusal {}
