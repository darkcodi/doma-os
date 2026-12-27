//! One line of the journal.

use crate::known::HARMLESS;
use jiff::{Timestamp, ZonedDateTime, tz::TimeZone};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// How bad it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    Error,
    Warning,
    Info,
}

impl Kind {
    pub const ALL: [Kind; 3] = [Kind::Error, Kind::Warning, Kind::Info];

    pub fn word(self) -> &'static str {
        match self {
            Kind::Error => "Error",
            Kind::Warning => "Warning",
            Kind::Info => "Information",
        }
    }

    /// The name of its icon.
    pub fn icon(self) -> &'static str {
        match self {
            Kind::Error => "error",
            Kind::Warning => "warning",
            Kind::Info => "info",
        }
    }

    /// From the eight levels of syslog. Whoever names none has written plain text, and the journal counts that as 6.
    fn of(priority: Option<&str>) -> Kind {
        match priority {
            Some("0" | "1" | "2" | "3") => Kind::Error,
            Some("4") => Kind::Warning,
            _ => Kind::Info,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Log {
    Apps,
    Doma,
    Security,
    System,
}

impl Log {
    pub const ALL: [Log; 4] = [Log::Apps, Log::Doma, Log::Security, Log::System];

    pub fn word(self) -> &'static str {
        match self {
            Log::Apps => "Apps",
            Log::Doma => "Doma",
            Log::Security => "Security",
            Log::System => "System",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    /// In microseconds since 1970.
    pub at: i64,
    pub kind: Kind,
    /// What the kernel called it, if it is one of the [`HARMLESS`] lines.
    pub said: Option<Kind>,
    pub log: Log,
    /// The program that has written it.
    pub source: String,
    pub text: String,
}

impl Line {
    pub fn when(&self, zone: &TimeZone) -> ZonedDateTime {
        let at = Timestamp::from_microsecond(self.at).unwrap_or(Timestamp::UNIX_EPOCH);
        at.to_zoned_datetime(zone.clone())
    }

    /// Whether it says the same as another one, at another time.
    pub fn repeats(&self, other: &Line) -> bool {
        (self.kind, self.log) == (other.kind, other.log)
            && self.source == other.source
            && self.text == other.text
    }
}

/// The fields that [`read`] needs. The journal has dozens, and those of a crash hold the whole environment of the app, with
/// whatever secret is in there.
pub const FIELDS: &str = "MESSAGE,PRIORITY,SYSLOG_IDENTIFIER,SYSLOG_FACILITY,SESSION_ID,COREDUMP_UID,\
    COREDUMP_COMM,_COMM,_EXE,_TRANSPORT,_SYSTEMD_UNIT,_UID";

/// A line as `journalctl --output=json` writes it, and its place in the journal.
pub fn read(json: &[u8]) -> Option<(Line, String)> {
    let entry: Value = serde_json::from_slice(json).ok()?;
    let field = |name: &str| match &entry[name] {
        Value::String(text) => Some(text.clone()),
        // What isn't plain text comes as numbers, one for each byte.
        Value::Array(bytes) if bytes.iter().all(Value::is_u64) => {
            let bytes = bytes.iter().filter_map(Value::as_u64);
            let bytes: Vec<u8> = bytes.map(|byte| byte as u8).collect();
            Some(String::from_utf8_lossy(&bytes).into_owned())
        }
        // A program may name a field several times. The first one counts.
        Value::Array(several) => several.first()?.as_str().map(str::to_owned),
        _ => None,
    };
    let source = field("SYSLOG_IDENTIFIER").or_else(|| field("_COMM"));
    let source = harmless(&source.unwrap_or_else(|| "unknown".into()));
    let text = match field("MESSAGE") {
        Some(text) => harmless(&text),
        None if entry.get("MESSAGE").is_some() => "This line is too long to be shown.".into(),
        None => String::new(),
    };
    let said = Kind::of(field("PRIORITY").as_deref());
    let is_known = said != Kind::Info
        && field("_TRANSPORT").as_deref() == Some("kernel")
        && HARMLESS.iter().any(|known| text.contains(known));
    let line = Line {
        at: field("__REALTIME_TIMESTAMP")?.parse().ok()?,
        kind: if is_known { Kind::Info } else { said },
        said: is_known.then_some(said),
        log: log_of(&field),
        source,
        text,
    };
    Some((line, field("__CURSOR")?))
}

/// The first number of an account that belongs to a person.
const PEOPLE: std::ops::Range<u32> = 1000..60_000;

/// Which log a line belongs to. Only fields decide that, and no words in the text. Those that begin with `_` come from the
/// journal itself, so an app can't write itself into the log of the system.
fn log_of(field: &dyn Fn(&str) -> Option<String>) -> Log {
    let number = |name: &str| field(name).and_then(|text| text.parse::<u32>().ok());
    let of_person = |name: &str| number(name).is_some_and(|uid| PEOPLE.contains(&uid));
    let (is_app, transport) = (of_person("_UID"), field("_TRANSPORT"));
    // Nix hides a program behind a script with its name.
    let is_ours = |path: &str| {
        let name = path.rsplit('/').next().unwrap_or_default();
        name.trim_start_matches('.').starts_with("doma-")
    };
    // Whoever signs in can call a program of their own like that, but not put it among those of the system.
    let is_doma = match field("_EXE") {
        Some(path) if is_app => path.starts_with("/nix/store/") && is_ours(&path),
        Some(path) if is_ours(&path) => true,
        _ if is_app => false,
        _ => ["_COMM", "_SYSTEMD_UNIT", "COREDUMP_COMM"]
            .iter()
            .any(|name| field(name).is_some_and(|name| is_ours(&name))),
    };

    // Signing in, passwords and rights: the facilities `auth` and `authpriv` of syslog, and what the kernel watches.
    let mut is_security = matches!(number("SYSLOG_FACILITY"), Some(4 | 10));
    if field("_SYSTEMD_UNIT").as_deref() == Some("systemd-logind.service") {
        // It writes everything there, also that somebody has closed the lid.
        is_security &= field("SESSION_ID").is_some();
    }
    // An app can name any facility it likes.
    is_security &= !is_app || is_doma;
    if is_security || transport.as_deref() == Some("audit") {
        return Log::Security;
    }
    if is_doma {
        return Log::Doma;
    }
    // systemd writes down that an app has crashed.
    if is_app || of_person("COREDUMP_UID") {
        return Log::Apps;
    }
    Log::System
}

/// As many bytes of a line as are shown.
const MOST: usize = 4096;

/// One line of plain text, whatever a program has written: nothing in it can move the cursor, turn the direction of writing
/// or hide something, and it isn't endless.
pub fn harmless(text: &str) -> String {
    let mut plain = String::with_capacity(text.len().min(MOST));
    let mut letters = text.trim_end().chars().peekable();
    while let Some(letter) = letters.next() {
        if plain.len() >= MOST {
            plain.push('…');
            break;
        }
        match letter {
            // The colors of a terminal: ESC [ numbers letter.
            '\u{1b}' if letters.peek() == Some(&'[') => {
                letters.next();
                while letters.next_if(|c| !('@'..='~').contains(c)).is_some() {}
                letters.next();
            }
            '\n' | '\t' => plain.push(' '),
            '\r' => {}
            c if c.is_control() => plain.push('\u{fffd}'),
            '\u{ad}'
            | '\u{61c}'
            | '\u{200b}'..='\u{200f}'
            | '\u{2028}'..='\u{202e}'
            | '\u{2060}'..='\u{206f}'
            | '\u{feff}'
            | '\u{e0000}'..='\u{e007f}' => {}
            c => plain.push(c),
        }
    }
    plain
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A line as `journalctl` writes it, with other names and numbers in it.
    fn read(fields: &str) -> Line {
        let json = format!(
            r#"{{"__REALTIME_TIMESTAMP":"1766000000000000","__CURSOR":"s=1;i=2","MESSAGE":"x",{fields}}}"#
        );
        super::read(json.as_bytes()).expect("a line").0
    }

    #[test]
    fn fields_decide_which_log_a_line_belongs_to() {
        let log = |fields: &str| read(fields).log;
        let cases = [
            (
                Log::System,
                r#""_TRANSPORT":"kernel","SYSLOG_FACILITY":"0","SYSLOG_IDENTIFIER":"kernel""#,
            ),
            (
                Log::System,
                r#""_COMM":"NetworkManager","_UID":"0","SYSLOG_FACILITY":"3","_SYSTEMD_UNIT":"NetworkManager.service""#,
            ),
            (
                Log::Security,
                r#""_TRANSPORT":"audit","SYSLOG_IDENTIFIER":"audit""#,
            ),
            (
                Log::Security,
                r#""_COMM":"greetd","_UID":"0","SYSLOG_FACILITY":"10""#,
            ),
            (
                Log::Security,
                r#""_COMM":"sudo","_UID":"0","SYSLOG_FACILITY":"10","_SYSTEMD_UNIT":"session-2.scope""#,
            ),
            (
                Log::Security,
                r#""_COMM":"systemd-logind","_UID":"0","SYSLOG_FACILITY":"4","_SYSTEMD_UNIT":"systemd-logind.service","SESSION_ID":"2""#,
            ),
            // The lid is closed.
            (
                Log::System,
                r#""_COMM":"systemd-logind","_UID":"0","SYSLOG_FACILITY":"4","_SYSTEMD_UNIT":"systemd-logind.service""#,
            ),
            (
                Log::Apps,
                r#""_COMM":"firefox","_UID":"1000","SYSLOG_IDENTIFIER":"firefox""#,
            ),
            (
                Log::Apps,
                r#""_COMM":"systemd-coredum","_UID":"0","COREDUMP_UID":"1000","COREDUMP_COMM":"firefox""#,
            ),
            (
                Log::Doma,
                r#""_COMM":"systemd-coredum","_UID":"0","COREDUMP_UID":"1000","COREDUMP_COMM":"doma-explorer""#,
            ),
            (
                Log::Doma,
                r#""_COMM":"doma-explorer","_UID":"1000","_EXE":"/nix/store/0-doma-explorer/bin/doma-explorer""#,
            ),
            (
                Log::Doma,
                r#""_COMM":"doma-folder-hel","_UID":"0","_EXE":"/nix/store/0-doma/bin/.doma-folder-helper-wrapped""#,
            ),
            (
                Log::Doma,
                r#""_COMM":"bash","_UID":"0","_EXE":"/nix/store/0-bash/bin/bash","_SYSTEMD_UNIT":"doma-root-reset.service""#,
            ),
            // A wrong password on the lock screen, which runs as the person who has locked.
            (
                Log::Security,
                r#""_COMM":"doma-lock","_UID":"1000","SYSLOG_FACILITY":"10","_EXE":"/nix/store/0-doma-lock/bin/doma-lock""#,
            ),
            // An app that says it is something else.
            (
                Log::Apps,
                r#""_COMM":"doma-lock","_UID":"1000","SYSLOG_FACILITY":"10","_EXE":"/home/amber/doma-lock","SYSLOG_IDENTIFIER":"kernel""#,
            ),
            (
                Log::Apps,
                r#""_COMM":"evil","_UID":"1000","COREDUMP_COMM":"doma-explorer","SESSION_ID":"2""#,
            ),
        ];
        for (expected, fields) in cases {
            assert_eq!(log(fields), expected, "{fields}");
        }
    }

    #[test]
    fn the_type_is_what_the_source_says() {
        let kind = |priority: &str| read(&format!(r#""PRIORITY":"{priority}""#)).kind;
        let kinds = ["0", "3", "4", "5", "7"].map(kind);
        assert_eq!(
            kinds,
            [
                Kind::Error,
                Kind::Error,
                Kind::Warning,
                Kind::Info,
                Kind::Info
            ]
        );
        assert_eq!(read(r#""_COMM":"cat""#).kind, Kind::Info);
    }

    #[test]
    fn a_known_line_of_the_kernel_is_information_and_says_what_it_was() {
        let said = |transport: &str| {
            let json = format!(
                r#"{{"__REALTIME_TIMESTAMP":"1","__CURSOR":"c","PRIORITY":"3","_TRANSPORT":"{transport}",
                "MESSAGE":"ACPI Error: AE_NOT_FOUND, While resolving a named reference"}}"#
            );
            let line = super::read(json.as_bytes()).expect("a line").0;
            (line.kind, line.said)
        };
        assert_eq!(said("kernel"), (Kind::Info, Some(Kind::Error)));
        // Anybody else can write the same words.
        assert_eq!(said("syslog"), (Kind::Error, None));
    }

    #[test]
    fn a_hostile_line_becomes_plain() {
        let is = |text: &str, plain: &str| assert_eq!(harmless(text), plain);
        is("\u{1b}[31mred\u{1b}[0m\r\n\u{202e}txt.exe\n", "red txt.exe");
        is(
            "bell\u{7}, zero\0, \u{1b}]0;title",
            "bell\u{fffd}, zero\u{fffd}, \u{fffd}]0;title",
        );
        is("a\u{200b}b\u{e0041}c", "abc");
        assert!(harmless(&"ä".repeat(100_000)).len() < 5000);
        // Bytes that are no text come as numbers.
        let json = br#"{"__REALTIME_TIMESTAMP":"1","__CURSOR":"c","_COMM":"a","MESSAGE":[104,105,27,91,109,255]}"#;
        assert_eq!(super::read(json).unwrap().0.text, "hi\u{fffd}");
        // What is longer than 4 KB, `journalctl` leaves out.
        let json = br#"{"__REALTIME_TIMESTAMP":"1","__CURSOR":"c","_COMM":"a","MESSAGE":null}"#;
        assert_eq!(
            super::read(json).unwrap().0.text,
            "This line is too long to be shown."
        );
        assert!(super::read(b"not json").is_none());
    }
}
