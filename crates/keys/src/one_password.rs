//! Doma Keys and 1Password, always the same. What the owner gets from it and why it is built like this is in `docs/DOMA_KEYS.md`.
//!
//! ```text
//! phone ─ 1Password ─ op ─ doma-keys-1password ─ /run/doma-keys/1password ─ service ─ the window
//!                          (a user of its own,     (Job and Said)           (Request::OnePassword)
//!                           the only network)
//! ```
//!
//! **The service asks and decides, and the program with the network only does what it is told.** It never hears of an entry that isn't at
//! 1Password or on its way there. `crates/one-password` has how two sides become one.
//!
//! The service connects when Doma Keys opens and hangs up when it closes. systemd starts the program for that, and when the connection
//! ends, everything of it ends: `op`, what `op` has started, and the folder with the sign-in.

use crate::newer::or_newer;
use crate::{About, Hint, Id, Secret};
use jiff::{SignedDuration, Timestamp};
use serde::{Deserialize, Deserializer, Serialize};
use std::fmt;

/// In [`crate::door::folder`]. Only the service may connect. systemd makes it, so nobody can take its place.
pub const SOCKET: &str = "1password";
/// So many items in one [`Job::Get`], so that a stop in the middle loses little.
pub const AT_ONCE: usize = 50;
/// The tag that an import gives to an item from the archive of 1Password. See [`crate::Row::is_put_away`].
pub const ARCHIVED: &str = "Archived";
/// The tag of a favorite.
pub const FAVORITE: &str = "Favorite";
/// The computer that a value from there has in **Earlier values**, and in [`crate::Field::on`].
pub const BY: &str = "1password";
/// The field of an item that Doma has made, with the number of the entry. So it is found again if nobody has heard that it arrived.
pub const MARK: &str = "doma";

// ---- What is there ----

/// Which item it is. A number counts only in its vault, and **an item that moves to another vault gets a new one.**
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Key {
    vault: String,
    item: String,
}

impl Key {
    /// Letters and digits, and nothing else: they become arguments of a command.
    pub fn new(vault: &str, item: &str) -> Option<Key> {
        let fits = |text: &str| {
            (1..=64).contains(&text.len()) && text.bytes().all(|b| b.is_ascii_alphanumeric())
        };
        (fits(vault) && fits(item)).then(|| Key {
            vault: vault.into(),
            item: item.into(),
        })
    }

    /// Reads `<vault>/<item>`.
    pub fn parse(text: &str) -> Option<Key> {
        let (vault, item) = text.split_once('/')?;
        Key::new(vault, item)
    }

    /// From [`crate::field::FROM`], as an import and the sync write it.
    pub fn of_origin(from: &str) -> Option<Key> {
        Key::parse(from.strip_prefix("1password:")?)
    }

    pub fn origin(&self) -> String {
        format!("1password:{self}")
    }

    pub fn vault(&self) -> &str {
        &self.vault
    }

    pub fn item(&self) -> &str {
        &self.item
    }
}

impl fmt::Display for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", self.vault, self.item)
    }
}

impl Serialize for Key {
    fn serialize<S: serde::Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
        to.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Key {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Key, D::Error> {
        let text = String::deserialize(from)?;
        Key::parse(&text)
            .ok_or_else(|| serde::de::Error::custom("that is no number of an item of 1Password"))
    }
}

/// Everything that is there, without a secret. **Nobody is told what is new:** another [`Line::version`] is.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct List {
    /// The number of the account. In another one, the same item has another number.
    pub account: String,
    /// The numbers of the vaults that nobody else can write to, such as the built-in one. **What nobody can say isn't in here,** and counts as
    /// shared: an item from somebody else never gets the entry of the owner that looks like it. Every way to 1Password has to give the same
    /// ones, and none at all only if it knows nothing about any vault.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub own: Vec<String>,
    pub lines: Vec<Line>,
    /// The numbers of vaults that nobody could list right now. What was in there is neither gone nor here.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unread: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Line {
    pub key: Key,
    /// Goes up with every change. 0: the app of 1Password doesn't say it, and [`Line::changed`] counts.
    pub version: u64,
    /// The name of the vault.
    pub vault: String,
    pub title: String,
    #[serde(default)]
    pub is_archived: bool,
    /// Only from the app of 1Password, in whole seconds. **Another one is a change, also an earlier one:** nobody knows whose clock it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changed: Option<Timestamp>,
    /// It could have changed once more in the same second. So it has to be read, whatever [`Line::changed`] says.
    #[serde(default, skip_serializing_if = "is_false")]
    pub is_unsure: bool,
}

fn is_false(yes: &bool) -> bool {
    !yes
}

/// An item with its values, as `op item get` shows it. **It never says that there is a passkey.**
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Item {
    pub key: Key,
    pub version: u64,
    pub made: Timestamp,
    /// Of the whole item. Nobody says when a single field has changed.
    pub changed: Timestamp,
    #[serde(default)]
    pub is_archived: bool,
    #[serde(default)]
    pub is_favorite: bool,
    /// It comes from the app of 1Password, which says nothing about favorites.
    #[serde(default, skip_serializing_if = "is_false")]
    pub is_from_app: bool,
    /// The name of the vault.
    pub vault: String,
    /// `LOGIN`, `API_CREDENTIAL`, as `op` writes it.
    pub category: String,
    #[serde(default)]
    pub title: String,
    /// The main one first.
    #[serde(default)]
    pub websites: Vec<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub pieces: Vec<Piece>,
    /// Earlier passwords, the newest first. Nobody says when they counted.
    #[serde(default)]
    pub earlier: Vec<Secret>,
    /// The names of attached files, which stay there.
    #[serde(default)]
    pub files: Vec<String>,
}

/// A field of an item.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Piece {
    /// `password`, `TOTP_…`. Empty for what stood in an old form, and such a one can't be changed.
    #[serde(default)]
    pub id: String,
    /// The name of its section, if it has one.
    #[serde(default)]
    pub section: String,
    #[serde(default)]
    pub label: String,
    pub sort: Sort,
    /// In the form of Doma Keys: a day as `2027-01-11`, a month as `12/2029`, a private key as a file of OpenSSH. **`None`: `op` says that
    /// something is there and not what.** That is no empty field.
    #[serde(default)]
    pub value: Option<Secret>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Sort {
    /// The one that 1Password fills in as the user name.
    User,
    /// The one that it fills in as the password.
    Password,
    /// The note of the item.
    Note,
    Code,
    /// A text that everybody may see.
    Text,
    Hidden,
    Day,
    Month,
    /// One line for people, which nobody can turn back.
    Address,
    /// An SSH key. Nothing of it can be changed from here.
    PrivateKey,
    PublicKey,
    /// `op` doesn't know it, or Doma doesn't. It refuses to change such an item.
    #[serde(other)]
    Other,
}

// ---- Between the service and the program with the network ----

/// What the service wants. **One after the other,** and each has one answer. A connection that ends means: stop, whatever it is.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", rename_all_fields = "kebab-case")]
pub enum Job {
    /// Comes after [`Said::WantsSignIn`], or first when somebody has typed it. [`Said::SignedIn`], [`Said::WantsCode`]
    SignIn(SignIn),
    /// The second factor, within a minute. [`Said::SignedIn`]
    Code { code: Secret },
    /// [`Said::List`], with what is archived.
    List,
    /// At most [`AT_ONCE`]. [`Said::Items`] in the same order.
    Get { keys: Vec<Key> },
    /// These aren't in the list any more. What has become of each? [`Said::Fates`] in the same order.
    Check { keys: Vec<Key> },
    /// [`Said::Items`] with the item as it is afterwards.
    Write(Write),
    /// The answer to [`Said::WantsApp`]: a connection to the app of 1Password comes along as a file, or there is none, and why.
    App { why_not: Option<Trouble> },
    /// There was no network. [`Said::Network`] once there is another one. The next job ends the waiting, and then it comes in front of the
    /// answer to that one and says nothing.
    WaitForNetwork,
}

/// The answers.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", rename_all_fields = "kebab-case")]
pub enum Said {
    /// The answer to any job: the session is over, or there was none. The service sends [`Job::SignIn`] and then the same job again.
    WantsSignIn,
    /// This computer is new for the account, which has a second factor.
    WantsCode,
    SignedIn {
        /// The number of the account.
        account: String,
        /// What 1Password knows this computer by: the settings of `op`, with the Secret Key in them. The service seals it and brings it next
        /// time, or each sign-in would look like a new computer and ask for the second factor.
        device: Secret,
    },
    /// The program of 1Password comes from their server: so many of so many bytes. The answer itself follows.
    Fetches {
        done: u64,
        all: u64,
    },
    /// In the middle of a job: it needs a new connection to the app of 1Password, which only a program of the owner can make. [`Job::App`]
    WantsApp,
    /// In the middle of a sign-in: 1Password asks the owner, and nobody has clicked yet. The answer itself follows.
    WaitsForClick,
    List(List),
    Items(Vec<Got>),
    Fates(Vec<Fate>),
    Network,
    Trouble(Trouble),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Got {
    Item(Box<Item>),
    /// This one can't be read, and the others can. **That isn't gone.**
    Not(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Fate {
    /// 1Password has said that there is no such item, and its vault is still there.
    Gone,
    /// It is there after all.
    There,
    /// Its vault isn't there any more, or isn't shared with this account any more. Then nothing here is deleted.
    NoVault,
    /// Nobody can say.
    #[serde(other)]
    Unknown,
}

/// What opens the account. **Only the service keeps it,** sealed for this computer. It is never in an argument, a log or the repository, and
/// the program forgets it once it is used.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct SignIn {
    /// `my.1password.com`
    pub address: String,
    pub email: String,
    /// `A3-…`
    pub secret_key: Secret,
    pub password: Secret,
    /// See [`Said::SignedIn`]. `None` the first time.
    pub device: Option<Secret>,
    /// A service account, in place of all of the above.
    pub token: Option<Secret>,
    /// The app of 1Password on this computer, in place of all of the above. **Then nothing secret is kept.**
    pub app: Option<ByApp>,
}

/// A change at 1Password. **Nothing is ever deleted for good.**
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", rename_all_fields = "kebab-case")]
pub enum Write {
    /// These fields and nothing else. **Never with JSON:** that would take away a passkey that nobody here can see.
    Change {
        key: Key,
        fields: Vec<Put>,
    },
    /// `mark` goes along as [`MARK`]. The vault is the one that 1Password takes by itself, which is nobody else's.
    New {
        mark: Id,
        item: Draft,
    },
    Archive {
        key: Key,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Put {
    pub at: At,
    pub sort: Sort,
    /// `None` takes it away. In the form of [`Piece::value`].
    pub value: Option<Secret>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum At {
    Title,
    /// The main one. The others stay.
    Website,
    /// All of them, one in each line.
    Tags,
    /// The one with this [`Piece::id`].
    Piece(String),
    /// A new field with this name.
    New(String),
}

/// A login that goes there for the first time.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Draft {
    pub title: String,
    pub websites: Vec<String>,
    pub tags: Vec<String>,
    /// [`Piece::id`] is empty.
    pub pieces: Vec<Piece>,
}

/// Why nothing came of it. [`fmt::Display`] is the sentence for people.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", remote = "Self")]
pub enum Trouble {
    /// No network, or the server doesn't answer.
    NoNetwork,
    /// Address, email, Secret Key or password. 1Password doesn't say which.
    WrongSignIn,
    WrongCode,
    /// The account belongs to a company that signs in in another way.
    OtherSignIn,
    /// Too many requests. Asking again makes it worse.
    TooMany,
    /// The program of 1Password couldn't be fetched, or isn't the one that was meant.
    NoProgram,
    /// It is another account than before. Everything has other numbers there.
    AnotherAccount,
    /// Nothing at all is there, though there was something before.
    Empty,
    /// This one can't be changed: it is only shared for reading, or has something that `op` can't write.
    NotAllowed,
    /// It has to be changed in 1Password itself, because nobody knows whether something would get lost. See [`Changes`].
    ChangeThere,
    /// Somebody has changed it at the same moment. Nothing was written, and whoever asked looks at it again.
    Faster,
    /// Something about the app of 1Password on this computer.
    App(AtApp),
    /// After a change, something else was different, too. **Nothing is written any more** until the owner says so.
    ChangedMore,
    /// Doma Keys was locked, or somebody has turned it off.
    Stopped,
    /// A sentence of `op`, without a secret in it.
    Other(String),
}
or_newer!(
    Trouble,
    Trouble::Other("1Password can’t be reached for a reason that this Doma doesn’t know.".into())
);

impl fmt::Display for Trouble {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Trouble::NoNetwork => "1Password can’t be reached.",
            Trouble::WrongSignIn => {
                "1Password doesn’t know this email address, Secret Key and password."
            }
            Trouble::WrongCode => "This isn’t the code of this moment.",
            Trouble::OtherSignIn => "This account signs in over a company, and Doma can’t do that.",
            Trouble::TooMany => "1Password was asked too often and wants a break.",
            Trouble::NoProgram => "The program of 1Password can’t be downloaded.",
            Trouble::AnotherAccount => "This is another account of 1Password than before.",
            Trouble::Empty => "1Password says that it is empty. Doma has changed nothing here.",
            Trouble::NotAllowed => "1Password doesn’t let Doma change this one.",
            Trouble::ChangeThere => "This one has to be changed in 1Password.",
            Trouble::Faster => "It was changed in 1Password at the same moment.",
            Trouble::App(at) => return at.fmt(f),
            Trouble::ChangedMore => {
                "1Password has changed more than Doma wanted. So Doma sends nothing there for now."
            }
            Trouble::Stopped => "Doma Keys was locked.",
            Trouble::Other(why) => why,
        })
    }
}

impl std::error::Error for Trouble {}

// ---- The app of 1Password ----

/// The app of 1Password on this computer has the account open, and asks the owner whether Doma may look. `crates/one-password/src/app` talks to it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct ByApp {
    /// The name of the account as it stands in 1Password, at the top left. Its address is none.
    pub account: String,
    pub changes: Changes,
}

/// Which changes of logins that are there already go to the app of 1Password. New logins always do, and so does the archive.
///
/// The app takes a whole item, and doesn't say what it couldn't show in there, such as a passkey. **1Password promises that such items can be
/// changed, and not that nothing gets lost.** So the owner tries it with one that nobody needs.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Changes {
    All,
    /// Only those of logins whose name begins with [`TRIAL`]. Also what a newer Doma says here.
    #[default]
    #[serde(other)]
    Trial,
}

/// The name of a login that nobody needs.
pub const TRIAL: &str = "Doma test";

/// What is between Doma and the app of 1Password. [`fmt::Display`] is the sentence for people, and [`AtApp::button`] what helps.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AtApp {
    /// The session has only just begun, and the part of Doma that reaches the app isn't there yet. It goes on when that comes.
    NotYet,
    NotInstalled,
    /// It is installed and not open.
    NotOpen,
    /// It is open and lets no program in. Its switch is off, or it is too old to have one.
    SwitchedOff,
    /// It asks the owner right now.
    WaitsForClick,
    SaidNo,
    /// 1Password was locked, or nobody has looked for ten minutes. **Nothing asks again by itself.**
    RanOut,
    /// It has taken the question, and nothing came for a long time.
    Silent,
    /// It has hung up in the middle.
    HungUp,
    NoSuchAccount,
    /// It runs in a room or comes from Flathub, where no other program can reach it.
    InARoom,
    /// Somebody else listens in its place. The name of that program, cleaned.
    Stranger(String),
    /// It says something that this Doma doesn't understand, such as after an update.
    NotUnderstood,
}

/// The one button beside the sentence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Button {
    /// **Open 1Password**
    Open,
    /// **Ask again**, which is [`Wish::Look`].
    AskAgain,
    /// **Get 1Password…**, in Software.
    Get,
    /// **Another name…**
    Name,
}

impl AtApp {
    pub fn button(&self) -> Option<Button> {
        match self {
            AtApp::NotInstalled | AtApp::InARoom => Some(Button::Get),
            AtApp::NotOpen | AtApp::SwitchedOff | AtApp::WaitsForClick => Some(Button::Open),
            AtApp::Silent | AtApp::HungUp | AtApp::NotUnderstood => Some(Button::Open),
            AtApp::SaidNo | AtApp::RanOut => Some(Button::AskAgain),
            AtApp::NoSuchAccount => Some(Button::Name),
            AtApp::NotYet | AtApp::Stranger(_) => None,
        }
    }

    /// A quiet line, and no balloon. Only what nobody would guess is worth one.
    pub fn standing(&self) -> Standing {
        match self {
            AtApp::NoSuchAccount | AtApp::InARoom | AtApp::Stranger(_) => Standing::WantsYou,
            _ => Standing::Waits,
        }
    }
}

impl fmt::Display for AtApp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            AtApp::NotYet => "The desktop is still starting.",
            AtApp::NotInstalled => "1Password isn’t installed on this computer.",
            AtApp::NotOpen => "1Password isn’t open.",
            AtApp::SwitchedOff => {
                "1Password lets no other program in. In its settings, under Developer, turn on Integrate with 1Password SDKs."
            }
            AtApp::WaitsForClick => "1Password asks whether Doma Keys may look. Say yes there.",
            AtApp::SaidNo => "You said no in 1Password. Doma asks again when you want it to.",
            AtApp::RanOut => "1Password was locked, or nobody was here for ten minutes.",
            AtApp::Silent => "1Password doesn’t answer. Close it and open it again.",
            AtApp::HungUp => "1Password has hung up. If it is open, Doma goes on by itself.",
            AtApp::NoSuchAccount => "1Password has no account with this name.",
            AtApp::InARoom => {
                "No other program can reach a 1Password from Flathub. The one in Software works."
            }
            AtApp::Stranger(name) => {
                return write!(
                    f,
                    "{} answers in place of 1Password. Doma has told it nothing.",
                    doma_guard::clean(name, 60)
                );
            }
            AtApp::NotUnderstood => {
                "1Password says something that Doma doesn’t understand. One of the two needs an update."
            }
        })
    }
}

// ---- Between the window and the service ----

/// What the window asks for. All of it is [`crate::Request::OnePassword`], and only for the window.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", rename_all_fields = "kebab-case")]
pub enum Wish {
    /// How things are. Every wish has the same answer, [`crate::Reply::OnePassword`].
    State,
    /// Once. Fetches the program of 1Password, signs in, and looks what there is. **Nothing is changed on either side** before
    /// [`Wish::Begin`].
    SignIn {
        sign_in: SignIn,
        /// Doma Keys keeps the password, so nobody has to type it again. Without it, Doma asks after half an hour without a look.
        keeps: bool,
    },
    /// The second factor.
    Code { code: Secret },
    /// The password again: it was changed, or isn't kept.
    Password { password: Secret },
    /// The owner has seen [`Preview`]. **The guard asks for this one,** because from now on every login leaves this computer.
    Begin,
    /// These vaults stay away. What has come from them stays here and isn't touched any more.
    LeaveOut { vaults: Vec<String> },
    /// The owner has seen [`Many`], and it is right. That counts for these only.
    GoOn,
    /// The button **Look now**.
    Look,
    /// Forgets the sign-in. All entries stay here, and nothing changes at 1Password.
    SignOut,
    /// The box **Change passwords in 1Password, too**. Only for the way through the app, and [`OnePassword::app`] says how it is.
    Changes { changes: Changes },
}

/// How things are with 1Password.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct OnePassword {
    pub now: Now,
    /// The owner has said **Start** once, so logins come and go. Before that, a window says that nothing has changed yet, and **Cancel** forgets
    /// the sign-in.
    pub has_begun: bool,
    /// It goes through the app of 1Password. `None` for the other two ways, and then a service account has no email address either.
    pub app: Option<ByApp>,
    pub address: String,
    pub email: String,
    pub keeps_password: bool,
    pub vaults: Vec<Vault>,
    /// The last look that found out everything. `None` also after a restart, until the first one is over.
    pub last: Option<Timestamp>,
    /// So many changes here aren't there yet.
    pub waits: usize,
    /// So many items don't come before this computer has heard from the owner's other ones, which may have the same with something newer.
    pub holds: usize,
    /// So many entries are the same on both sides.
    pub same: usize,
    pub stays: Vec<Stay>,
}

impl OnePassword {
    /// Whose it is, for people: the name in the app, or an email address.
    pub fn account(&self) -> &str {
        match (&self.app, self.email.as_str()) {
            (Some(app), _) => &app.account,
            (None, "") => "A service account",
            (None, email) => email,
        }
    }

    /// A password from here may take the place of the one at 1Password.
    pub fn may_change(&self) -> bool {
        let app = self.app.as_ref();
        app.is_none_or(|app| app.changes == Changes::All)
    }

    /// So many entries were changed here, and the phone has what was there before. Nobody signs in with an SSH key there, so those don't count.
    pub fn differ(&self) -> usize {
        let there = self.stays.iter();
        let other = there.filter(|stay| stay.why.is_by_hand() && stay.why != Why::SshKey);
        let ids: std::collections::BTreeSet<_> = other.map(|stay| &stay.id).collect();
        ids.len()
    }

    /// The vault that gets a login that is new here.
    pub fn vault_for_new(&self) -> Option<&Vault> {
        self.vaults.iter().find(|vault| vault.takes_new)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(
    rename_all = "kebab-case",
    rename_all_fields = "kebab-case",
    remote = "Self"
)]
pub enum Now {
    /// Nobody has signed in.
    #[default]
    Off,
    /// The program of 1Password is on its way.
    Fetches {
        done: u64,
        all: u64,
    },
    /// It is signing in, or reading everything for the first time.
    Begins {
        done: usize,
        all: usize,
    },
    WantsCode,
    /// It isn't kept, or 1Password doesn't take it any more.
    WantsPassword,
    /// Waits for [`Wish::Begin`].
    First(Preview),
    Same,
    Looks,
    /// Too much at once. Waits for [`Wish::GoOn`], and everything else goes on.
    Asks(Many),
    /// The next look comes by itself, except for [`Trouble::ChangedMore`] and [`Trouble::AnotherAccount`].
    Trouble(Trouble),
    /// From a newer Doma.
    Other,
}
or_newer!(Now, Now::Other);

impl Now {
    /// One word for everybody, see [`crate::Status::one_password`].
    pub fn standing(&self) -> Standing {
        match self {
            Now::Off | Now::Other => Standing::Off,
            Now::Same => Standing::Same,
            Now::Looks | Now::Fetches { .. } | Now::Begins { .. } => Standing::Looks,
            Now::Trouble(Trouble::App(at)) => at.standing(),
            Now::Trouble(Trouble::NoNetwork | Trouble::TooMany | Trouble::Stopped) => {
                Standing::Waits
            }
            _ => Standing::WantsYou,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Standing {
    #[default]
    Off,
    Same,
    Looks,
    /// It goes on by itself, such as with a network.
    Waits,
    /// Only the owner can say how it goes on.
    WantsYou,
    /// From a newer Doma.
    #[serde(other)]
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Vault {
    pub id: String,
    pub name: String,
    pub items: usize,
    /// Nobody else can write to it, see [`List::own`].
    #[serde(default)]
    pub is_own: bool,
    /// See [`Wish::LeaveOut`].
    #[serde(default)]
    pub is_left_out: bool,
    /// 1Password puts a new item into this one if nobody says where, and so does Doma. It is one at most, see [`Write::New`].
    #[serde(default)]
    pub takes_new: bool,
}

/// What the first time will do. Nothing of it has happened yet.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Preview {
    /// Only at 1Password.
    pub come: usize,
    /// Only here, and they are logins.
    pub go: usize,
    /// On both sides with the same values.
    pub same: usize,
    /// On both sides, and something comes from 1Password. What was here goes into **Earlier values**.
    pub different: usize,
    /// On both sides, and what is here is newer or missing there. 1Password gets it once Doma may change logins there ([`Changes`]).
    pub newer: usize,
    /// Deleted here some time ago, and still at 1Password. They go into its archive.
    pub put_away: usize,
    /// From a file of 1Password, and deleted there since. They stay here and don't go there again.
    pub only_here: usize,
}

/// More than anybody does by hand in a day. **A slow one counts, too:** 1Password can work through a long list for an hour, and Doma looks
/// every two minutes.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Many {
    /// Deleted at 1Password, still here.
    pub deleted_there: Vec<Id>,
    /// Another password at 1Password.
    pub passwords_there: Vec<Id>,
    /// Deleted here, still at 1Password.
    pub deleted_here: Vec<Id>,
    /// Another password here.
    pub passwords_here: Vec<Id>,
    /// Only here, such as after an import. They would be new at 1Password.
    pub new_here: Vec<Id>,
}

impl Many {
    pub fn is_empty(&self) -> bool {
        self.all().next().is_none()
    }

    pub fn all(&self) -> impl Iterator<Item = &Id> {
        let there = self.deleted_there.iter().chain(&self.passwords_there);
        let here = self.deleted_here.iter().chain(&self.passwords_here);
        there.chain(here).chain(&self.new_here)
    }
}

/// Something isn't the same on both sides, and Doma can't make it so.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Stay {
    /// `None` for an item that hasn't got here.
    #[serde(default)]
    pub id: Option<Id>,
    pub title: String,
    pub why: Why,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", remote = "Self")]
pub enum Why {
    /// A login without a password. **There may be a passkey, and nobody says so.** Then it works on the phone.
    NoPassword,
    /// The other way round: Doma has a passkey for it and no password, so there is nothing that a phone could use.
    OnlyPasskey,
    /// An attached file, by its name.
    File(String),
    /// It was changed here, and 1Password doesn't take changes of such a field, by its name.
    Field(String),
    /// Changed here, and SSH keys can only be changed in 1Password.
    SshKey,
    /// Changed here, and the vault is only for reading, or it has something that nobody but 1Password can write.
    NotAllowed,
    /// Changed here, and it has to be changed there by hand, too. See [`Changes`].
    ChangeThere,
    /// Brought back here, and 1Password lets nobody take it out of its archive but its own apps.
    Archived,
    /// The item can't be read.
    Unreadable,
    /// It was in the archive before it ever got here. The app of 1Password lets nobody read what is in there.
    OnlyInArchive,
    /// Its item was deleted, and **something in it was never at 1Password,** such as a passkey. So it isn't deleted here.
    OnlyHere,
    /// 1Password doesn't have it any more, and it doesn't go there again by itself.
    NotThere,
    /// Its vault isn't shared any more, or it was moved into one that the owner has left out.
    NoVault,
    /// It was put in here, by its name, and others can read the vault. Only the owner can want that.
    Shared(String),
    /// Somebody has changed the item in the same second as Doma, and `op` can't say what was there in between.
    SameMoment,
    /// The vault of Doma Keys doesn't take it, and why.
    Refused(String),
    /// This Doma can't read the entry: a newer one has written it, or its file is damaged. So its item is left alone.
    Locked,
    /// From a newer Doma.
    Other,
}
or_newer!(Why, Why::Other);

impl Why {
    /// The owner has changed it here, and it has to be changed in 1Password, too. Until then, the phone has another one.
    pub fn is_by_hand(&self) -> bool {
        matches!(
            self,
            Why::Field(_) | Why::SshKey | Why::NotAllowed | Why::ChangeThere
        )
    }

    /// A sentence for the window.
    pub fn words(&self) -> String {
        match self {
            Why::NoPassword => {
                "It has no password at 1Password. If it has a passkey there, sign in with your phone.".into()
            }
            Why::OnlyPasskey => {
                "It has only a passkey of Doma. That works on your computers and not on your phone, so 1Password doesn’t have it.".into()
            }
            Why::File(name) => {
                format!("The file {} stays at 1Password.", doma_guard::clean(name, 60))
            }
            Why::Field(name) => format!(
                "You changed {} here. Change it in 1Password, too.",
                doma_guard::clean(crate::label(name), 60)
            ),
            Why::SshKey => "You changed this SSH key here. 1Password takes no changes of SSH keys from Doma.".into(),
            Why::NotAllowed => "You changed it here, and 1Password doesn’t let Doma change it there.".into(),
            Why::ChangeThere => "You changed it here. Change it in 1Password, too.".into(),
            Why::Archived => "It is in the archive of 1Password. Take it out of there, too.".into(),
            Why::Unreadable => "Doma can’t read it.".into(),
            Why::OnlyInArchive => "It is in the archive of 1Password, and only 1Password can read that.".into(),
            Why::OnlyHere => "It was deleted in 1Password. It stays here, because something in it is nowhere else, such as a passkey.".into(),
            Why::NotThere => "It isn’t in 1Password any more. Here it stays.".into(),
            Why::NoVault => "Doma doesn’t see its vault at 1Password any more. What you change here stays here.".into(),
            Why::Shared(name) => format!(
                "{} is only here, because you share its vault with others. If they may have it, add it in 1Password.",
                doma_guard::clean(crate::label(name), 60)
            ),
            Why::SameMoment => {
                "It was changed in 1Password at the same moment. If something is missing, look at its history there.".into()
            }
            Why::Refused(why) => doma_guard::clean(why, 200),
            Why::Locked => "This Doma can’t read its entry. If another computer has a newer Doma, update this one.".into(),
            Why::Other => "It isn’t the same at 1Password.".into(),
        }
    }
}

// ---- To look at ----

/// Something about 1Password that the owner should look at, as [`crate::About::OnePassword`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", remote = "Self")]
pub enum Matter {
    /// Why it isn't the same any more, and how many changes from here wait for that.
    Trouble(Trouble, usize),
    WantsCode,
    WantsPassword,
    /// See [`Now::First`].
    First,
    /// The five lists of [`Many`], each entry for itself. They wait for a yes, so nobody can ignore them.
    DeletedThere,
    PasswordThere,
    DeletedHere,
    PasswordHere,
    NewHere,
    Stays(Stay),
    /// From a newer Doma.
    Other,
}
or_newer!(Matter, Matter::Other);

/// A look this long ago is worth a word, also if nothing waits and it goes on by itself.
const LONG_AGO: SignedDuration = SignedDuration::from_hours(24);

/// For [`crate::Request::ToLookAt`]. The service and the made-up one share it. **What goes on by itself in a moment isn't in here,** or a
/// laptop in a train would have something to look at every day.
pub fn hints(state: &OnePassword, now: Timestamp) -> Vec<Hint> {
    let whole = |matter| Hint {
        id: None,
        about: About::OnePassword(matter),
    };
    let mut hints = Vec::new();
    match &state.now {
        Now::Trouble(trouble) => {
            let is_long_ago = match state.last {
                Some(last) => now.duration_since(last) > LONG_AGO,
                None => !state.has_begun,
            };
            let is_worth_it = match trouble {
                Trouble::Stopped | Trouble::Faster => false,
                Trouble::App(AtApp::NotYet | AtApp::WaitsForClick) => false,
                Trouble::NoNetwork | Trouble::TooMany | Trouble::App(AtApp::HungUp) => {
                    state.waits > 0 || is_long_ago
                }
                _ => true,
            };
            if is_worth_it {
                hints.push(whole(Matter::Trouble(trouble.clone(), state.waits)));
            }
        }
        Now::WantsCode => hints.push(whole(Matter::WantsCode)),
        Now::WantsPassword => hints.push(whole(Matter::WantsPassword)),
        Now::First(_) => hints.push(whole(Matter::First)),
        Now::Asks(many) => {
            let lists = [
                (&many.deleted_there, Matter::DeletedThere),
                (&many.passwords_there, Matter::PasswordThere),
                (&many.deleted_here, Matter::DeletedHere),
                (&many.passwords_here, Matter::PasswordHere),
                (&many.new_here, Matter::NewHere),
            ];
            for (ids, matter) in lists {
                hints.extend(ids.iter().map(|id| Hint {
                    id: Some(id.clone()),
                    about: About::OnePassword(matter.clone()),
                }));
            }
        }
        _ => {}
    }
    hints.extend(state.stays.iter().map(|stay| Hint {
        id: stay.id.clone(),
        about: About::OnePassword(Matter::Stays(stay.clone())),
    }));
    hints
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn what_goes_on_by_itself_is_nothing_to_look_at() {
        let now: Timestamp = "2026-12-30T14:05:12Z".parse().unwrap();
        let hours = |hours| Some(now - SignedDuration::from_hours(hours));
        let state = |trouble, waits, last| OnePassword {
            now: Now::Trouble(trouble),
            waits,
            last,
            ..OnePassword::default()
        };
        let quiet = [
            state(Trouble::NoNetwork, 0, hours(3)),
            state(Trouble::Stopped, 3, hours(48)),
            state(Trouble::App(AtApp::WaitsForClick), 1, None),
            OnePassword::default(),
        ];
        for state in quiet {
            assert_eq!(hints(&state, now), [], "{:?}", state.now);
        }
        let loud = [
            state(Trouble::NoNetwork, 1, hours(3)),
            state(Trouble::NoNetwork, 0, hours(25)),
            state(Trouble::ChangedMore, 0, hours(0)),
            state(Trouble::App(AtApp::SaidNo), 0, hours(0)),
        ];
        for state in loud {
            let hints = hints(&state, now);
            assert_eq!(hints.len(), 1, "{:?}", state.now);
            assert_eq!(hints[0].id, None);
        }
        let id = |last: char| Id::parse(&format!("{}{last}", "0".repeat(31))).unwrap();
        let stay = Stay {
            id: None,
            title: "Old".into(),
            why: Why::OnlyInArchive,
        };
        let asks = OnePassword {
            now: Now::Asks(Many {
                deleted_there: vec![id('1'), id('2')],
                new_here: vec![id('3')],
                ..Many::default()
            }),
            stays: vec![stay.clone()],
            ..OnePassword::default()
        };
        let hints = hints(&asks, now);
        assert_eq!(hints[1].id, Some(id('2')));
        let last: Vec<&About> = hints[2..].iter().map(|hint| &hint.about).collect();
        let [new, stays] = [Matter::NewHere, Matter::Stays(stay)].map(About::OnePassword);
        assert_eq!(last, [&new, &stays]);
        let text = serde_json::to_string(&hints).unwrap();
        assert_eq!(serde_json::from_str::<Vec<Hint>>(&text).unwrap(), hints);
    }

    #[test]
    fn whose_it_is_has_a_name_in_every_way() {
        let mut state = OnePassword::default();
        assert_eq!(state.account(), "A service account");
        state.email = "sam@example.org".into();
        assert_eq!(state.account(), "sam@example.org");
        state.app = Some(ByApp {
            account: "Sam".into(),
            changes: Changes::All,
        });
        assert_eq!(state.account(), "Sam");
    }

    #[test]
    fn a_number_can_be_nothing_but_letters_and_digits() {
        let key = Key::parse("vault1/item2").unwrap();
        assert_eq!(key.to_string(), "vault1/item2");
        assert_eq!(Key::of_origin(&key.origin()), Some(key));
        for odd in [
            "",
            "a",
            "a/",
            "/b",
            "a/b/c",
            "a/--vault",
            "a/b=c",
            "../b",
            "a/ü",
        ] {
            assert_eq!(Key::parse(odd), None, "{odd}");
        }
        let long = "x".repeat(65);
        assert!(Key::new(&long, "a").is_none());
        // What an import of an older file wrote, without a vault.
        assert_eq!(Key::of_origin("1password:item"), None);
        assert!(serde_json::from_value::<Key>(json!("a/$(x)")).is_err());
    }

    #[test]
    fn nothing_that_opens_the_account_shows_itself() {
        let sign_in = SignIn {
            address: "my.1password.com".into(),
            email: "sam@example.org".into(),
            secret_key: Secret::new("A3-HUNTER"),
            password: Secret::new("hunter2"),
            device: Some(Secret::new("hunter3")),
            token: Some(Secret::new("ops_hunter")),
            app: None,
        };
        let wish = crate::Request::OnePassword(Wish::SignIn {
            sign_in: sign_in.clone(),
            keeps: true,
        });
        let said = Said::SignedIn {
            account: "A".into(),
            device: Secret::new("hunter4"),
        };
        for text in [
            format!("{wish:?}"),
            format!("{:?}", Job::SignIn(sign_in.clone())),
            format!("{said:?}"),
        ] {
            assert!(!text.to_lowercase().contains("hunter"), "{text}");
        }
        let text = serde_json::to_string(&Job::SignIn(sign_in.clone())).unwrap();
        assert!(!text.contains("hunter2"));
        assert_eq!(
            serde_json::from_str::<Job>(&text).unwrap(),
            Job::SignIn(sign_in)
        );
    }

    #[test]
    fn every_state_of_the_app_has_a_sentence_and_what_helps() {
        let all = [
            (AtApp::NotYet, Standing::Waits, None),
            (AtApp::NotInstalled, Standing::Waits, Some(Button::Get)),
            (AtApp::NotOpen, Standing::Waits, Some(Button::Open)),
            (AtApp::SwitchedOff, Standing::Waits, Some(Button::Open)),
            (AtApp::WaitsForClick, Standing::Waits, Some(Button::Open)),
            (AtApp::SaidNo, Standing::Waits, Some(Button::AskAgain)),
            (AtApp::RanOut, Standing::Waits, Some(Button::AskAgain)),
            (AtApp::Silent, Standing::Waits, Some(Button::Open)),
            (AtApp::HungUp, Standing::Waits, Some(Button::Open)),
            (AtApp::NoSuchAccount, Standing::WantsYou, Some(Button::Name)),
            (AtApp::InARoom, Standing::WantsYou, Some(Button::Get)),
            (AtApp::Stranger("evil\n".into()), Standing::WantsYou, None),
            (AtApp::NotUnderstood, Standing::Waits, Some(Button::Open)),
        ];
        for (at, standing, button) in all {
            let trouble = Trouble::App(at.clone());
            let text = trouble.to_string();
            assert!(text.ends_with('.') && !text.contains('\n'), "{text}");
            assert_eq!(at.button(), button, "{text}");
            let now = Now::Trouble(trouble);
            assert_eq!(now.standing(), standing, "{text}");
            let json = serde_json::to_string(&now).unwrap();
            assert_eq!(serde_json::from_str::<Now>(&json).unwrap(), now);
        }
        // One of a newer Doma.
        let newer: Trouble = serde_json::from_value(json!({ "app": "on-the-moon" })).unwrap();
        assert!(matches!(newer, Trouble::Other(_)));
        let app: SignIn =
            serde_json::from_value(json!({ "app": { "account": "Sam", "changes": "some" } }))
                .unwrap();
        assert_eq!(app.app.unwrap().changes, Changes::Trial);
        assert_eq!(serde_json::from_str::<SignIn>("{}").unwrap().app, None);
    }

    #[test]
    fn a_newer_word_leaves_the_rest_readable() {
        let state = json!({
            "now": { "dances": { "with": 3 } }, "email": "sam@example.org",
            "stays": [{ "title": "A", "why": { "haunted": 1 } }, { "title": "B", "why": "no-password" }],
        });
        let state: OnePassword = serde_json::from_value(state).unwrap();
        assert_eq!(
            (state.now, state.email.as_str()),
            (Now::Other, "sam@example.org")
        );
        let why: Vec<Why> = state.stays.into_iter().map(|stay| stay.why).collect();
        assert_eq!(why, [Why::Other, Why::NoPassword]);
        let sort: Sort = serde_json::from_value(json!("hologram")).unwrap();
        assert_eq!(sort, Sort::Other);
        let trouble: Trouble = serde_json::from_value(json!("on-the-moon")).unwrap();
        assert!(matches!(trouble, Trouble::Other(_)));
    }

    #[test]
    fn whoever_only_looks_at_the_status_hears_when_somebody_is_needed() {
        for (now, standing) in [
            (Now::Off, Standing::Off),
            (Now::Same, Standing::Same),
            (Now::Looks, Standing::Looks),
            (Now::Trouble(Trouble::NoNetwork), Standing::Waits),
            (Now::Trouble(Trouble::ChangedMore), Standing::WantsYou),
            (Now::WantsPassword, Standing::WantsYou),
            (Now::First(Preview::default()), Standing::WantsYou),
        ] {
            assert_eq!(now.standing(), standing, "{now:?}");
        }
    }
}
