//! Who an app is, for the passwords that apps save. **It has to be the same name after an update, from the Start menu and in a terminal,**
//! or an app has to ask for its own password. A path in the Nix store is another one after each update, so it is never a part of this.
//!
//! It is no wall. Every program of the owner can start Chromium itself, call itself like that, or hear on the session bus what Chromium
//! gets.

use crate::entry::{Details, field};
use crate::{Kind, Secret};
use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use doma_guard::Who;
use jiff::{SignedDuration, Timestamp};
use std::collections::BTreeMap;
use zeroize::Zeroizing;

/// The field [`field::FROM`] of what oo7 had. Its time is the one at which it came here.
pub const FROM_OO7: &str = "oo7";
/// So long after it came, what oo7 had goes to the app whose name fits.
pub const FITS: SignedDuration = SignedDuration::from_hours(30 * 24);

/// They hand on what they get to whoever has started them.
const FOR_OTHERS: [&str; 5] = [
    "secret-tool",
    "git-credential-libsecret",
    "busctl",
    "gdbus",
    "dbus-send",
];
/// Many apps run in them, and their own name says nothing.
const RUNNERS: [&str; 10] = [
    "electron", "python", "node", "java", "mono", "dotnet", "wine", "bun", "deno", "gjs",
];

/// Whether an app may have an entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum May {
    /// It has saved it itself.
    Own,
    /// oo7 had it, and the name fits. From now on it is the app's own.
    Fits,
    /// Only if the owner says so.
    Ask,
}

/// The name under which something is saved.
///
/// 1. A real part of Doma: `doma-mail`. Nobody else gets a name like that.
/// 2. The name of the program or of the script, as the guard has it. For Electron that is the folder of the app.
/// 3. If that says nothing, the ID of the app from its group, which the session manager makes: `app-doma-org.signal.Signal-4123.scope`.
///
/// The ID doesn't come first, because in a terminal there is none, and because `gh` in the terminal of an editor isn't the editor.
pub fn name(who: &Who) -> String {
    if !who.part.is_empty() {
        return who.part.clone();
    }
    let first = who.programs.first();
    let own = first.map(|program| program.name.to_lowercase());
    let own = own.unwrap_or_default();
    if own.starts_with("doma") || own.contains(':') {
        return format!("a program named {own}");
    }
    if hands_on(&own) && !first.is_some_and(|program| program.typed) {
        return format!("{own} for {}", who.by.name.to_lowercase());
    }
    match of_group(&who.unit) {
        Some(id) if own.is_empty() || is_runner(&own) => id.to_lowercase(),
        _ => own,
    }
}

/// The name for an app in a room, which gets one key of its own. No program can have a name like that. `Chat` and `chat` have two rooms, so they
/// have two keys as well.
pub fn of_room(app: &str) -> String {
    format!("room:{app}")
}

fn hands_on(name: &str) -> bool {
    FOR_OTHERS.contains(&name)
}

/// `python3.13` is one, too.
fn is_runner(name: &str) -> bool {
    let is_version = |rest: &str| rest.chars().all(|c| c.is_ascii_digit() || c == '.');
    let mut runners = RUNNERS.iter();
    runners.any(|runner| name.strip_prefix(runner).is_some_and(is_version))
}

/// `firefox`, from `app-doma-firefox-4123.scope`.
fn of_group(unit: &str) -> Option<&str> {
    let name = unit.strip_prefix("app-doma-")?.strip_suffix(".scope")?;
    let (name, number) = name.rsplit_once('-')?;
    let is_number = !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit());
    (is_number && !name.is_empty()).then_some(name)
}

/// What a sentence calls an app that has saved something: `Signal` for `org.signal.signal`. `label` is what the app calls the entry, such
/// as *Chromium Safe Storage*. It only says how the name is written, and never which one it is.
pub fn people(name: &str, label: &str) -> String {
    let name = name.strip_prefix("room:").unwrap_or(name);
    if let Some(own) = name.strip_prefix("doma-") {
        let mut letters = own.chars();
        let first = letters.next().map(|first| first.to_ascii_uppercase());
        return first.into_iter().chain(letters).collect();
    }
    let last = match name.split('.').count() > 2 && !name.contains(' ') {
        true => name.rsplit('.').next().unwrap_or(name),
        false => name,
    };
    let mut written = label.split(|c: char| !c.is_alphanumeric()).rev();
    // The last one, because of `org.signal.Signal`.
    let written = written.find(|word| word.to_lowercase() == last);
    written.unwrap_or(last).to_owned()
}

/// Whose this is: the app that has saved it. For what came from oo7, what the entry says about itself, and nothing if it says nothing.
pub fn of(entry: &Details) -> String {
    let mut fields = entry.fields.iter();
    let owner = fields.find(|field| field.name == field::APP);
    let owner = owner.and_then(|field| field.value.clone());
    owner.filter(|owner| !owner.is_empty()).unwrap_or_else(|| {
        let attributes = attributes(entry);
        said(&attributes).map_or_else(String::new, |said| match said.starts_with("doma-") {
            true => said.to_owned(),
            false => words(said).next().unwrap_or_default(),
        })
    })
}

/// What somebody sees who clicks on **Show**. An app may save any bytes, so [`field::SAVED`] is Base64.
pub(crate) fn shown(name: &str, value: Secret) -> Secret {
    if name != field::SAVED {
        return value;
    }
    let bytes = BASE64_STANDARD.decode(value.reveal()).map(Zeroizing::new);
    let Ok(bytes) = bytes else {
        return value;
    };
    match str::from_utf8(&bytes) {
        Ok(text) => Secret::new(text),
        Err(_) => Secret::new(format!("{} bytes that aren't text", bytes.len())),
    }
}

/// The other way round, for what somebody has typed in the window.
pub(crate) fn typed(name: &str, value: Secret) -> Secret {
    match name == field::SAVED {
        true => Secret::new(BASE64_STANDARD.encode(value.reveal())),
        false => value,
    }
}

/// How the service and the desk name a file of oo7: SHA-256.
pub fn checksum(file: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let sum = Sha256::digest(file);
    sum.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// The attribute in which an app has said its name. With some libraries, that of the library comes first, and nobody wants to read *rust wants
/// to have the passwords of Python*.
fn said(attributes: &BTreeMap<String, String>) -> Option<&str> {
    const LIBRARIES: [&str; 3] = ["rust-keyring", "Python keyring library", QT];
    const QT: &str = "org.qt.keychain";
    let get = |name: &str| attributes.get(name).map(String::as_str);
    let names = match get("xdg:schema") {
        // Everywhere else that is a server.
        Some(QT) => &["server"][..],
        _ => &["application", "app_id", "service", "xdg:schema"],
    };
    let mut said = names.iter().filter_map(|name| get(name));
    said.find(|said| !LIBRARIES.contains(said))
}

/// Decides it for one entry of [`crate::Core::apps`]. **What nobody has saved here belongs to nobody,** and a program without a name has
/// saved nothing.
pub fn may(who: &Who, entry: &Details, now: Timestamp) -> May {
    let get = |name: &str| entry.fields.iter().find(|field| field.name == name);
    let plain = |name: &str| get(name).and_then(|field| field.value.as_deref());
    debug_assert_eq!(entry.row.kind, Kind::App);
    let owner = plain(field::APP).unwrap_or_default();
    if !owner.is_empty() {
        return match owner == name(who) {
            true => May::Own,
            false => May::Ask,
        };
    }
    let from = get(field::FROM).filter(|from| from.value.as_deref() == Some(FROM_OO7));
    let is_new = from.is_some_and(|from| now.duration_since(from.since) < FITS);
    let attributes = attributes(entry);
    match is_new && fits(who, &attributes) {
        true => May::Fits,
        false => May::Ask,
    }
}

/// What an app wants to have back with its password, and finds it by.
pub fn attributes(entry: &Details) -> BTreeMap<String, String> {
    let mut fields = entry.fields.iter();
    let text = fields.find(|field| field.name == field::ATTRIBUTES);
    let text = text.and_then(|field| field.value.as_deref());
    text.and_then(|text| serde_json::from_str(text).ok())
        .unwrap_or_default()
}

/// Whether what oo7 had saved with these attributes was made by this app. Nobody has written down who made it, so only a name that fits gets
/// it without a question. Everybody else asks. What belongs to a part of Doma goes only to the real one.
pub fn fits(who: &Who, attributes: &BTreeMap<String, String>) -> bool {
    let Some(said) = said(attributes) else {
        return false;
    };
    if said.starts_with("doma-") || said.starts_with("os.doma") {
        return who.part == said;
    }
    let name = name(who);
    // `secret-tool for Claude Code` would fit what `Code` has saved.
    if name.contains(' ') {
        return false;
    }
    let own: Vec<String> = words(&name).collect();
    let is_id = said.split('.').count() > 2 && !said.contains([' ', ':', '/']);
    // `org.git.Password` has the name somewhere in it, and all others begin with it: `Signal Safe Storage`, `gh:github.com`,
    // `chrome_libsecret_os_crypt_password_v2`.
    let fitting = words(said).filter(|word| own.contains(word)).count();
    match is_id {
        true => fitting > 0,
        false => words(said).next().is_some_and(|first| own.contains(&first)),
    }
}

/// The words that say something. Half of all IDs begin with `org`, and that is no reason to give one app the password of another.
fn words(text: &str) -> impl Iterator<Item = String> {
    const NOTHING: [&str; 26] = [
        "org",
        "com",
        "net",
        "io",
        "de",
        "dev",
        "app",
        "apps",
        "www",
        "github",
        "gitlab",
        "freedesktop",
        "gnome",
        "kde",
        "desktop",
        "secret",
        "secrets",
        "generic",
        "password",
        "passwords",
        "network",
        "client",
        "service",
        "storage",
        "keyring",
        "the",
    ];
    let parts = text.split(|c: char| !c.is_alphanumeric());
    let parts = parts.map(str::to_lowercase);
    parts.filter(|word| word.len() > 1 && !NOTHING.contains(&word.as_str()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Core;
    use crate::NewEntry;
    use crate::fake::Fake;
    use doma_guard::{By, Program};

    fn who(name: &str, unit: &str) -> Who {
        let program = Program {
            name: name.into(),
            ..Program::default()
        };
        Who {
            unit: unit.into(),
            programs: vec![program],
            ..Who::default()
        }
    }

    fn part(name: &str) -> Who {
        Who {
            part: name.into(),
            ..who(name, "app-doma-mail-7.scope")
        }
    }

    #[test]
    fn an_app_has_one_name_wherever_it_was_started() {
        let chromium = who("chromium", "app-doma-chromium\\x2dbrowser-4123.scope");
        assert_eq!(name(&chromium), "chromium");
        assert_eq!(name(&who("chromium", "session-2.scope")), "chromium");
        // `gh` in the terminal of an editor.
        assert_eq!(name(&who("gh", "app-doma-codium-77.scope")), "gh");
        for runner in ["electron", "python3.13", "java", ""] {
            let signal = who(runner, "app-doma-org.signal.Signal-77.scope");
            assert_eq!(name(&signal), "org.signal.signal", "{runner}");
        }
        assert_eq!(name(&who("javac", "app-doma-ide-7.scope")), "javac");
        assert_eq!(name(&who("electron", "session-2.scope")), "electron");
        assert_eq!(name(&who("java", "app-doma-a-b.scope")), "java");
        assert_eq!(name(&Who::default()), "");
    }

    #[test]
    fn nobody_but_doma_is_called_like_doma() {
        assert_eq!(name(&part("doma-mail")), "doma-mail");
        assert_ne!(of_room("Chat"), of_room("chat"));
        for wrong in ["doma-mail", "room:org.signal.signal"] {
            let false_one = name(&who(wrong, "app-doma-mail-7.scope"));
            assert_eq!(false_one, format!("a program named {wrong}"));
        }
    }

    #[test]
    fn a_tool_that_hands_on_speaks_for_whoever_has_started_it() {
        let mut tool = who("secret-tool", "");
        tool.by = By {
            name: "Claude Code".into(),
            ..By::default()
        };
        assert_eq!(name(&tool), "secret-tool for claude code");
        let code = BTreeMap::from([("application".into(), "Code".into())]);
        assert!(!fits(&tool, &code));
        tool.programs[0].typed = true;
        assert_eq!(name(&tool), "secret-tool");
    }

    #[test]
    fn people_read_a_name_and_no_id() {
        for (name, label, read) in [
            ("doma-mail", "Mail for sam@example.org", "Mail"),
            ("org.signal.signal", "Signal Safe Storage", "Signal"),
            ("room:org.signal.Signal", "org.signal.Signal", "Signal"),
            ("chromium", "Chromium Safe Storage", "Chromium"),
            ("chromium", "The key of Mail", "chromium"),
            ("signal-desktop", "Signal Safe Storage", "signal-desktop"),
            ("gh", "Password for '' on 'gh:github.com'", "gh"),
            ("", "", ""),
        ] {
            assert_eq!(people(name, label), read, "{name}");
        }
    }

    #[test]
    fn somebody_who_looks_at_a_password_reads_what_the_app_has_saved() {
        let see = |name: &str, value: &str| shown(name, Secret::new(value)).reveal().to_owned();
        assert_eq!(see(field::SAVED, "c2VzYW1l"), "sesame");
        assert_eq!(see(field::SAVED, "//4="), "2 bytes that aren't text");
        assert_eq!(see(field::SAVED, "made-up one"), "made-up one");
        assert_eq!(see(field::PASSWORD, "c2VzYW1l"), "c2VzYW1l");
        let written = typed(field::SAVED, Secret::new("sesame"));
        assert_eq!(shown(field::SAVED, written).reveal(), "sesame");
    }

    #[test]
    fn only_the_app_itself_gets_what_oo7_had() {
        let said = |name: &str, value: &str| BTreeMap::from([(name.to_owned(), value.to_owned())]);
        let chromium = said("application", "chromium");
        assert!(fits(&who("chromium", ""), &chromium));
        assert!(!fits(&who("curl", ""), &chromium));
        assert!(!fits(&who("python3", ""), &chromium));
        let signal = who("signal-desktop", "app-doma-signal-desktop-9.scope");
        assert!(fits(&signal, &said("application", "Signal")));
        assert!(fits(&who("gh", ""), &said("service", "gh:github.com")));
        assert!(!fits(&who("gh", ""), &said("account", "gh")));
        let git = said("xdg:schema", "org.git.Password");
        assert!(fits(&who("git", ""), &git));
        // Both begin with `org`, and both have a password.
        let other = who("electron", "app-doma-org.signal.Password-9.scope");
        assert!(!fits(&other, &git));
        assert!(!fits(&Who::default(), &git));
        // Libraries that say their own name.
        for (library, app, program) in [
            ("rust-keyring", "Codex Auth", "codex"),
            ("Python keyring library", "poetry-repository-x", "poetry"),
        ] {
            let mut said = said("application", library);
            said.insert("service".into(), app.into());
            assert!(fits(&who(program, ""), &said), "{app}");
            assert!(!fits(&who("rust", ""), &said) && !fits(&who("python", ""), &said));
        }
        let mut cloud = said("xdg:schema", "org.qt.keychain");
        cloud.insert("server".into(), "Nextcloud".into());
        assert!(fits(&who("nextcloud", ""), &cloud) && !fits(&who("qt", ""), &cloud));
        let mail = said("server", "imap.example.org");
        assert!(!fits(&who("imap", ""), &mail), "that isn't an app");
        // A program that only calls itself like that isn't Mail.
        let mail = said("application", "doma-mail");
        assert!(!fits(&who("doma-mail", "app-doma-mail-1.scope"), &mail));
        assert!(fits(&part("doma-mail"), &mail));
    }

    #[test]
    fn what_nobody_has_saved_here_goes_to_the_name_that_fits_and_only_for_a_month() {
        let entry = |app: &str| {
            let fake = Fake::new();
            fake.add(
                NewEntry::new(Kind::App, "Chromium Safe Storage")
                    .with(field::APP, app)
                    .with(field::FROM, FROM_OO7)
                    .with(field::ATTRIBUTES, "{\"application\":\"chromium\"}")
                    .with_secret(field::SAVED, Secret::new("bWFkZS11cA==")),
            );
            fake.apps().unwrap().remove(0)
        };
        let (chromium, curl) = (who("chromium", ""), who("curl", ""));
        let now = Timestamp::now();
        let later = now + SignedDuration::from_hours(31 * 24);
        let old = entry("");
        assert_eq!(attributes(&old)["application"], "chromium");
        assert_eq!(
            (of(&old).as_str(), of(&entry("x")).as_str()),
            ("chromium", "x")
        );
        assert_eq!(may(&chromium, &old, now), May::Fits);
        assert_eq!(may(&chromium, &old, later), May::Ask);
        assert_eq!(may(&curl, &old, now), May::Ask);
        assert_eq!(may(&Who::default(), &old, now), May::Ask);
        let own = entry("chromium");
        assert_eq!(may(&chromium, &own, later), May::Own);
        assert_eq!(may(&curl, &own, now), May::Ask);
    }
}
