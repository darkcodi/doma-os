//! What each app may do, as the profile has it: `permissions.toml` in the folder of one computer, a line for each answer.
//!
//! ```toml
//! all-apps.camera = "off"
//! app.blender.address."*.blender.org" = "yes"
//! app.blender.folder."~/Pictures" = "read"
//! ```
//!
//! It is a file of its own, because Doma 0.2.5 and older refuse a `doma.toml` with keys that they don't know. A file that no setting names is
//! only a file for them, which they commit, push and merge like any other. Which copy of an answer counts is said in
//! `crates/permissions/src/files.rs`.
//!
//! **What can't be read as a whole only takes rights away.** The line that is missing or broken can have been a no. So what is left counts if
//! it allows less, a yes in there doesn't, and nothing says that an answer is gone.

use crate::tree::{Kind, Name, Store, Tree};
use doma_permissions::files::ALL_APPS;
use doma_permissions::{App, Everywhere, Kept, Lines, Source, is_app, is_known, plain};
use doma_profile::{Activation, Difference, app_title};
use std::collections::{BTreeMap, BTreeSet};
use toml_edit::{DocumentMut, Item, TableLike};

/// Relative to the folder of the computer.
pub const ANSWERS: &str = "permissions.toml";

/// More than anybody ever answers, in all of it and about one app. Somebody else can have written the file.
pub const LARGEST: usize = 1 << 20;
const MOST: usize = 1000;

const FIRST_LINE: &str =
    "# What each app may do on this computer. Doma writes a line for each answer.\n";

/// The answers by the ID of their app, and under [`ALL_APPS`] what counts for all.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Answers {
    pub apps: BTreeMap<String, Lines>,
    /// Apps with a line that can't be read.
    pub unsure: BTreeSet<String>,
    /// It isn't TOML, or has a line that is about no app. That line can have been about any of them.
    pub is_torn: bool,
}

/// An answer: the app, the name of the line in `doma_permissions`, and its value.
type Line = (String, String, String);

/// What one entry of the file says. The error is the app that it is about. `None`: it is about none.
fn line(path: &[String], value: Option<&str>) -> Option<Result<Line, String>> {
    let path: Vec<&str> = path.iter().map(String::as_str).collect();
    let (app, rest) = match &path[..] {
        ["all-apps", rest @ ..] => (ALL_APPS, rest),
        ["app", app, rest @ ..] if is_app(app) => (*app, rest),
        _ => return None,
    };
    let name = match rest {
        [what] => what.to_string(),
        [what, thing] if !what.contains(' ') && !thing.is_empty() => format!("{what} {thing}"),
        _ => return Some(Err(app.into())),
    };
    let line = value.map(|value| (app.to_owned(), name, value.to_owned()));
    Some(line.ok_or_else(|| app.into()))
}

fn entries(table: &dyn TableLike, path: &mut Vec<String>) -> Option<Vec<Result<Line, String>>> {
    let mut found = Vec::new();
    for (key, item) in table.iter() {
        path.push(key.into());
        match item.as_table_like() {
            Some(table) if !table.is_empty() => found.extend(entries(table, path)?),
            Some(_) if item.is_table() => {}
            _ => found.push(line(path, item.as_str())?),
        }
        path.pop();
    }
    Some(found)
}

/// `None`: it isn't TOML, or something in it is about no app.
fn parsed(text: &str) -> Option<Vec<Result<Line, String>>> {
    let doc: DocumentMut = text.parse().ok()?;
    entries(doc.as_table(), &mut Vec::new())
}

fn is_comment(line: &str) -> bool {
    let line = line.trim();
    line.is_empty() || line.starts_with('#') && !line.chars().any(char::is_control)
}

impl Answers {
    pub fn read(text: &str) -> Answers {
        let whole = parsed(text);
        let mut answers = Answers {
            is_torn: whole.is_none(),
            ..Answers::default()
        };
        let found = whole.unwrap_or_else(|| text.lines().filter_map(parsed).flatten().collect());
        for entry in found {
            match entry {
                Ok((app, name, value)) => {
                    let lines = answers.apps.entry(app).or_default();
                    // Both sides of a merge that nobody has settled can be in there.
                    if refuses(Some(&value)) || !lines.contains_key(&name) {
                        lines.insert(name, value);
                    }
                }
                Err(app) => _ = answers.unsure.insert(app),
            }
        }
        for (id, lines) in &mut answers.apps {
            let is_too_long = lines.len() > MOST;
            if is_too_long {
                lines.clear();
            }
            let is_fine = match id.as_str() {
                _ if is_too_long => false,
                ALL_APPS => Everywhere::default().with_lines(lines).is_ok(),
                id => App::new(id).with_lines(lines).is_ok(),
            };
            if !is_fine {
                answers.unsure.insert(id.clone());
            }
        }
        answers
    }

    /// Whether this doesn't say everything about an app. Then nothing is known about what isn't in here.
    pub fn is_unsure(&self, id: &str) -> bool {
        self.is_torn || self.unsure.contains(id)
    }

    /// `text` with these answers and no others. Comments stay, and so does what a newer Doma has written. Lines that can't be read go:
    /// whoever writes knows better.
    pub fn write(&self, text: &str) -> String {
        // Below a header, a line doesn't say everything. Then the whole file is written anew.
        let has_header = text.lines().any(|line| line.trim_start().starts_with('['));
        if !text.is_empty() && (has_header || parsed(text).is_none()) {
            return self.write("");
        }
        type Place = (String, String);
        let mut wanted: BTreeMap<Place, &String> = BTreeMap::new();
        for (id, lines) in &self.apps {
            let places = lines
                .iter()
                .map(|(name, value)| ((id.clone(), name.clone()), value));
            wanted.extend(places);
        }
        let mut out: Vec<(Option<Place>, String)> = Vec::new();
        for old in text.split_inclusive('\n') {
            let old = old.trim_end();
            let found = parsed(old).unwrap_or_default();
            match &found[..] {
                _ if is_comment(old) => out.push((None, old.into())),
                // Nobody here knows better what these say.
                [Ok((app, ..)) | Err(app)] if self.unsure.contains(app) => {
                    out.push((None, old.into()));
                }
                [Ok((app, name, value))] => {
                    let is_newer = !is_known(name) && app != ALL_APPS;
                    let place = (app.clone(), name.clone());
                    match wanted.remove(&place) {
                        Some(new) if new != value => {
                            let line = written(&place, new);
                            out.push((Some(place), line));
                        }
                        None if !is_newer => {}
                        _ => out.push((Some(place), old.into())),
                    }
                }
                _ => {}
            }
        }
        for (place, value) in wanted {
            let after = out
                .iter()
                .rposition(|(other, _)| other.as_ref().is_some_and(|other| *other < place));
            let before = out.iter().position(|(other, _)| other.is_some());
            let at = after.map(|at| at + 1).or(before).unwrap_or(out.len());
            let line = written(&place, value);
            out.insert(at, (Some(place), line));
        }
        if out
            .iter()
            .all(|(_, line)| line.is_empty() || FIRST_LINE.trim_end() == line)
        {
            return String::new();
        }
        let mut new: String = out.into_iter().map(|(_, line)| line + "\n").collect();
        if text.trim().is_empty() {
            new = format!("{FIRST_LINE}\n{}", new.trim_start());
        }
        // Whatever comes out has to say the same again.
        match text.is_empty() || parsed(&new).is_some() {
            true => new,
            false => self.write(""),
        }
    }
}

fn key(text: &str) -> String {
    toml_edit::Key::new(text).display_repr().into_owned()
}

fn written((app, name): &(String, String), value: &str) -> String {
    let whose = match app.as_str() {
        ALL_APPS => "all-apps".into(),
        app => format!("app.{}", key(app)),
    };
    let name = match name.split_once(' ') {
        Some((what, thing)) => format!("{}.{}", key(what), key(thing)),
        None => key(name),
    };
    format!(
        "{whose}.{name} = {}",
        Item::from(toml_edit::Value::from(value))
    )
}

fn refuses(value: Option<&String>) -> bool {
    let no = ["no", "empty-folder", "off", "closed"];
    value.is_some_and(|value| no.contains(&value.as_str()))
}

/// What people call an app, from its ID and not from what it says about itself. A stranger says where it is from.
fn title(id: &str) -> String {
    let name = match Source::of(id) {
        Source::Nixpkgs => app_title(id),
        Source::Flathub => format!("{} (from Flathub)", app_title(id)),
        Source::Download => {
            let name = id.strip_prefix("download.").unwrap_or(id);
            let name = name.rsplit_once('.').map_or(name, |(name, _)| name);
            format!("{} (downloaded)", app_title(name))
        }
    };
    short(&name)
}

fn short(text: &str) -> String {
    let text = plain(text);
    let mut short: String = text.chars().take(80).collect();
    if short.len() < text.len() {
        short.push('…');
    }
    short
}

/// Whose answers they are, for the name of a version. No path and no address is in it.
fn about(id: &str) -> String {
    match id {
        ALL_APPS => "What no app may do".into(),
        id => format!("What {} may do", title(id)),
    }
}

/// The words of a question about a line that both sides have changed.
pub(crate) fn label(key: &str) -> Option<String> {
    let (app, name, _) = parsed(&format!("{key} = \"\""))?.pop()?.ok()?;
    Some(format!("{}: {}", about(&app), of_line(&name)))
}

fn of_line(name: &str) -> String {
    let (what, thing) = name.split_once(' ').unwrap_or((name, ""));
    let thing = short(thing);
    match what {
        "internet" => "Internet".into(),
        "home" => "Devices at home".into(),
        "folders" => "Folders and files".into(),
        "programs" => "Other programs".into(),
        "screen" => "Screen".into(),
        "camera" => "Camera".into(),
        "microphone" => "Microphone".into(),
        "clipboard" => "Clipboard".into(),
        "own-programs" => "What came with it".into(),
        "open-with" => format!("Open with {thing}"),
        "everything" => "Everything".into(),
        "first-start" => "First start".into(),
        "change-file" | "change-folder" => format!("Change {thing}"),
        _ if thing.is_empty() => short(what),
        _ => thing,
    }
}

fn answer(name: &str, value: Option<&String>) -> String {
    let value = match value.map(String::as_str) {
        None => "no answer any more",
        Some("ask") => "Ask me",
        Some("yes") => "Yes",
        Some("no") => "No",
        Some("read") => "Read",
        Some("read-and-change") => "Read and change",
        Some("empty-folder") => "Empty folder",
        Some("off") => "Off",
        Some("closed") => "No app may ask for it",
        Some(_) => "Changed",
    };
    format!("{} {value}", of_line(name))
}

fn said(id: &str, old: &Lines, new: &Lines) -> Difference {
    let names: BTreeSet<&String> = old.keys().chain(new.keys()).collect();
    let is_news = |name: &&String| old.get(*name) != new.get(*name);
    // The last one is only said if there is nothing else to say.
    let mut names: Vec<&String> = names.into_iter().filter(is_news).collect();
    if names.len() > 1 {
        names.retain(|name| *name != "first-start");
    }
    // Only three are said. So whatever allows something comes first, and of that the widest: everything, a whole kind, a short path.
    names.sort_by_key(|name| {
        let rank = match new.get(*name).map(String::as_str) {
            None if refuses(old.get(*name)) => 0,
            None | Some("answered") => 2,
            Some("ask") => 1,
            _ if refuses(new.get(*name)) => 2,
            Some(_) => 0,
        };
        let thing = name.split_once(' ').map_or(0, |(_, thing)| thing.len());
        (rank, *name != "everything", thing)
    });
    let mut words: Vec<String> = names
        .iter()
        .map(|name| answer(name, new.get(*name)))
        .collect();
    let more = words.len().saturating_sub(3);
    words.truncate(3);
    if more > 0 {
        words.push(format!("{more} more"));
    }
    let words = match new.is_empty() {
        true => "No answers any more".into(),
        false if names == ["first-start"] => "Answered at its first start".into(),
        false => words.join(", "),
    };
    let sensitive = match id {
        ALL_APPS => {
            let of = |lines| Everywhere::default().with_lines(lines).unwrap_or_default();
            of(new).allows_more_than(&of(old))
        }
        id => {
            let of = |lines| {
                App::new(id)
                    .with_lines(lines)
                    .unwrap_or_else(|_| App::new(id))
            };
            of(new).allows_more_than(&of(old))
        }
    };
    Difference {
        key: format!("{KEY}{id}"),
        text: format!("{}: {words}", about(id)),
        activation: Activation::Immediate,
        sensitive,
        computers: Vec::new(),
    }
}

/// What the key of every such difference begins with. The ID of the app follows.
pub const KEY: &str = "permissions.";

/// What a version is called after this change: which app, and not which file or address.
pub(crate) fn for_a_message(change: &Difference) -> &str {
    match change.key.strip_prefix(KEY) {
        Some(id) => &change.text[..about(id).len().min(change.text.len())],
        None => &change.text,
    }
}

/// The answers in both states, and the texts they are in.
#[derive(Debug, Default)]
pub(crate) struct Both {
    pub old: Answers,
    pub new: Answers,
    pub old_text: String,
}

impl Both {
    /// `None` if a side is no text, or too much of it.
    pub(crate) fn of(store: &Store, name: &Name, old: &Tree, new: &Tree) -> Option<Both> {
        let text = |tree: &Tree| match tree.get(name) {
            None => Some(String::new()),
            Some(entry) if entry.kind == Kind::Link => None,
            Some(entry) => store
                .text(name, entry)
                .ok()
                .filter(|text| text.len() <= LARGEST),
        };
        let old_text = text(old)?;
        Some(Both {
            old: Answers::read(&old_text),
            new: Answers::read(&text(new)?),
            old_text,
        })
    }

    /// Whether it can't be told apart whose answers are different.
    pub(crate) fn is_unsure(&self) -> bool {
        let is_unsure = |side: &Answers| side.is_torn || !side.unsure.is_empty();
        is_unsure(&self.old) || is_unsure(&self.new)
    }

    pub(crate) fn differences(&self) -> Vec<(String, Difference)> {
        let ids: BTreeSet<&String> = self.old.apps.keys().chain(self.new.apps.keys()).collect();
        let none = Lines::new();
        let of = |answers: &Answers, id: &String| {
            let lines = answers.apps.get(id).filter(|_| !answers.is_unsure(id));
            lines.unwrap_or(&none).clone()
        };
        let sides = ids
            .into_iter()
            .map(|id| (id, of(&self.old, id), of(&self.new, id)));
        // An app whose lines can no longer be read gets nothing more.
        let news = sides.filter(|(id, old, new)| old != new && !self.new.is_unsure(id));
        news.map(|(id, old, new)| (id.clone(), said(id, &old, &new)))
            .collect()
    }

    /// The old text with the answers of these apps as they are now.
    pub(crate) fn with(&self, apps: &BTreeSet<&str>) -> String {
        let mut picked = self.old.clone();
        for app in apps {
            match self.new.apps.get(*app) {
                Some(lines) => _ = picked.apps.insert(app.to_string(), lines.clone()),
                None => _ = picked.apps.remove(*app),
            }
        }
        picked.write(&self.old_text)
    }
}

/// What getting from one state to the other changes for the apps of this computer.
pub(crate) fn differences(store: &Store, name: &Name, from: &Tree, to: &Tree) -> Vec<Difference> {
    let both = Both::of(store, name, from, to);
    let all = both.map(|both| both.differences()).unwrap_or_default();
    all.into_iter().map(|(_, difference)| difference).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &str =
        "# What each app may do on this computer. Doma writes a line for each answer.\n
all-apps.camera = \"off\"
app.blender.address.\"*.blender.org\" = \"yes\"
app.blender.folder.\"~/Pictures\" = \"read\"
app.blender.internet = \"ask\"
app.\"org.gimp.GIMP\".folder.\"~/Secret\" = \"no\"
";

    /// The apps that this says everything about.
    fn ids(answers: &Answers) -> Vec<&str> {
        let ids = answers.apps.keys().map(String::as_str);
        ids.filter(|id| !answers.is_unsure(id)).collect()
    }

    #[test]
    fn opening_a_link_is_named_separately_from_running_a_command() {
        let from = Answers::read("app.telegram.program.firefox = \"no\"\n");
        let mut to = from.apps["telegram"].clone();
        to.insert("open-with firefox".into(), "yes".into());
        let change = said("telegram", &from.apps["telegram"], &to);
        assert!(change.text.contains("Open with firefox Yes"));
        assert!(change.sensitive);
    }

    #[test]
    fn a_file_says_the_same_again_and_keeps_what_doma_has_not_written() {
        let all = Answers::read(TEXT);
        assert_eq!(ids(&all), ["", "blender", "org.gimp.GIMP"]);
        assert_eq!((all.write(TEXT), all.write("")), (TEXT.into(), TEXT.into()));
        let mut less = all.clone();
        less.apps.remove("org.gimp.GIMP");
        let blender = less.apps.get_mut("blender").unwrap();
        blender.insert("folder ~/Pictures".into(), "no".into());
        blender.insert("camera".into(), "yes".into());
        let note = TEXT.replace(
            "app.blender.int",
            "# My note\napp.blender.location = \"no\"\napp.blender.int",
        );
        let text = less.write(&note);
        assert!(text.contains("# My note\napp.blender.location = \"no\"\n"));
        assert!(text.contains("folder.\"~/Pictures\" = \"no\"\n") && !text.contains("GIMP"));
        // This Doma can't know whether that allows something.
        assert_eq!(ids(&Answers::read(&text)), [""]);
        // Headers say the same.
        let headers = "[app.blender]\ninternet = \"ask\"\n[app.blender.folder]\n\"~/a\" = \"no\"\n";
        assert_eq!(Answers::read(headers).apps["blender"].len(), 2);
        assert_eq!(Answers::default().write(TEXT), "");
    }

    #[test]
    fn a_line_that_cant_be_read_only_takes_rights_away() {
        let others = vec!["", "org.gimp.GIMP"];
        for (broken, left) in [
            ("app.blender.folder.\"~/a\" = \"maybe\"", &others),
            ("app.blender.camera = 1", &others),
            ("app.blender.folder.\"~/a = \"no\"", &vec![]),
            ("app.blender.internet = \"yes\"", &vec![]),
            ("all-apps.microphone = off", &vec![]),
            ("ap.blender.camera = \"no\"", &vec![]),
            (">>>>>>> theirs", &vec![]),
        ] {
            let answers = Answers::read(&format!("{TEXT}{broken}\n"));
            assert_eq!(ids(&answers), *left, "{broken}");
            assert_eq!(answers.apps["org.gimp.GIMP"]["folder ~/Secret"], "no");
            assert_eq!(answers.apps[""]["camera"], "off");
        }
        let both = "app.a.camera = \"no\"\n=======\napp.a.camera = \"yes\"\n";
        assert_eq!(Answers::read(both).apps["a"]["camera"], "no");
        assert_eq!(ids(&Answers::read("\0\u{1}[[[")), [""; 0]);
    }

    #[test]
    fn whatever_is_in_a_file_what_is_written_can_be_read() {
        let parts = [
            "app.blender.internet = \"no\"",
            "app.blender.internet = \"yes\"",
            "app.blender.location = \"no\"",
            "app.\"org.gimp.GIMP\".folder.\"~/Secret\" = \"no\"",
            "[app.blender]",
            "[app.krita.folder]",
            "internet = \"ask\"",
            "\"~/a\" = \"read\"",
            "app.krita.camera = \"no",
            "# A note",
            "",
            "<<<<<<< here",
            "=======",
            "all-apps.camera = \"off\"",
            "all-apps.folder.\"~/x\" = \"closed\"",
            "app = 1",
            "\u{1}",
            "app.krita = { camera = \"yes\" }",
        ];
        let mut number = 7u64;
        let mut throw = |sides: usize| {
            number = number
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (number >> 33) as usize % sides
        };
        for round in 0..30_000 {
            let lines = (0..throw(9)).map(|_| parts[throw(parts.len())]);
            let text = lines.map(|line| format!("{line}\n")).collect::<String>();
            let read = Answers::read(&text);
            // As the profile service has it: it knows better about some apps, and nothing about others.
            let mut all = Answers::default();
            for id in ["", "blender", "krita", "org.gimp.GIMP"] {
                let line = match (id, throw(4)) {
                    ("", 0) => ("camera", "off"),
                    (_, 0) => ("internet", "no"),
                    ("", 1) => ("folder ~/x", "closed"),
                    (_, 1) => ("folder ~/Secret", "read"),
                    (_, 2) if read.unsure.contains(id) => {
                        all.unsure.insert(id.into());
                        continue;
                    }
                    _ => continue,
                };
                let lines = Lines::from([(line.0.into(), line.1.into())]);
                all.apps.insert(id.into(), lines);
            }
            let written = all.write(&text);
            assert_eq!(
                all.write(&written),
                written,
                "{round}: it changes for ever\n{text}"
            );
            let again = Answers::read(&written);
            for (id, lines) in &all.apps {
                let there = again.apps.get(id).cloned().unwrap_or_default();
                let is_fine = lines
                    .iter()
                    .all(|(name, value)| there.get(name) == Some(value));
                assert!(is_fine, "{round}: {id}\n{text}\n---\n{written}");
            }
            for id in again.apps.keys() {
                let is_known = all.apps.contains_key(id) || again.is_unsure(id);
                assert!(is_known, "{round}: {id}\n{text}\n---\n{written}");
            }
            if all.unsure.is_empty() && !text.contains("location") {
                assert_eq!(again, all, "{round}\n{text}\n---\n{written}");
            }
        }
    }

    #[test]
    fn a_huge_file_is_read_quickly_and_allows_nothing() {
        let line = |at: usize| format!("app.a.folder.\"~/{at}\" = \"read\"\n");
        let text: String = (0..MOST + 1).map(line).collect();
        assert_eq!(ids(&Answers::read(&text)), [""; 0]);
        assert!(Answers::read(&text).apps["a"].is_empty());
        let deep = format!(
            "{} = 1\na = {}\n",
            vec!["a"; 100_000].join("."),
            "[".repeat(100_000)
        );
        assert_eq!(ids(&Answers::read(&deep)), [""; 0]);
    }

    #[test]
    fn names_of_strangers_stay_in_their_place() {
        let evil = "a\u{202e}b\nall-apps";
        assert!(!is_app(evil));
        let id = "x\u{202e}gpj\".y = \"z";
        let path = format!("folder ~/{}\u{202e}\"]\u{7f}", "long".repeat(40));
        let mut answers = Answers::default();
        let lines = Lines::from([("program a\" = \"b".into(), "yes".into())]);
        answers.apps.insert(id.into(), lines.clone());
        let text = answers.write("");
        assert_eq!(text.lines().count(), 3, "{text}");
        assert_eq!(Answers::read(&text), answers);
        let said = said(id, &Lines::new(), &Lines::from([(path, "read".into())]));
        assert!(said.text.chars().count() < 250);
        assert!(!said.text.chars().any(|c| c.is_control() || c == '\u{202e}'));
        let message = for_a_message(&said);
        assert!(
            message.starts_with("What ") && message.ends_with(" may do"),
            "{message}"
        );
        // Whatever allows the most can't hide behind what is harmless.
        let harmless = [
            "address a",
            "address b",
            "camera",
            "microphone",
            "folder ~/a/b",
        ];
        let harmless = harmless.map(|name| (name.to_owned(), "no".to_owned()));
        let mut lines = Lines::from(harmless);
        lines.extend([
            ("folder ~".into(), "read-and-change".into()),
            ("program sh".into(), "yes".into()),
        ]);
        let said = super::said("blender", &Lines::new(), &lines);
        assert!(
            said.text
                .starts_with("What Blender may do: ~ Read and change, sh Yes, "),
            "{}",
            said.text
        );
    }
}
