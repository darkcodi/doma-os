//! `prefs.js`: the lines of the settings page, and the lines that the other parts need. `user.js` has the same form.
//!
//! A line is `user_pref("name", value);`. Firefox escapes only `"`, `\`, a line feed and a carriage return, writes everything else as it is, and
//! sorts the lines itself. A person who writes a `user.js` can do more: comments, spaces, several on one line.
//!
//! - Only names of the [closed list](doma_firefox::list) count. What [another one writes, too](doma_firefox::list::Preference::along), is no
//!   choice of its own, and [`tidy`](doma_firefox::tidy()) takes it out.
//! - The parts of tracking protection count only with `custom`, and then all 21. They are written with each change of the category: Firefox finds
//!   those of Strict that stay behind, and says `strict` again.
//! - [`CLEAR_FORMS`] is the other way round, and unknown without its mark.
//! - A name in `user.js` is unknown, because it comes back at each start.

use crate::{Lines, Place, Trouble, Wish};
use doma_firefox::list::{
    self, AI_SWITCH, CATEGORY, CLEAR_FORMS, CLEARING_MARK, DOWNLOAD_FOLDER, DOWNLOAD_PLACE,
    Preference,
};
use doma_firefox::look::{Plan, Sync};
use doma_firefox::{Changes, Key, Known, Part, Settings, Unknown, Value};
use std::collections::BTreeMap;
use std::ops::Range;

/// All lines of the file, also those that nobody asks about. One whose text isn't UTF-8 has a value that no choice can have.
pub type Prefs = BTreeMap<String, Value>;

const NO_TEXT: Value = Value::Numbers(Vec::new());

/// What Firefox writes above the lines of a new file.
const HEAD: &str = "// Mozilla User Preferences\n\n";

/// `None` is a Firefox without a line. An empty file is damaged: Firefox always writes [something above the lines](HEAD), and whoever took it for
/// one without a line would write a new one without everything that the owner has.
pub fn parse(file: Option<&[u8]>) -> Result<Prefs, Trouble> {
    let lines = Reader::lines(file.unwrap_or(HEAD.as_bytes()))?;
    let lines = lines.into_iter().map(|line| (line.name, line.value));
    Ok(lines.collect())
}

pub(crate) fn flag(prefs: &Prefs, name: &str) -> Option<bool> {
    match prefs.get(name) {
        Some(Value::Flag(flag)) => Some(*flag),
        _ => None,
    }
}

pub(crate) fn text<'a>(prefs: &'a Prefs, name: &str) -> Option<&'a str> {
    match prefs.get(name) {
        Some(Value::Text(text)) => Some(text),
        _ => None,
    }
}

/// The settings page. `user` are the lines of `user.js`.
pub fn read(prefs: &Prefs, user: &Prefs, place: &Place) -> Known {
    let mut found = Settings::new();
    let mut unknown = Unknown::default();
    let is_custom = text(prefs, CATEGORY) == Some("custom");
    for one in list::all() {
        let name = one.name.as_str();
        let key = Key::preference(name);
        if user.contains_key(name) {
            unknown.keys.insert(key);
            continue;
        }
        if one.is_part() && !is_custom {
            continue;
        }
        let line = prefs.get(name);
        let value = match name {
            CLEAR_FORMS => match (flag(prefs, CLEARING_MARK), line) {
                // No line is what a click leaves behind.
                (Some(true), None) => Some(Value::Flag(false)),
                (Some(true), line) => line.cloned(),
                _ => {
                    unknown.keys.insert(key);
                    continue;
                }
            },
            DOWNLOAD_FOLDER => line.map(|line| match line {
                Value::Text(path) => below_home(path, &place.home).map_or(NO_TEXT, Value::Text),
                _ => NO_TEXT,
            }),
            _ => line.cloned(),
        };
        if let Some(value) = value {
            found.insert(key, value);
        }
    }
    // Rows of buttons that come back at each start.
    if user
        .keys()
        .any(|name| name.starts_with("browser.uiCustomization."))
    {
        unknown.parts.insert(Part::Toolbar);
    }
    let mut known = Known::of(found);
    known.unknown.add(unknown);
    // Without its folder, this would turn on a folder that somebody has chosen long ago.
    if known.unknown.has(&Key::preference(DOWNLOAD_FOLDER)) {
        known.unknown.keys.insert(Key::preference(DOWNLOAD_PLACE));
    }
    // Without these two, nobody knows what counts of the others.
    if known.unknown.has(&Key::preference(CATEGORY)) {
        let parts = list::parts().map(|part| Key::preference(&part.name));
        known.unknown.keys.extend(parts);
    }
    if known.unknown.has(&Key::preference(AI_SWITCH)) {
        let names = list::all().iter().map(|one| one.name.as_str());
        let features = names.filter(|name| list::is_ai_feature(name));
        known.unknown.keys.extend(features.map(Key::preference));
    }
    let Known { settings, unknown } = &mut known;
    settings.retain(|key, _| !unknown.has(key));
    known
}

/// `/home/me/Files` as `~/Files`. `None`: it is somewhere else.
fn below_home(path: &str, home: &str) -> Option<String> {
    let below = path.strip_prefix(home).filter(|_| !home.is_empty())?;
    let below = below.strip_prefix('/')?.trim_end_matches('/');
    Some(format!("~/{below}"))
}

/// What Firefox Sync takes along: nothing without an account, and with one everything that nobody has turned off.
pub fn sync(prefs: &Prefs) -> Sync {
    let has_account = text(prefs, "services.sync.username").is_some_and(|name| !name.is_empty());
    let declined = text(prefs, "services.sync.declinedEngines").unwrap_or_default();
    let takes = |engine: &str| {
        has_account
            && flag(prefs, &format!("services.sync.engine.{engine}")) != Some(false)
            && !declined.split(',').any(|one| one.trim() == engine)
    };
    Sync {
        bookmarks: takes("bookmarks"),
        extensions: takes("addons"),
        settings: takes("prefs"),
    }
}

/// The lines for the wishes about the settings page, with everything that a click there would write.
pub fn lines(wish: &Wish) -> Lines {
    let plan = &wish.plan;
    let whole = |name: &str| plan.whole.get(&Key::preference(name));
    let mut wanted: BTreeMap<&str, (&Preference, Option<&Value>)> = BTreeMap::new();
    for (key, value) in &plan.changes {
        if let Key::Preference(name) = key
            && let Some(one) = list::find(name)
        {
            wanted.insert(&one.name, (one, value.as_ref()));
        }
    }
    if wanted.contains_key(CATEGORY) {
        let is_custom = whole(CATEGORY) == Some(&Value::Text("custom".into()));
        for part in list::parts() {
            let value = whole(&part.name).filter(|_| is_custom);
            wanted.insert(&part.name, (part, value));
        }
    }
    let mut lines = Lines::new();
    for (name, (_, value)) in &wanted {
        let line = match (*name, *value) {
            // Without a line, Firefox looks which one it could be.
            (CATEGORY, None) => Some(Value::Text("standard".into())),
            (DOWNLOAD_FOLDER, Some(Value::Text(path))) => {
                Some(Value::Text(path.replacen('~', &wish.place.home, 1)))
            }
            (_, value) => value.cloned(),
        };
        lines.insert(name.to_string(), line);
    }
    let mut clears = false;
    for (one, value) in wanted.values() {
        for (name, line) in one.along(*value) {
            clears |= name == CLEARING_MARK;
            let own = list::find(name).and_then(|_| whole(name));
            lines.insert(name.into(), own.cloned().or(line));
        }
    }
    if clears {
        let is_off = whole(CLEAR_FORMS) == Some(&Value::Flag(false));
        lines.insert(CLEAR_FORMS.into(), (!is_off).then_some(Value::Flag(true)));
    }
    lines
}

/// The category and all of its parts, as these settings have them.
pub(crate) fn tracking_protection(whole: &Settings) -> Lines {
    let category = Key::preference(CATEGORY);
    let value = whole.get(&category).cloned();
    let plan = Plan {
        changes: Changes::from([(category, value)]),
        whole: whole.clone(),
        ..Plan::default()
    };
    lines(&Wish {
        plan,
        ..Wish::default()
    })
}

/// The file with these lines and all others as they are. `None`: a new one.
pub fn write(file: Option<&[u8]>, lines: &Lines) -> Result<Vec<u8>, Trouble> {
    let file = file.unwrap_or(HEAD.as_bytes());
    let mut new = Vec::with_capacity(file.len());
    let mut at = 0;
    for line in Reader::lines(file)? {
        if lines.contains_key(&line.name) {
            new.extend_from_slice(&file[at..line.place.start]);
            at = line.place.end;
        }
    }
    new.extend_from_slice(&file[at..]);
    if !new.ends_with(b"\n") {
        new.push(b'\n');
    }
    for (name, value) in lines {
        let value = match value {
            None => continue,
            Some(Value::Flag(flag)) => flag.to_string(),
            Some(Value::Number(number)) if i32::try_from(*number).is_ok() => number.to_string(),
            // Firefox drops a line with a zero in it, and everything behind it.
            Some(Value::Text(text)) if !text.contains('\0') => quoted(text),
            Some(_) => return Err(Trouble::NotTheSame),
        };
        new.extend_from_slice(format!("user_pref({}, {value});\n", quoted(name)).as_bytes());
    }
    Ok(new)
}

fn quoted(text: &str) -> String {
    let mut quoted = String::with_capacity(text.len() + 2);
    quoted.push('"');
    for c in text.chars() {
        match c {
            '"' => quoted.push_str("\\\""),
            '\\' => quoted.push_str("\\\\"),
            '\n' => quoted.push_str("\\n"),
            '\r' => quoted.push_str("\\r"),
            c => quoted.push(c),
        }
    }
    quoted.push('"');
    quoted
}

struct Line {
    name: String,
    value: Value,
    /// All of it, with the end of the line if nothing else comes there.
    place: Range<usize>,
}

/// Reads as Firefox does (`modules/libpref/parser`), but gives up at the first mistake. Firefox leaves only that line out, and then nobody knows
/// what counts.
struct Reader<'a> {
    file: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn lines(file: &[u8]) -> Result<Vec<Line>, Trouble> {
        if file.is_empty() {
            return Err(Trouble::Damaged);
        }
        let mut reader = Reader { file, at: 0 };
        let mut lines = Vec::new();
        loop {
            reader.skip()?;
            if reader.at == file.len() {
                return Ok(lines);
            }
            lines.push(reader.line()?);
        }
    }

    fn line(&mut self) -> Result<Line, Trouble> {
        let start = self.at;
        self.word(b"user_pref")?;
        self.sign(b'(')?;
        self.skip()?;
        let name = self.text()?;
        self.sign(b',')?;
        self.skip()?;
        let value = self.value()?;
        self.sign(b')')?;
        self.sign(b';')?;
        let rest = &self.file[self.at..];
        let spaces = rest.iter().take_while(|c| b" \t\r".contains(c)).count();
        if rest.get(spaces) == Some(&b'\n') {
            self.at += spaces + 1;
        }
        let name = String::from_utf8_lossy(&name).into_owned();
        Ok(Line {
            name,
            value,
            place: start..self.at,
        })
    }

    fn value(&mut self) -> Result<Value, Trouble> {
        match self.next() {
            Some(b'"' | b'\'') => {
                let text = self.text()?;
                Ok(String::from_utf8(text).map_or(NO_TEXT, Value::Text))
            }
            Some(b't') => self.word(b"true").map(|()| Value::Flag(true)),
            Some(b'f') => self.word(b"false").map(|()| Value::Flag(false)),
            _ => {
                let rest = &self.file[self.at..];
                let is_part = |c: &&u8| c.is_ascii_digit() || b"+-".contains(c);
                let long = rest.iter().take(20).take_while(is_part).count();
                let number = std::str::from_utf8(&rest[..long]).ok();
                let number = number.and_then(|number| number.parse::<i32>().ok());
                self.at += long;
                let number = number.ok_or(Trouble::Damaged)?;
                Ok(Value::Number(number.into()))
            }
        }
    }

    fn next(&self) -> Option<u8> {
        self.file.get(self.at).copied()
    }

    fn word(&mut self, word: &[u8]) -> Result<(), Trouble> {
        let is_here = self.file[self.at..].starts_with(word);
        self.at += word.len();
        is_here.then_some(()).ok_or(Trouble::Damaged)
    }

    fn sign(&mut self, sign: u8) -> Result<(), Trouble> {
        self.skip()?;
        self.word(&[sign])
    }

    /// Goes over spaces and comments.
    fn skip(&mut self) -> Result<(), Trouble> {
        loop {
            let rest = &self.file[self.at..];
            self.at += match rest {
                [b' ' | b'\t' | b'\r' | b'\n' | 0x0b | 0x0c, ..] => 1,
                [b'#', ..] | [b'/', b'/', ..] => {
                    let line = rest.iter().position(|c| b"\r\n".contains(c));
                    line.unwrap_or(rest.len())
                }
                [b'/', b'*', inner @ ..] => {
                    let end = inner.windows(2).position(|two| two == b"*/");
                    end.ok_or(Trouble::Damaged)? + 4
                }
                _ => return Ok(()),
            };
        }
    }

    /// What stands between two quotation marks. Not always UTF-8: Firefox keeps what an old one has written.
    fn text(&mut self) -> Result<Vec<u8>, Trouble> {
        let mark = self.next().filter(|c| b"\"'".contains(c));
        let mark = mark.ok_or(Trouble::Damaged)?;
        self.at += 1;
        let mut text = Vec::new();
        loop {
            let c = self.next().ok_or(Trouble::Damaged)?;
            self.at += 1;
            match c {
                0 => return Err(Trouble::Damaged),
                c if c == mark => return Ok(text),
                b'\\' => {
                    let c = self.escaped()?;
                    text.extend_from_slice(c.encode_utf8(&mut [0; 4]).as_bytes());
                }
                c => text.push(c),
            }
        }
    }

    fn escaped(&mut self) -> Result<char, Trouble> {
        let c = self.next().ok_or(Trouble::Damaged)?;
        self.at += 1;
        match c {
            b'"' | b'\'' | b'\\' => Ok(c.into()),
            b'n' => Ok('\n'),
            b'r' => Ok('\r'),
            b'x' => char::from_u32(self.hex(2)?)
                .filter(|c| *c != '\0')
                .ok_or(Trouble::Damaged),
            b'u' => {
                let first = self.hex(4)? as u16;
                let mut units = vec![first];
                if (0xd800..0xdc00).contains(&first) {
                    self.word(b"\\u")?;
                    units.push(self.hex(4)? as u16);
                }
                let mut read = char::decode_utf16(units);
                match read.next() {
                    Some(Ok(c)) if c != '\0' => Ok(c),
                    _ => Err(Trouble::Damaged),
                }
            }
            _ => Err(Trouble::Damaged),
        }
    }

    fn hex(&mut self, long: usize) -> Result<u32, Trouble> {
        let digits = self.file.get(self.at..self.at + long);
        let digits = digits.filter(|digits| digits.iter().all(u8::is_ascii_hexdigit));
        let digits = digits.and_then(|digits| std::str::from_utf8(digits).ok());
        self.at += long;
        let number = digits.and_then(|digits| u32::from_str_radix(digits, 16).ok());
        number.ok_or(Trouble::Damaged)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use doma_firefox::apply;

    fn place() -> Place {
        Place {
            home: "/home/me".into(),
            folder: "/home/me/.config/mozilla/firefox/x.default".into(),
        }
    }

    fn word(text: &str) -> Value {
        Value::Text(text.into())
    }

    fn look(file: &str) -> Known {
        read(
            &parse(Some(file.as_bytes())).unwrap(),
            &Prefs::new(),
            &place(),
        )
    }

    /// Writes some wishes into a file, and gives back all of it.
    fn wished(file: &str, wishes: &[(&str, Option<Value>)]) -> String {
        let wishes = wishes.iter().cloned();
        let changes: Changes = wishes
            .map(|(name, value)| (Key::preference(name), value))
            .collect();
        let mut whole = look(file).settings;
        apply(&mut whole, &changes);
        let plan = Plan {
            changes,
            whole,
            ..Plan::default()
        };
        let wish = Wish {
            plan,
            place: place(),
            ..Wish::default()
        };
        let new = write(Some(file.as_bytes()), &lines(&wish)).unwrap();
        String::from_utf8(new).unwrap()
    }

    fn has(file: &str, name: &str, value: Option<Value>) {
        let prefs = parse(Some(file.as_bytes())).unwrap();
        assert_eq!(prefs.get(name), value.as_ref(), "{name}");
    }

    #[test]
    fn a_file_is_read_as_firefox_reads_it() {
        let file = r##"// Mozilla User Preferences
            # another remark; with "signs"
            user_pref("a.text", "quote\" back\\ umlautä nl\n cr\r	tab ' end");
            user_pref( 'a.number' , -5 ) ; user_pref("a.flag",true);/* user_pref("a.gone", 1); */
            user_pref("a.escaped", "\x41\u00e4\ud83d\ude00");
            user_pref("a.flag", false); // the last one counts
        "##;
        let prefs = parse(Some(file.as_bytes())).unwrap();
        assert_eq!(
            text(&prefs, "a.text"),
            Some("quote\" back\\ umlautä nl\n cr\r\ttab ' end")
        );
        assert_eq!(prefs["a.number"], Value::Number(-5));
        assert_eq!(text(&prefs, "a.escaped"), Some("Aä\u{1f600}"));
        assert_eq!(flag(&prefs, "a.flag"), Some(false));
        assert_eq!(prefs.len(), 4);
        assert_eq!(parse(None), Ok(Prefs::new()));
        assert_eq!(parse(Some(HEAD.as_bytes())), Ok(Prefs::new()));
    }

    #[test]
    fn half_a_file_is_damaged_and_never_empty() {
        let line = "user_pref(\"browser.startup.page\", 3);";
        for end in 0..line.len() {
            let half = &line.as_bytes()[..end];
            assert_eq!(parse(Some(half)), Err(Trouble::Damaged), "{end}");
            // Nobody makes a new one of it, without the lines that were there.
            assert!(write(Some(half), &Lines::new()).is_err(), "{end}");
        }
        for wrong in [
            "pref(\"a\", 1);",
            "user_pref(\"a\", 1.5);",
            "user_pref(\"a\", 99999999999);",
            "user_pref(\"a\", \"\\q\");",
            "user_pref(\"a\", \"\\ud83d\");",
            "user_pref(\"a\", \"\\u0000\");",
            "user_pref(\"a\", null);",
            "/* user_pref(\"a\", 1);",
        ] {
            assert_eq!(
                parse(Some(wrong.as_bytes())),
                Err(Trouble::Damaged),
                "{wrong}"
            );
        }
    }

    /// Whatever stands there, it ends, and it never says something that wasn't in the file.
    #[test]
    fn no_byte_makes_it_fall_over() {
        let file =
            b"// a\nuser_pref(\"b.c\", \"d\\n\\u0041\");\nuser_pref(\"e\", -12);/**/\nuser_pref(\"f\", true);\n";
        for at in 0..file.len() {
            for byte in 0..=255 {
                let mut changed = file.to_vec();
                changed[at] = byte;
                let _ = parse(Some(&changed));
                let _ = write(Some(&changed), &Lines::from([("e".into(), None)]));
            }
        }
    }

    #[test]
    fn text_that_is_no_text_is_no_choice() {
        let mut file = b"user_pref(\"browser.startup.homepage\", \"https://a.example/".to_vec();
        file.extend_from_slice(b"\xff\");\nuser_pref(\"browser.startup.page\", 3);\n");
        let prefs = parse(Some(&file)).unwrap();
        let known = read(&prefs, &Prefs::new(), &place());
        assert!(
            known
                .unknown
                .has(&Key::preference("browser.startup.homepage"))
        );
        assert_eq!(known.settings.len(), 1);
        // And it stays what it is.
        let new = write(
            Some(&file),
            &Lines::from([("browser.startup.page".into(), None)]),
        );
        assert!(new.unwrap().windows(3).any(|three| three == b"/\xff\""));
    }

    #[test]
    fn only_what_is_meant_changes() {
        let file = "// head\n\nuser_pref(\"a\", 1);\nuser_pref(\"b\", \"x\"); user_pref(\"c\", 2);\nuser_pref(\"d\", true);";
        let lines = Lines::from([
            ("b".into(), None),
            ("d".into(), Some(Value::Flag(false))),
            ("e".into(), Some(word("\"\\\n\rä"))),
        ]);
        let new = String::from_utf8(write(Some(file.as_bytes()), &lines).unwrap()).unwrap();
        assert_eq!(
            new,
            "// head\n\nuser_pref(\"a\", 1);\n user_pref(\"c\", 2);\nuser_pref(\"d\", false);\nuser_pref(\"e\", \"\\\"\\\\\\n\\rä\");\n"
        );
        let prefs = parse(Some(new.as_bytes())).unwrap();
        assert_eq!(text(&prefs, "e"), Some("\"\\\n\rä"));
        let new = write(None, &Lines::from([("a".into(), Some(Value::Number(3)))])).unwrap();
        assert!(new.starts_with(HEAD.as_bytes()));
        assert_eq!(parse(Some(&new)).unwrap().len(), 1);
        // An extension can bring one along.
        let zero = Lines::from([("a".into(), Some(word("b\0c")))]);
        assert_eq!(write(Some(&new), &zero), Err(Trouble::NotTheSame));
    }

    /// What a new Firefox writes by itself, and a line that says no more than no line.
    #[test]
    fn a_firefox_that_nobody_has_touched_says_nothing() {
        let known = look(
            r#"user_pref("browser.contentblocking.category", "standard");
            user_pref("privacy.clearOnShutdown_v2.formdata", true);
            user_pref("privacy.sanitize.clearOnShutdown.hasMigratedToNewPrefs3", true);
            user_pref("browser.startup.page", 1);
            user_pref("browser.ai.control.translations", "available");
            user_pref("browser.migration.version", 185);
            user_pref("browser.backup.location", "/home/me/x");"#,
        );
        assert_eq!(known, Known::default());
    }

    #[test]
    fn strict_brings_its_parts_and_custom_has_all_of_them() {
        let strict = r#"user_pref("browser.contentblocking.category", "strict");
            user_pref("privacy.trackingprotection.enabled", true);
            user_pref("privacy.trackingprotection.socialtracking.enabled", true);
            user_pref("privacy.trackingprotection.emailtracking.enabled", true);
            user_pref("privacy.bounceTrackingProtection.mode", 1);
            user_pref("privacy.fingerprintingProtection", true);"#;
        let known = look(strict);
        assert_eq!(
            known.settings,
            Settings::from([(Key::preference(CATEGORY), word("strict"))])
        );
        let custom = look(&strict.replace("strict", "custom"));
        let names: Vec<String> = custom.settings.keys().map(Key::to_string).collect();
        assert_eq!(
            names,
            [
                "setting browser.contentblocking.category",
                "setting privacy.bounceTrackingProtection.mode",
                "setting privacy.fingerprintingProtection",
                "setting privacy.trackingprotection.enabled",
            ]
        );
        // Back to the first one: no part of Strict stays behind, or Firefox says `strict` again.
        let back = wished(strict, &[(CATEGORY, None)]);
        has(&back, CATEGORY, Some(word("standard")));
        for part in list::parts() {
            has(&back, &part.name, None);
        }
        has(
            &back,
            "privacy.trackingprotection.allow_list.hasMigratedCategoryPrefs",
            Some(Value::Flag(true)),
        );
        assert_eq!(look(&back), nothing());
        // And to Custom with two parts. The others follow or go.
        let parts = [
            (CATEGORY, Some(word("custom"))),
            (
                "privacy.trackingprotection.enabled",
                Some(Value::Flag(true)),
            ),
            (
                "privacy.trackingprotection.emailtracking.enabled",
                Some(Value::Flag(false)),
            ),
            ("network.cookie.cookieBehavior", Some(Value::Number(1))),
        ];
        let custom = wished(strict, &parts);
        has(&custom, "privacy.bounceTrackingProtection.mode", None);
        has(
            &custom,
            "privacy.trackingprotection.socialtracking.enabled",
            Some(Value::Flag(true)),
        );
        has(
            &custom,
            "network.cookie.cookieBehavior",
            Some(Value::Number(1)),
        );
    }

    /// A file without the mark for clearing.
    fn nothing() -> Known {
        let mut nothing = Known::default();
        nothing.unknown.keys.insert(Key::preference(CLEAR_FORMS));
        nothing
    }

    #[test]
    fn clearing_has_its_mark_and_never_clears_more() {
        let new = wished(
            HEAD,
            &[
                (
                    "privacy.sanitize.sanitizeOnShutdown",
                    Some(Value::Flag(true)),
                ),
                (
                    "privacy.clearOnShutdown_v2.cookiesAndStorage",
                    Some(Value::Flag(false)),
                ),
            ],
        );
        has(&new, CLEARING_MARK, Some(Value::Flag(true)));
        has(&new, CLEAR_FORMS, Some(Value::Flag(true)));
        assert_eq!(look(&new).settings.len(), 2);
        // No line is a choice there.
        let off = wished(&new, &[(CLEAR_FORMS, Some(Value::Flag(false)))]);
        has(&off, CLEAR_FORMS, None);
        assert_eq!(
            look(&off).settings[&Key::preference(CLEAR_FORMS)],
            Value::Flag(false)
        );
        let other = wished(
            &off,
            &[("privacy.clearOnShutdown_v2.cache", Some(Value::Flag(false)))],
        );
        has(&other, CLEAR_FORMS, None);
        assert_eq!(wished(&off, &[(CLEAR_FORMS, None)]).lines().count(), 6);
        // Without the mark nobody knows what no line means.
        assert_eq!(look(HEAD), nothing());
    }

    #[test]
    fn a_switch_for_ai_brings_what_firefox_really_reads() {
        let chat = "browser.ai.control.linkPreviewKeyPoints";
        let blocked = wished(HEAD, &[(chat, Some(word("blocked")))]);
        has(
            &blocked,
            "browser.ml.linkPreview.enabled",
            Some(Value::Flag(false)),
        );
        assert_eq!(look(&blocked).settings.len(), 1);
        let back = wished(&blocked, &[(chat, None)]);
        has(&back, "browser.ml.linkPreview.enabled", None);
        // Somebody has turned the previews off themselves, and that stays.
        let own = wished(
            HEAD,
            &[("browser.ml.linkPreview.enabled", Some(Value::Flag(false)))],
        );
        let own = wished(&own, &[(chat, Some(word("enabled")))]);
        has(
            &own,
            "browser.ml.linkPreview.enabled",
            Some(Value::Flag(false)),
        );
        assert_eq!(look(&own).settings.len(), 2);
    }

    /// As Firefox 162 writes it after a click on **Block AI enhancements** and one on key points.
    #[test]
    fn a_feature_that_is_let_through_after_the_block_stays_so() {
        let points = "browser.ai.control.linkPreviewKeyPoints";
        let chat = "browser.ai.control.sidebarChatbot";
        let file = format!(
            "user_pref(\"{AI_SWITCH}\", \"blocked\");\nuser_pref(\"{chat}\", \"blocked\");\nuser_pref(\"{points}\", \"available\");\n"
        );
        let settings = look(&file).settings;
        assert_eq!(settings[&Key::preference(points)], word("available"));
        assert_eq!(settings.len(), 3);
        // The next computer has all three lines. Without the last one, Firefox blocks key points there.
        let wishes: Vec<(&str, Option<Value>)> = [AI_SWITCH, chat, points]
            .map(|name| (name, settings.get(&Key::preference(name)).cloned()))
            .to_vec();
        let next = wished(HEAD, &wishes);
        has(&next, points, Some(word("available")));
        assert_eq!(look(&next).settings, settings);
        // It follows the others again.
        let back = wished(&next, &[(points, None)]);
        has(&back, points, None);
        assert_eq!(look(&back).settings.len(), 2);
        // `user.js` says it at each start, and nobody can say what counts for the features then.
        let prefs = parse(Some(file.as_bytes())).unwrap();
        let user = Prefs::from([(AI_SWITCH.into(), word("available"))]);
        let known = read(&prefs, &user, &place());
        assert!(known.unknown.has(&Key::preference(points)) && known.settings.is_empty());
    }

    #[test]
    fn the_folder_for_downloads_is_in_the_home_folder() {
        let file = |path: &str| {
            format!(
                "user_pref(\"browser.download.dir\", \"{path}\");\nuser_pref(\"browser.download.folderList\", 2);\n"
            )
        };
        let folder = Key::preference(DOWNLOAD_FOLDER);
        let known = look(&file("/home/me/Files/From Firefox/"));
        assert_eq!(known.settings[&folder], word("~/Files/From Firefox"));
        assert_eq!(known.settings.len(), 2);
        for elsewhere in [
            "/mnt/disk",
            "/home/meandyou/x",
            "/home/me",
            "/home/me/.config/autostart",
            "/home/me/../you",
            "~/Files",
            HEAD,
        ] {
            let known = look(&file(elsewhere));
            assert!(known.settings.is_empty(), "{elsewhere}");
            assert!(known.unknown.has(&folder), "{elsewhere}");
            assert!(known.unknown.has(&Key::preference(DOWNLOAD_PLACE)));
        }
        let new = wished(HEAD, &[(DOWNLOAD_FOLDER, Some(word("~/Files/~x")))]);
        has(&new, DOWNLOAD_FOLDER, Some(word("/home/me/Files/~x")));
    }

    #[test]
    fn what_stands_in_user_js_is_unknown() {
        let prefs = parse(Some(
            b"user_pref(\"browser.startup.page\", 3);\nuser_pref(\"browser.uidensity\", 0);",
        ))
        .unwrap();
        let user =
            parse(Some(b"user_pref(\"browser.startup.page\", 3);\nuser_pref(\"browser.contentblocking.category\", \"strict\");\nuser_pref(\"browser.uiCustomization.state\", \"{}\");"))
                .unwrap();
        let known = read(&prefs, &user, &place());
        assert_eq!(known.settings.len(), 1);
        let is_unknown = |name: &str| known.unknown.has(&Key::preference(name));
        assert!(is_unknown("browser.startup.page") && !is_unknown("browser.uidensity"));
        assert!(is_unknown(CATEGORY) && is_unknown("network.cookie.cookieBehavior"));
        assert!(known.unknown.parts.contains(&Part::Toolbar));
    }

    #[test]
    fn sync_takes_along_what_nobody_has_turned_off() {
        let of = |file: &str| sync(&parse(Some(file.as_bytes())).unwrap());
        assert_eq!(of(HEAD), Sync::default());
        let account = "user_pref(\"services.sync.username\", \"me@example.org\");";
        assert_eq!(
            of(&format!(
                "{account}user_pref(\"services.sync.engine.addons\", false);user_pref(\"services.sync.declinedEngines\", \"passwords,prefs\");"
            )),
            Sync {
                bookmarks: true,
                extensions: false,
                settings: false
            }
        );
    }

    /// Each choice of the list, one after the other: what is written is what is read, and going back leaves nothing.
    #[test]
    fn each_setting_goes_in_and_out_again() {
        let empty = "user_pref(\"privacy.sanitize.clearOnShutdown.hasMigratedToNewPrefs3\", true);\nuser_pref(\"privacy.clearOnShutdown_v2.formdata\", true);\n";
        let custom = wished(empty, &[(CATEGORY, Some(word("custom")))]);
        for one in list::all() {
            let start = match one.is_part() {
                true => custom.as_str(),
                false => empty,
            };
            let before = look(start).settings;
            for value in some_values(one) {
                let mut wanted = before.clone();
                wanted.insert(Key::preference(&one.name), value.clone());
                let new = wished(start, &[(&one.name, Some(value.clone()))]);
                assert_eq!(look(&new).settings, wanted, "{} {value:?}", one.name);
                let back = wished(&new, &[(&one.name, None)]);
                assert_eq!(look(&back).settings, before, "back from {}", one.name);
            }
        }
    }

    /// Values that are a choice.
    fn some_values(one: &Preference) -> Vec<Value> {
        let mut values = vec![Value::Flag(true), Value::Flag(false)];
        values.extend((-1..=72).map(Value::Number));
        let texts = [
            "strict",
            "custom",
            "blocked",
            "enabled",
            "serif",
            "sans-serif",
            "always",
            "never",
            "disabled",
            "#123456",
            "de,en-US",
            "https://a.example/",
            "a.example",
            "~/Files",
        ];
        values.extend(texts.map(word));
        values.retain(|value| one.check(value).is_ok() && !one.is_usual(value));
        assert!(!values.is_empty(), "{}", one.name);
        values
    }
}
