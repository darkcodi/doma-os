//! Which field of an item is which field of an entry, and whether two values are the same.
//!
//! The names are those that an import of a `.1pux` file gives (`crates/key-import/src/onepux.rs`), so that both make the same entry. **A name is
//! only for people, and two fields can have the same one.** So [`Common`] remembers the number of each field at 1Password, and a field keeps
//! its name here, whatever happens around it there.

use base64::Engine;
use base64::prelude::{BASE64_STANDARD, BASE64_STANDARD_NO_PAD};
use doma_keys::one_password::{ARCHIVED, At, FAVORITE, Item, Key, MARK, Piece, Sort};
use doma_keys::{Code, Id, Kind, Secret, field};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use zeroize::Zeroizing;

/// Longer ones stand in front of nothing. The import does the same.
const LONGEST_NAME: usize = 80;
/// Doma keeps no files, and says which ones there are.
pub(crate) const FILE: &str = "more/File in 1Password";

/// The kind of the entry for a category of `op`, and what it was if Doma has no kind of its own for that.
pub fn kind(category: &str) -> (Kind, &'static str) {
    match category {
        "LOGIN" => (Kind::Login, ""),
        "PASSWORD" => (Kind::Login, "Password"),
        "DATABASE" => (Kind::Login, "Database"),
        "WIRELESS_ROUTER" => (Kind::Login, "Wireless router"),
        "SERVER" => (Kind::Login, "Server"),
        "EMAIL_ACCOUNT" => (Kind::Login, "Email account"),
        "API_CREDENTIAL" => (Kind::Token, ""),
        "SSH_KEY" => (Kind::SshKey, ""),
        "SECURE_NOTE" => (Kind::Note, ""),
        "CREDIT_CARD" => (Kind::Note, "Credit card"),
        "IDENTITY" => (Kind::Note, "Identity"),
        "DOCUMENT" => (Kind::Note, "Document"),
        "SOFTWARE_LICENSE" => (Kind::Note, "Software license"),
        "BANK_ACCOUNT" => (Kind::Note, "Bank account"),
        "DRIVER_LICENSE" => (Kind::Note, "Driver license"),
        "OUTDOOR_LICENSE" => (Kind::Note, "Outdoor license"),
        "MEMBERSHIP" => (Kind::Note, "Membership"),
        "PASSPORT" => (Kind::Note, "Passport"),
        "REWARD_PROGRAM" => (Kind::Note, "Reward program"),
        "SOCIAL_SECURITY_NUMBER" => (Kind::Note, "Social security number"),
        "MEDICAL_RECORD" => (Kind::Note, "Medical record"),
        "CRYPTO_WALLET" => (Kind::Note, "Crypto wallet"),
        _ => (Kind::Note, "Other"),
    }
}

/// Whether both sides have this field. **Everything else belongs to Doma alone,** and no item can set it: where an entry was before, whether it
/// asks or signs, passkeys, and a password that no site has confirmed yet.
pub fn is_shared(name: &str) -> bool {
    let is_list = |start: &str| {
        let rest = name.strip_prefix(start);
        rest.is_some_and(|rest| rest.is_empty() || rest.starts_with(' '))
    };
    [
        field::TITLE,
        field::USER,
        field::PASSWORD,
        field::CODE,
        field::TOKEN,
        field::ENDS,
        field::NOTE,
        field::PUBLIC_KEY,
    ]
    .contains(&name)
        || is_list(field::WEBSITE)
        || is_list(field::TAG)
        || name.starts_with(field::HIDDEN)
        || name.starts_with(field::MORE) && !name.starts_with(FILE)
}

/// The fields that count more than a deletion on the other side.
pub(crate) fn is_important(name: &str) -> bool {
    [field::PASSWORD, field::CODE, field::TOKEN, field::NOTE].contains(&name)
        || name.starts_with(field::HIDDEN)
}

// ---- What both had ----

/// What an entry and its item had when they were last the same. **It lies in the sealed file of the entry,** as names with a text
/// (`doma_vault::Entry::elsewhere`), so a power cut or an old backup can't separate the two, and it gets to the other computer with it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Common {
    /// The account, and the item in it.
    pub item: Option<(String, Key)>,
    /// Items that this entry had before: in another vault, or in the archive because Doma has put it there. **If one of them comes back, it is
    /// something else,** and what is still in the archive isn't shown again.
    pub before: BTreeSet<Key>,
    /// What had become of the item. This stays when the content of the entry goes after 30 days, and so do all but the checksums.
    pub state: State,
    /// The private half of an SSH key came with the item. Otherwise it is only here.
    pub has_their_key: bool,
    /// The name of its vault, which is a tag here and none there.
    pub vault: String,
    pub(crate) fields: BTreeMap<String, Had>,
}

/// Where the item was.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum State {
    #[default]
    There,
    /// Somebody has put it into the archive there. The entry stays, and Firefox doesn't offer it.
    Archived,
    /// Doma has put it into the archive, because the entry was deleted here. **Nobody but 1Password's own apps can take it out again,** so who
    /// brings the entry back here makes a new item. The same if somebody else had put it there before, see [`Common::note_when_back`].
    PutAway,
    /// Deleted for good, or it is in **Recently Deleted**. Somebody who brings the entry back here makes a new item.
    Gone,
    /// The same, and the entry is still here, because something in it was never there. It doesn't go there again by itself.
    OnlyHere,
    /// Nobody sees its vault any more. What happens here stays here until somebody does.
    NoVault,
}

/// A field as both had it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Had {
    /// [`sum`], or empty if neither side had it.
    pub sum: String,
    /// [`Piece::id`]
    pub piece: String,
}

/// The names of those texts.
pub const ITEM: &str = "item";
pub const STATE: &str = "state";
const VAULT: &str = "vault";
const KEY: &str = "key";
const BEFORE: &str = "before/";
pub(crate) const COMMON: &str = "common/";

pub(crate) fn note_of_item(account: &str, key: &Key) -> (String, String) {
    (ITEM.into(), format!("{account}/{key}"))
}

pub(crate) fn note_of_before(account: &str, key: &Key) -> (String, String) {
    (format!("{BEFORE}{key}"), account.into())
}

/// The private half of the key is that of the item now.
pub(crate) fn note_of_their_key() -> (String, String) {
    (KEY.into(), "theirs".into())
}

pub(crate) fn note_of_state(state: State) -> (String, String) {
    let text = match state {
        State::There => "there",
        State::Archived => "archived",
        State::PutAway => "put-away",
        State::Gone => "gone",
        State::OnlyHere => "only-here",
        State::NoVault => "no-vault",
    };
    (STATE.into(), text.into())
}

pub(crate) fn note_of_vault(name: &str) -> (String, String) {
    (VAULT.into(), name.into())
}

pub(crate) fn note_of_field(name: &str, had: &Had) -> (String, String) {
    (
        format!("{COMMON}{name}"),
        format!("{} {}", had.sum, had.piece),
    )
}

impl Common {
    /// From the names and texts that lie in the file of the entry. What isn't known is from a newer Doma and left out.
    pub fn read<'a>(notes: impl IntoIterator<Item = (&'a str, &'a str)>) -> Common {
        let mut common = Common::default();
        for (name, text) in notes {
            match name {
                ITEM => {
                    let item = text.split_once('/');
                    common.item =
                        item.and_then(|(account, key)| Some((account.into(), Key::parse(key)?)));
                }
                STATE => {
                    common.state = match text {
                        "archived" => State::Archived,
                        "put-away" => State::PutAway,
                        "gone" => State::Gone,
                        "only-here" => State::OnlyHere,
                        "no-vault" => State::NoVault,
                        _ => State::There,
                    }
                }
                VAULT => common.vault = text.into(),
                KEY => common.has_their_key = text == "theirs",
                name if name.starts_with(BEFORE) => {
                    common.before.extend(Key::parse(&name[BEFORE.len()..]));
                }
                name => {
                    let field = name.strip_prefix(COMMON);
                    if let (Some(field), Some((sum, piece))) = (field, text.split_once(' ')) {
                        let had = Had {
                            sum: sum.into(),
                            piece: piece.into(),
                        };
                        common.fields.insert(field.into(), had);
                    }
                }
            }
        }
        common
    }

    pub fn key(&self) -> Option<&Key> {
        self.item.as_ref().map(|(_, key)| key)
    }

    /// What has to be noted as somebody brings the entry out of **Deleted**: a name and a text. They want it back everywhere, and an item that
    /// the phone had put into the archive before would keep it from Firefox and from the phone.
    pub fn note_when_back(&self) -> Option<(String, String)> {
        (self.state == State::Archived).then(|| note_of_state(State::PutAway))
    }
}

// ---- The same or not ----

/// A checksum for a value. Two values that mean the same have the same one: a code as an address or only as its secret, another end of a
/// line, tags in another order. **It holds the number of the entry, too,** so nobody can see that two entries have the same password.
pub(crate) fn sum(id: &Id, name: &str, sort: Sort, text: &str) -> String {
    let mut hash = Sha256::new();
    hash.update(b"os.doma keys, the same as 1password, 1\n");
    for part in [id.as_str(), name, &form(name, sort, text)] {
        hash.update((part.len() as u64).to_be_bytes());
        hash.update(part.as_bytes());
    }
    hex::encode(&hash.finalize()[..16])
}

fn form(name: &str, sort: Sort, text: &str) -> Zeroizing<String> {
    let lines = |keeps_order: bool| {
        let lines = text.lines().map(str::trim).filter(|line| !line.is_empty());
        let mut lines: Vec<&str> = lines.collect();
        if !keeps_order {
            lines.sort_unstable();
            lines.dedup();
        }
        lines.join("\n")
    };
    let words = |text: &str, most: usize| {
        let words = text.split_whitespace().take(most);
        words.collect::<Vec<_>>().join(" ")
    };
    Zeroizing::new(match (name, sort) {
        (field::CODE, _) | (_, Sort::Code) => {
            let code = Code::parse(text).map(|code| code.to_compare());
            code.map_or_else(|_| text.to_owned(), |code| code.reveal().to_owned())
        }
        (field::PASSWORD | field::TOKEN, _) | (_, Sort::Password | Sort::Hidden) => text.to_owned(),
        (field::WEBSITE, _) => lines(true),
        (field::TAG, _) => lines(false),
        // Without its name, which is another one on each computer.
        (field::PUBLIC_KEY, _) => words(text, 2),
        // `op` puts an address into one line, in another order than the export of 1Password.
        (_, Sort::Address) => {
            let text = text.to_lowercase().replace([',', '\n'], " ");
            let mut words: Vec<&str> = text.split_whitespace().collect();
            words.sort_unstable();
            words.join(" ")
        }
        _ => text.replace("\r\n", "\n").trim_end().to_owned(),
    })
}

/// `ssh:SHA256:…` for the line of a public key, as [`field::FROM`] of an SSH key has it.
pub(crate) fn origin_of_key(public: &str) -> Option<String> {
    let blob = BASE64_STANDARD
        .decode(public.split_whitespace().nth(1)?)
        .ok()?;
    let sum = BASE64_STANDARD_NO_PAD.encode(Sha256::digest(blob));
    Some(format!("ssh:SHA256:{sum}"))
}

// ---- Theirs ----

/// A field of an item under the name that it has here.
#[derive(Debug, Clone)]
pub(crate) struct Spot {
    pub at: At,
    pub sort: Sort,
    /// `None`: something is there, and nobody says what.
    pub text: Option<Secret>,
}

impl Spot {
    /// [`Piece::id`]
    pub fn piece(&self) -> &str {
        match &self.at {
            At::Piece(id) => id,
            _ => "",
        }
    }
}

/// An item in the words of Doma Keys. All websites are one field, and so are all tags, each in a line of its own.
#[derive(Debug, Clone)]
pub(crate) struct Theirs {
    pub kind: Kind,
    pub was: &'static str,
    pub fields: BTreeMap<String, Spot>,
    /// It comes along with the public half, which says whether it is the same key.
    pub private_key: Option<Secret>,
    /// `op` changes nothing of such an item.
    pub is_fixed: bool,
}

fn joined(lines: impl IntoIterator<Item = String>) -> Secret {
    let mut text = Zeroizing::new(String::new());
    let mut seen = BTreeSet::new();
    for line in lines {
        // A line break in a tag would make two of it.
        let line = line.replace(['\n', '\r'], " ");
        if !line.trim().is_empty() && seen.insert(line.clone()) {
            if !text.is_empty() {
                text.push('\n');
            }
            text.push_str(&line);
        }
    }
    text.into()
}

/// The number of the entry from which Doma has made this item.
pub(crate) fn mark(item: &Item) -> Option<Id> {
    let mut pieces = item.pieces.iter().filter(|piece| is_mark(piece));
    pieces.find_map(|piece| Id::parse(piece.value.as_ref()?.reveal()))
}

fn is_mark(piece: &Piece) -> bool {
    piece.label == MARK || piece.id == MARK
}

impl Theirs {
    pub fn of(item: &Item, had: &Common) -> Theirs {
        let (kind, was) = kind(&item.category);
        let mut theirs = Theirs {
            is_fixed: kind == Kind::SshKey,
            kind,
            was,
            fields: BTreeMap::new(),
            private_key: None,
        };
        let name = |piece: &Piece| {
            let mut known = had.fields.iter();
            let known = known.find(|(_, had)| !piece.id.is_empty() && had.piece == piece.id);
            known.map(|(name, _)| name.clone())
        };
        let text = |at, text: Secret| Spot {
            at,
            sort: Sort::Text,
            text: Some(text),
        };
        let title = match item.title.trim() {
            "" => "Without a name",
            title => title,
        };
        theirs
            .fields
            .insert(field::TITLE.into(), text(At::Title, Secret::new(title)));
        let websites = joined(item.websites.iter().cloned());
        if !websites.is_empty() {
            theirs
                .fields
                .insert(field::WEBSITE.into(), text(At::Website, websites));
        }
        let tags = joined(item.tags.iter().cloned());
        theirs
            .fields
            .insert(field::TAG.into(), text(At::Tags, tags));

        // Those that have a name here already go first, so that no new one takes it.
        let (known, new): (Vec<&Piece>, Vec<&Piece>) =
            item.pieces.iter().partition(|piece| name(piece).is_some());
        for piece in known.into_iter().chain(new) {
            theirs.is_fixed |= piece.sort == Sort::Other;
            if is_mark(piece) {
                continue;
            }
            match piece.sort {
                Sort::PrivateKey => {
                    theirs.private_key = piece.value.clone();
                    continue;
                }
                _ if theirs.kind == Kind::SshKey
                    && ["fingerprint", "key_type"].contains(&piece.id.as_str()) =>
                {
                    continue;
                }
                _ => {}
            }
            if piece.value.as_ref().is_some_and(Secret::is_empty) {
                continue;
            }
            let own = name(piece).unwrap_or_else(|| theirs.name_for(piece, had, &item.pieces));
            let spot = Spot {
                at: At::Piece(piece.id.clone()),
                sort: piece.sort,
                text: piece.value.clone(),
            };
            theirs.fields.insert(own, spot);
        }
        theirs
    }

    /// The same as `read_field` in `crates/key-import/src/onepux.rs`.
    fn name_for(&self, piece: &Piece, had: &Common, all: &[Piece]) -> String {
        let is_free = |name: &str| {
            let taken = had.fields.get(name);
            let is_there = |id: &str| all.iter().any(|one| one.id == id);
            let taken = taken.is_some_and(|had| {
                !had.piece.is_empty() && had.piece != piece.id && is_there(&had.piece)
            });
            !self.fields.contains_key(name) && !taken
        };
        let known = match (piece.sort, piece.id.as_str()) {
            (Sort::User, _) | (_, "username" | "pop_username") => Some(field::USER),
            (Sort::Password, _) | (_, "password" | "wireless_password" | "pop_password") => {
                Some(field::PASSWORD)
            }
            (Sort::Note, _) => Some(field::NOTE),
            (Sort::PublicKey, _) => Some(field::PUBLIC_KEY),
            (_, "credential") => Some(field::TOKEN),
            (Sort::Text, "hostname" | "url") => Some(field::WEBSITE),
            (Sort::Day, "expires") => Some(field::ENDS),
            (Sort::Code, _) => {
                let text = piece.value.as_ref().map(Secret::reveal);
                text.filter(|text| Code::parse(text).is_ok())
                    .map(|_| field::CODE)
            }
            _ => None,
        };
        if let Some(known) = known.filter(|name| is_free(name)) {
            return known.into();
        }
        let label = match piece.label.is_empty() {
            true => piece.id.as_str(),
            false => piece.label.as_str(),
        };
        let label = if label.is_empty() { "Field" } else { label };
        let label = match (piece.sort, piece.section.is_empty()) {
            (Sort::Code, _) => "One-time code".to_owned(),
            (_, true) => label.to_owned(),
            (_, false) => format!("{}/{label}", piece.section),
        };
        let start = match piece.sort {
            Sort::Hidden | Sort::Password | Sort::Code | Sort::Other | Sort::PrivateKey => {
                field::HIDDEN
            }
            _ => field::MORE,
        };
        let name = format!("{start}{label}");
        let name = name.chars().filter(|letter| !letter.is_control());
        let name: String = name.take(LONGEST_NAME).collect();
        let numbered = (2..).map(|number| format!("{name} {number}"));
        let mut names = std::iter::once(name.clone()).chain(numbered);
        names.find(|name| is_free(name)).unwrap_or_default()
    }
}

/// Whether an entry has this tag here and an item doesn't: a vault, the star, and the archive, which an import writes there. `vaults` has the
/// names of all vaults that this account has or had. **A tag that the item has itself is a real one,** also if a vault has the same name.
pub(crate) fn is_own_tag(tag: &str, item: &Item, had: &Common, vaults: &BTreeSet<String>) -> bool {
    let names = [item.vault.as_str(), had.vault.as_str(), ARCHIVED, FAVORITE];
    let is_name = names.contains(&tag) || vaults.contains(tag);
    is_name && !item.tags.iter().any(|own| own == tag)
}

/// The tags of the entry for these tags of the item, in the order that an import gives them. **The archive isn't one of them,** only a note
/// ([`State`]): a new tag would bring an entry back that was deleted on the other computer, because that is a change.
pub(crate) fn with_own_tags(item: &Item, tags: &str, was_favorite: bool) -> Vec<String> {
    let first = std::iter::once(item.vault.as_str());
    // The app says nothing about it. Then it stays as it is.
    let is_favorite = item.is_favorite || item.is_from_app && was_favorite;
    let last = is_favorite.then_some(FAVORITE);
    let all = first.chain(tags.lines()).chain(last);
    let all = joined(all.map(str::to_owned));
    all.reveal().lines().map(str::to_owned).collect()
}

/// Where a field goes that isn't at 1Password yet. The three of a login are always there, only empty.
pub(crate) fn place_for(name: &str) -> (At, Sort) {
    let piece = |id: &str| At::Piece(id.into());
    match name {
        field::TITLE => (At::Title, Sort::Text),
        field::WEBSITE => (At::Website, Sort::Text),
        field::TAG => (At::Tags, Sort::Text),
        field::USER => (piece("username"), Sort::User),
        field::PASSWORD => (piece("password"), Sort::Password),
        field::NOTE => (piece("notesPlain"), Sort::Note),
        field::TOKEN => (piece("credential"), Sort::Hidden),
        field::ENDS => (piece("expires"), Sort::Day),
        field::CODE => (At::New("one-time password".into()), Sort::Code),
        name => match name.strip_prefix(field::HIDDEN) {
            Some(name) => (At::New(name.into()), Sort::Hidden),
            None => {
                let name = name.strip_prefix(field::MORE).unwrap_or(name);
                (At::New(name.into()), Sort::Text)
            }
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id() -> Id {
        Id::parse("0123456789abcdef0123456789abcdef").unwrap()
    }

    #[test]
    fn what_means_the_same_is_the_same() {
        let same = |name: &str, sort, a: &str, b: &str| {
            sum(&id(), name, sort, a) == sum(&id(), name, sort, b)
        };
        let code = "otpauth://totp/GitHub:sam?secret=jbswy3dp&issuer=GitHub";
        assert!(same("code", Sort::Code, code, "JBSW Y3DP"));
        assert!(!same("code", Sort::Code, code, "JBSW Y3DP&digits=8"));
        assert!(same("note", Sort::Note, "a\r\nb\n", "a\nb"));
        assert!(same("tag", Sort::Text, "work\nhome", "home\nwork"));
        assert!(!same(
            "website",
            Sort::Text,
            "a.example\nb.example",
            "b.example\na.example"
        ));
        let (export, op) = ("Main 1\n1010 Vienna\nat", "Main 1, Vienna, 1010, at");
        assert!(same("more/address", Sort::Address, export, op));
        assert!(!same("more/address", Sort::Text, export, op));
        // A space at the end belongs to a password.
        assert!(!same("password", Sort::Password, "a", "a "));
        assert!(!same("password", Sort::Password, "a\r\nb", "a\nb"));
        let other = Id::parse(&"0".repeat(32)).unwrap();
        assert_ne!(
            sum(&id(), "password", Sort::Password, "a"),
            sum(&other, "password", Sort::Password, "a")
        );
    }

    #[test]
    fn no_item_sets_what_belongs_to_doma() {
        for name in [
            "title",
            "website 2",
            "tag 14",
            "hidden/PIN",
            "more/Town",
            "code",
        ] {
            assert!(is_shared(name), "{name}");
        }
        for name in [
            "from",
            "asks",
            "signs",
            "was-in",
            "was",
            "folder",
            "app",
            "new-password",
            "passkey/x",
            "private-key",
            "env/PORT",
            "more/File in 1Password 2",
            "hologram",
            "websites",
            "shared",
        ] {
            assert!(!is_shared(name), "{name}");
        }
    }

    #[test]
    fn what_both_had_comes_back() {
        let key = Key::parse("v/i").unwrap();
        let before = Key::parse("w/j").unwrap();
        let had = Had {
            sum: sum(&id(), "hidden/PIN", Sort::Hidden, "1"),
            piece: "x y".into(),
        };
        let notes = [
            note_of_item("ACCOUNT", &key),
            note_of_state(State::Archived),
            note_of_vault("Personal"),
            note_of_before("ACCOUNT", &before),
            note_of_their_key(),
            note_of_field("hidden/PIN", &had),
            ("hologram".into(), "x".into()),
        ];
        let notes = notes
            .iter()
            .map(|(name, text)| (name.as_str(), text.as_str()));
        let common = Common::read(notes);
        assert_eq!(common.item, Some(("ACCOUNT".into(), key)));
        assert_eq!(common.state, State::Archived);
        assert_eq!(common.vault, "Personal");
        assert_eq!(common.before, [before].into());
        assert!(common.has_their_key);
        assert_eq!(common.fields.get("hidden/PIN"), Some(&had));
        assert_eq!(common.fields.len(), 1);
    }

    #[test]
    fn a_key_has_the_same_origin_as_in_an_import() {
        // What `ssh-keygen -l` says about it.
        let public =
            "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOMqqnkVzrm0SdG6UOoqKLsabgH5C9okWi0dh2l9GKJl sam";
        let origin = origin_of_key(public).unwrap();
        assert_eq!(
            origin,
            "ssh:SHA256:+DiY3wvvV6TuJJhbpZisF/zLDA0zPMSvHdkr4UvCOqU"
        );
        assert_eq!(origin_of_key("nonsense"), None);
    }
}
