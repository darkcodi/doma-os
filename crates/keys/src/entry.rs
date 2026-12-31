//! What Doma Keys keeps: entries with fields, and how they look to those who may not see the secrets in them.
//!
//! An entry is a kind and a list of fields by name. The names are here, once for all: `crates/vault` keeps the fields with their earlier
//! values, the imports fill them, and windows and programs ask for them. **Only add names, never give one another meaning,** because the
//! owner's other computer may run an older Doma.

use crate::Secret;
use jiff::Timestamp;
use serde::{Deserialize, Deserializer, Serialize};
use std::fmt;

/// The names of fields. [`is_secret`] says which of them nobody sees without asking.
pub mod field {
    /// Its name in the list: `GitHub`, `PC`.
    pub const TITLE: &str = "title";
    /// Where it belongs: an address, or only the name of a server. More of them are `website 2`, `website 3`.
    pub const WEBSITE: &str = "website";
    pub const USER: &str = "user";
    pub const PASSWORD: &str = "password";
    /// Doma has made it for this account and filled it in, and nobody has said yet that the site took it. **It is saved before a page gets
    /// it,** or the owner could be locked out by a password that nobody knows. **Save** makes it the [`PASSWORD`].
    pub const NEW_PASSWORD: &str = "new-password";
    /// A one-time code: `otpauth://totp/…`, or only its secret. [`crate::Code`] reads it.
    pub const CODE: &str = "code";
    /// `passkey/<number>`, with [`crate::Passkey`] as JSON. The number is that of the passkey, in Base64 for addresses.
    pub const PASSKEY: &str = "passkey/";
    pub const TOKEN: &str = "token";
    /// The day after which a token is worth nothing: `2027-01-11`.
    pub const ENDS: &str = "ends";
    /// A file of OpenSSH, without a passphrase.
    pub const PRIVATE_KEY: &str = "private-key";
    /// The line for a server, `ssh-ed25519 AAAA…`.
    pub const PUBLIC_KEY: &str = "public-key";
    /// `yes`: Git signs commits with this key.
    pub const SIGNS: &str = "signs";
    /// The name of a vault at 1Password in which others can write, too. What is in there can be from them.
    pub const SHARED: &str = "shared";
    /// The folder of a project.
    pub const FOLDER: &str = "folder";
    /// `env/DATABASE_URL`, for a project, and for a token with several parts, such as the one of AWS.
    pub const VALUE: &str = "env/";
    /// The text of a note. In every other entry it is a remark that isn't secret.
    pub const NOTE: &str = "note";
    /// A whole file that was a key.
    pub const FILE: &str = "file";
    /// What an import found under another name. The first of the two is secret.
    pub const HIDDEN: &str = "hidden/";
    pub const MORE: &str = "more/";
    /// The second one is `tag 2`.
    pub const TAG: &str = "tag";
    /// What it was in the program that it comes from: `Credit card`.
    pub const WAS: &str = "was";
    /// Where it is from, the same for the same thing: `1password:<number>`, `cargo:crates-io`, `git:https://github.com`, `project:<folder>`.
    /// Whoever brings that again changes this entry and makes no second one, and a helper finds its key by it. **Two entries of one kind with
    /// the same origin become one,** also if each of them was made on another computer.
    pub const FROM: &str = "from";
    /// `always`: a permission for a while isn't offered. Setting it takes back the ones that run.
    pub const ASKS: &str = "asks";
    /// The file that it was in before it moved in, such as `~/.ssh/id_ed25519`. **Put everything back** writes it there again. The second one
    /// is `was-in 2`.
    pub const WAS_IN: &str = "was-in";
    /// For [`super::Kind::App`]: the program that has saved it, and what the Secret Service wants to have back.
    pub const APP: &str = "app";
    pub const ATTRIBUTES: &str = "attributes";
    pub const CONTENT_TYPE: &str = "content-type";
    /// In Base64, because an app may save any bytes.
    pub const SAVED: &str = "saved";
}

/// The number of an entry: 32 digits of the kind `0-9a-f`. It is random and says nothing.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
pub struct Id(String);

impl Id {
    pub fn parse(text: &str) -> Option<Id> {
        let fits = text.len() == 32 && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
        fits.then(|| Id(text.into()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for Id {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl fmt::Debug for Id {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Id({})", self.0)
    }
}

/// It ends up as the name of a file, so nothing else gets through.
impl<'de> Deserialize<'de> for Id {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Id, D::Error> {
        let text = String::deserialize(from)?;
        Id::parse(&text).ok_or_else(|| serde::de::Error::custom("that is no number of an entry"))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Kind {
    /// Also with a passkey or a one-time code, which belong to the same account.
    Login,
    SshKey,
    /// For one program or one server.
    Token,
    /// The values of a `.env`.
    Project,
    Note,
    /// The password of an app, which the app itself has saved. It stays on this computer, and the window doesn't count it.
    App,
    /// From a newer Doma. It stays as it is.
    Other(String),
}

/// Those that show at the left, in this order.
pub const KINDS: [Kind; 5] = [
    Kind::Login,
    Kind::SshKey,
    Kind::Token,
    Kind::Project,
    Kind::Note,
];

impl Kind {
    pub fn as_str(&self) -> &str {
        match self {
            Kind::Login => "login",
            Kind::SshKey => "ssh-key",
            Kind::Token => "token",
            Kind::Project => "project",
            Kind::Note => "note",
            Kind::App => "app",
            Kind::Other(name) => name,
        }
    }

    pub fn parse(text: &str) -> Kind {
        let known = KINDS.into_iter().chain([Kind::App]);
        let mut fitting = known.filter(|kind| kind.as_str() == text);
        fitting.next().unwrap_or_else(|| Kind::Other(text.into()))
    }

    /// `Logins`, at the left.
    pub fn several(&self) -> &str {
        match self {
            Kind::Login => "Logins",
            Kind::SshKey => "SSH keys",
            Kind::Token => "Tokens",
            Kind::Project => "Projects",
            Kind::Note => "Notes",
            Kind::App => "Passwords of apps",
            Kind::Other(_) => "Others",
        }
    }

    /// `Login`, below the title of an entry.
    pub fn one(&self) -> &str {
        match self {
            Kind::Login => "Login",
            Kind::SshKey => "SSH key",
            Kind::Token => "Token",
            Kind::Project => "Project",
            Kind::Note => "Note",
            Kind::App => "Password of an app",
            Kind::Other(_) => "Something newer",
        }
    }

    /// Whether every program of the owner may know its name. A program has to name the token that it asks for. That there is a login
    /// at a bank is nobody's business.
    pub fn is_for_programs(&self) -> bool {
        matches!(self, Kind::SshKey | Kind::Token | Kind::Project)
    }

    /// The field that **Copy password** copies. A project has several values and none that is the main one.
    pub fn main_field(&self) -> Option<&'static str> {
        match self {
            Kind::Login => Some(field::PASSWORD),
            Kind::SshKey => Some(field::PUBLIC_KEY),
            Kind::Token => Some(field::TOKEN),
            Kind::Note => Some(field::NOTE),
            Kind::App => Some(field::SAVED),
            Kind::Project | Kind::Other(_) => None,
        }
    }
}

impl Serialize for Kind {
    fn serialize<S: serde::Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
        to.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for Kind {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Kind, D::Error> {
        Ok(Kind::parse(&String::deserialize(from)?))
    }
}

/// Without its number: `website 2` is a `website`, and `env/PORT` begins with `env/`.
fn plain(name: &str) -> &str {
    let numbered = name.rsplit_once(' ').filter(|(_, number)| {
        !number.is_empty() && number.bytes().all(|digit| digit.is_ascii_digit())
    });
    numbered.map_or(name, |(name, _)| name)
}

/// Whether the value of a field only comes after a click or a question. **A field that nobody here knows is secret,** because a newer Doma
/// may have made it.
pub fn is_secret(kind: &Kind, name: &str) -> bool {
    if name.starts_with(field::MORE) {
        return false;
    }
    match plain(name) {
        field::NOTE => *kind == Kind::Note,
        name => !matches!(
            name,
            field::TITLE
                | field::WEBSITE
                | field::USER
                | field::ENDS
                | field::PUBLIC_KEY
                | field::SIGNS
                | field::SHARED
                | field::FOLDER
                | field::TAG
                | field::WAS
                | field::FROM
                | field::ASKS
                | field::APP
                | field::ATTRIBUTES
                | field::CONTENT_TYPE
                | field::WAS_IN
        ),
    }
}

/// What stands in front of a field in a window, without the colon.
pub fn label(name: &str) -> &str {
    for start in [field::VALUE, field::HIDDEN, field::MORE] {
        if let Some(own) = name.strip_prefix(start) {
            return own;
        }
    }
    if name.starts_with(field::PASSKEY) {
        return "Passkey";
    }
    match plain(name) {
        field::TITLE => "Name",
        field::WEBSITE => "Website",
        field::USER => "User name",
        field::PASSWORD => "Password",
        field::NEW_PASSWORD => "New password",
        field::CODE => "One-time code",
        field::TOKEN => "Token",
        field::ENDS => "Ends on",
        field::PRIVATE_KEY => "Private key",
        field::PUBLIC_KEY => "Public key",
        field::SIGNS => "Signs commits",
        field::SHARED => "Shared vault",
        field::FOLDER => "Folder",
        field::NOTE => "Note",
        field::FILE => "File",
        field::TAG => "Tag",
        field::WAS => "Was",
        field::FROM => "From",
        field::ASKS => "Ask",
        field::WAS_IN => "Was in",
        field::APP => "App",
        field::SAVED => "Password",
        _ => name,
    }
}

/// An entry on its way into Doma Keys, from a window, a form in Firefox, an import or a program.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct NewEntry {
    pub kind: Kind,
    pub fields: Vec<(String, Secret)>,
    /// What an import knows of earlier values, each with the time when it stopped to count.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub earlier: Vec<(String, Secret, Timestamp)>,
    /// As an import says it. Otherwise it is now.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub made: Option<Timestamp>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changed: Option<Timestamp>,
}

impl fmt::Debug for NewEntry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let names: Vec<&str> = self.fields.iter().map(|(name, _)| name.as_str()).collect();
        f.debug_struct("NewEntry")
            .field("kind", &self.kind)
            .field("fields", &names)
            .finish_non_exhaustive()
    }
}

impl NewEntry {
    pub fn new(kind: Kind, title: &str) -> NewEntry {
        let new = NewEntry {
            kind,
            fields: Vec::new(),
            earlier: Vec::new(),
            made: None,
            changed: None,
        };
        new.with(field::TITLE, title)
    }

    pub fn login(title: &str, website: &str, user: &str, password: Secret) -> NewEntry {
        NewEntry::new(Kind::Login, title)
            .with(field::WEBSITE, website)
            .with(field::USER, user)
            .with_secret(field::PASSWORD, password)
    }

    /// `from` is how its program finds it again, see [`field::FROM`].
    pub fn token(title: &str, from: &str, server: &str, token: Secret) -> NewEntry {
        NewEntry::new(Kind::Token, title)
            .with(field::FROM, from)
            .with(field::WEBSITE, server)
            .with_secret(field::TOKEN, token)
    }

    /// The file of a private key without a passphrase. The service works out the public half.
    pub fn ssh_key(title: &str, private: Secret) -> NewEntry {
        NewEntry::new(Kind::SshKey, title).with_secret(field::PRIVATE_KEY, private)
    }

    pub fn project(
        title: &str,
        folder: &str,
        values: impl IntoIterator<Item = (String, Secret)>,
    ) -> NewEntry {
        let new = NewEntry::new(Kind::Project, title)
            .with(field::FOLDER, folder)
            .with(field::FROM, &format!("project:{folder}"));
        values.into_iter().fold(new, |new, (name, value)| {
            new.with_secret(&format!("{}{name}", field::VALUE), value)
        })
    }

    pub fn note(title: &str, text: Secret) -> NewEntry {
        NewEntry::new(Kind::Note, title).with_secret(field::NOTE, text)
    }

    /// The file that it was in, so that it can go back there.
    pub fn moved_from(self, file: &str) -> NewEntry {
        self.with(field::WAS_IN, file)
    }

    /// The files that it was in, see [`field::WAS_IN`].
    pub fn was_in(&self) -> impl Iterator<Item = &str> {
        let fields = self.fields.iter();
        let files = fields.filter(|(name, _)| name.starts_with(field::WAS_IN));
        files.map(|(_, file)| file.reveal())
    }

    /// Sets a field unless the value is empty. For one that [isn't secret](is_secret).
    pub fn with(self, name: &str, value: &str) -> NewEntry {
        self.with_secret(name, Secret::new(value))
    }

    pub fn with_secret(mut self, name: &str, value: Secret) -> NewEntry {
        if !value.is_empty() {
            self.fields.retain(|(field, _)| field != name);
            self.fields.push((name.into(), value));
        }
        self
    }

    pub fn get(&self, name: &str) -> Option<&Secret> {
        let mut fields = self.fields.iter();
        fields
            .find(|(field, _)| field == name)
            .map(|(_, value)| value)
    }

    /// The text of a field that isn't secret, or nothing.
    pub fn plain(&self, name: &str) -> &str {
        match self.get(name).filter(|_| !is_secret(&self.kind, name)) {
            Some(value) => value.reveal(),
            None => "",
        }
    }
}

/// A passkey as the field `passkey/…` has it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Passkey {
    /// `github.com`
    pub site: String,
    /// What the site calls the account, in Base64 for addresses. It isn't for people.
    pub user: String,
    /// `sam`
    pub name: String,
    /// The number for ES256 in Base64 for addresses. There is no other kind.
    pub key: Secret,
    pub made: Timestamp,
}

/// A passkey without its key, for a list and for the question of a page which ones there are.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct PasskeyRow {
    /// The name of its field after [`field::PASSKEY`], and what the site calls it.
    pub number: String,
    pub site: String,
    pub name: String,
    /// See [`Passkey::user`].
    pub user: String,
    pub made: Timestamp,
}

/// A line of the list. No secret is in it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Row {
    pub id: Id,
    pub kind: Kind,
    pub title: String,
    /// The column **For**: `sam`, `github.com`, `6 values`.
    #[serde(default)]
    pub about: String,
    #[serde(default)]
    pub user: String,
    /// See [`field::FROM`].
    #[serde(default)]
    pub from: String,
    /// Addresses, or only names of servers.
    #[serde(default)]
    pub websites: Vec<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub folder: String,
    #[serde(default)]
    pub has_code: bool,
    /// Not so for a login that only has a passkey.
    #[serde(default)]
    pub has_password: bool,
    #[serde(default)]
    pub passkeys: Vec<PasskeyRow>,
    /// The line for a server. No secret, so the SSH agent can name its keys also while it is locked.
    #[serde(default)]
    pub public_key: String,
    /// The names of the values of a project.
    #[serde(default)]
    pub values: Vec<String>,
    pub made: Timestamp,
    pub changed: Timestamp,
    /// The day of [`field::ENDS`].
    #[serde(default)]
    pub ends: Option<jiff::civil::Date>,
    /// On this computer. The other one has uses of its own.
    #[serde(default)]
    pub used: Option<Used>,
    /// Since when. It can come back for 30 days.
    #[serde(default)]
    pub deleted: Option<Timestamp>,
    /// Nothing offers a permission for a while.
    #[serde(default)]
    pub asks_always: bool,
    /// Git signs commits with this SSH key, see [`field::SIGNS`].
    #[serde(default)]
    pub signs: bool,
    /// See [`field::SHARED`]. Text of strangers.
    #[serde(default)]
    pub shared: String,
    /// See [`Row::is_put_away`]. The service knows it from what the entry has in common with its item.
    #[serde(default)]
    pub put_away: bool,
    /// The vault at 1Password in which the same item is, by its name, which can be from a stranger. Empty if it isn't there, or not any more.
    #[serde(default)]
    pub vault: String,
    /// Only what was on this computer. Whoever has the entry knows that.
    #[serde(default)]
    pub was_in: Vec<crate::WasIn>,
}

impl Row {
    /// The line for these fields. The service and the made-up one share it, so both show the same. When it was changed, used and deleted
    /// comes from whoever has the entry. `get` gives the value of a field, also of a secret one, and none of those gets in here.
    pub fn of<'a>(
        id: Id,
        kind: &Kind,
        names: &[&str],
        get: impl Fn(&str) -> Option<&'a str>,
        made: Timestamp,
    ) -> Row {
        let plain = |name: &str| match is_secret(kind, name) {
            true => String::new(),
            false => get(name).unwrap_or_default().to_owned(),
        };
        // `website`, and then `website 2`, `website 10`.
        let all_of = |start: &str| {
            let number = |name: &str| match name.strip_prefix(start)? {
                "" => Some(1),
                rest => rest.strip_prefix(' ')?.parse::<u32>().ok(),
            };
            let found = names
                .iter()
                .filter_map(|name| Some((number(name)?, plain(name))));
            let mut found: Vec<(u32, String)> = found.collect();
            found.sort();
            let texts = found.into_iter().map(|(_, text)| text);
            texts
                .filter(|text| !text.is_empty())
                .collect::<Vec<String>>()
        };
        let after = |start: &'static str| {
            names
                .iter()
                .filter_map(move |name| name.strip_prefix(start))
        };
        let passkey = |number: &str| {
            let passkey: Passkey =
                serde_json::from_str(get(&format!("{}{number}", field::PASSKEY))?).ok()?;
            Some(PasskeyRow {
                number: number.into(),
                site: passkey.site,
                name: passkey.name,
                user: passkey.user,
                made: passkey.made,
            })
        };
        let values: Vec<String> = after(field::VALUE).map(Into::into).collect();
        let websites = all_of(field::WEBSITE);
        let user = plain(field::USER);
        let server = websites
            .first()
            .map(|site| host(site).to_owned())
            .unwrap_or_default();
        Row {
            id,
            kind: kind.clone(),
            title: plain(field::TITLE),
            about: match (kind, user.is_empty()) {
                (Kind::Project, _) => crate::uses::plural(values.len(), "value"),
                (Kind::SshKey, false) => format!("{user}@{server}"),
                (Kind::Login, false) => user.clone(),
                (Kind::App, _) => plain(field::APP),
                _ => server,
            },
            user,
            from: plain(field::FROM),
            websites,
            tags: all_of(field::TAG),
            folder: plain(field::FOLDER),
            has_code: get(field::CODE).is_some(),
            has_password: get(field::PASSWORD).is_some(),
            passkeys: after(field::PASSKEY).filter_map(passkey).collect(),
            public_key: plain(field::PUBLIC_KEY),
            values,
            made,
            changed: made,
            ends: plain(field::ENDS).parse().ok(),
            used: None,
            deleted: None,
            asks_always: plain(field::ASKS) == "always",
            signs: *kind == Kind::SshKey && plain(field::SIGNS) == "yes",
            shared: plain(field::SHARED),
            put_away: false,
            vault: String::new(),
            was_in: Vec::new(),
        }
    }

    /// For a question about something that isn't in yet. Its number belongs to nothing.
    pub fn of_new(entry: &NewEntry) -> Row {
        let names: Vec<&str> = entry.fields.iter().map(|(name, _)| name.as_str()).collect();
        let get = |name: &str| entry.get(name).map(Secret::reveal);
        Row::of(
            Id("0".repeat(32)),
            &entry.kind,
            &names,
            get,
            Timestamp::now(),
        )
    }

    /// Where this key belongs, for a question: `crates.io`, `ghcr.io`. From the entry, and never from whoever asks.
    pub fn server(&self) -> &str {
        let website = self.websites.first().map(|site| host(site));
        website.unwrap_or_else(|| host(self.from.split_once(':').map_or("", |(_, rest)| rest)))
    }

    /// Whether it belongs to the server that a program names.
    pub fn is_for(&self, server: &str) -> bool {
        let from = self.from.split_once(':').map_or("", |(_, rest)| rest);
        let mut own = self.websites.iter().map(String::as_str).chain([from]);
        !host(server).is_empty() && own.any(|own| host(own).eq_ignore_ascii_case(host(server)))
    }

    /// It is in the archive of 1Password. The window has it, and Firefox doesn't offer it.
    pub fn is_put_away(&self) -> bool {
        let tag = crate::one_password::ARCHIVED;
        self.put_away || self.tags.iter().any(|own| own == tag)
    }

    /// For a registry such as crates.io. Such a token publishes, and does nothing else.
    pub fn is_for_a_registry(&self) -> bool {
        self.from.starts_with("cargo:")
    }
}

/// `github.com`, from `https://sam@github.com/login`. A port stays, because another one is another site.
pub fn host(address: &str) -> &str {
    let rest = address.split_once("://").map_or(address, |(_, rest)| rest);
    // What opens an address takes a backslash for a slash.
    let end = rest.find(['/', '\\', '?', '#']).unwrap_or(rest.len());
    let rest = &rest[..end];
    rest.rsplit_once('@').map_or(rest, |(_, host)| host)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Used {
    pub at: Timestamp,
    /// The column **By**: `Claude Code in shop`, `Firefox`, `You`.
    pub by: String,
}

/// Everything about one entry but its secrets. A field that was taken away is there, too, with its [earlier values](Field::earlier).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Details {
    pub row: Row,
    pub fields: Vec<Field>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Field {
    pub name: String,
    /// `None` if it [is secret](is_secret). Then [`crate::Request::Show`] brings it.
    #[serde(default)]
    pub value: Option<String>,
    pub since: Timestamp,
    /// The computer on which it was set.
    #[serde(default)]
    pub on: String,
    /// Somebody has taken it away at this time.
    #[serde(default)]
    pub is_gone: bool,
    /// The earlier values, the newest first.
    #[serde(default)]
    pub earlier: Vec<Earlier>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Earlier {
    /// Names this value for [`crate::Request::Show`].
    pub since: Timestamp,
    #[serde(default)]
    pub on: String,
    /// It wasn't there at that time.
    #[serde(default)]
    pub is_gone: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_nobody_knows_is_secret() {
        for name in [
            "password",
            "code",
            "token",
            "private-key",
            "passkey/x",
            "env/PORT",
            "file",
            "saved",
            "hidden/Pin",
            "hologram",
        ] {
            assert!(is_secret(&Kind::Login, name), "{name}");
        }
        for name in [
            "title",
            "website",
            "website 2",
            "user",
            "tag 14",
            "public-key",
            "more/Town",
            "note",
        ] {
            assert!(!is_secret(&Kind::Login, name), "{name}");
        }
        assert!(is_secret(&Kind::Note, "note"));
        assert!(is_secret(&Kind::Login, "website two"));
        assert_eq!(label("env/DATABASE_URL"), "DATABASE_URL");
        assert_eq!(label("website 2"), "Website");
    }

    #[test]
    fn a_number_is_nothing_but_a_number() {
        let good = "0123456789abcdef0123456789abcdef";
        assert_eq!(Id::parse(good).unwrap().as_str(), good);
        for wrong in ["", "../../etc/passwd", &good[1..], &good.to_uppercase()] {
            assert!(
                serde_json::from_value::<Id>(wrong.into()).is_err(),
                "{wrong}"
            );
        }
    }

    #[test]
    fn a_newer_kind_survives() {
        let kind: Kind = serde_json::from_str("\"hologram\"").unwrap();
        assert_eq!(kind, Kind::Other("hologram".into()));
        assert_eq!(serde_json::to_string(&kind).unwrap(), "\"hologram\"");
        for kind in KINDS.into_iter().chain([Kind::App]) {
            assert_eq!(Kind::parse(kind.as_str()), kind);
        }
    }

    #[test]
    fn a_key_belongs_to_the_server_of_its_entry() {
        let token = NewEntry::token(
            "ghcr",
            "docker:ghcr.io",
            "https://ghcr.io/v2",
            Secret::new("x"),
        );
        let row = Row::of_new(&token);
        assert_eq!((row.server(), row.about.as_str()), ("ghcr.io", "ghcr.io"));
        assert!(row.is_for("https://GHCR.io") && !row.is_for("localhost") && !row.is_for(""));
        assert_eq!(host("https://sam:x@a.example:8443/b@c?d"), "a.example:8443");
        assert_eq!(host("10.0.0.4"), "10.0.0.4");
        // Browsers, `curl` and Cargo take this sign for a slash.
        assert_eq!(host("https://evil.example\\@a.example/"), "evil.example");
        let one = [("PORT".to_owned(), Secret::new("1"))];
        assert_eq!(
            Row::of_new(&NewEntry::project("a", "/a", one)).about,
            "1 value"
        );
        let login = |password: &str| {
            Row::of_new(&NewEntry::login(
                "a",
                "https://a.example",
                "sam",
                Secret::new(password),
            ))
        };
        assert!(login("x").has_password && !login("").has_password);
    }

    #[test]
    fn a_new_entry_shows_only_names() {
        let new = NewEntry::login("npm", "https://npmjs.com", "sam", Secret::new("hunter2"));
        let text = format!("{new:?}");
        assert!(
            text.contains("password") && !text.contains("hunter2"),
            "{text}"
        );
        assert_eq!((new.plain("user"), new.plain("password")), ("sam", ""));
    }
}
