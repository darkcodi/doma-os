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
//! **What can't be read says nothing.** The line can have been a no, so its app has no answers in here then. If nobody can tell which
//! app it was about, that goes for the ones above and below.

use crate::tree::{Kind, Name, Store, Tree};
use doma_permissions::files::ALL_APPS;
use doma_permissions::{App, Everywhere, Kept, Lines, Source, is_app, is_known, plain};
use doma_profile::{Activation, Difference, app_title};
use std::collections::{BTreeMap, BTreeSet};
use toml_edit::{DocumentMut, Item, TableLike};

/// Relative to the folder of the computer.
pub const ANSWERS: &str = "permissions.toml";

/// More than anybody ever answers.
pub const LARGEST: usize = 8 << 20;

const FIRST_LINE: &str =
    "# What each app may do on this computer. Doma writes a line for each answer.\n";

/// The answers by the ID of their app, and under [`ALL_APPS`] what counts for all.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Answers {
    pub apps: BTreeMap<String, Lines>,
    /// Apps with a line that can't be read. They aren't in `apps`.
    pub unsure: BTreeSet<String>,
}

/// An answer: the app, the name of the line in `doma_permissions`, and its value.
type Line = (String, String, String);

/// What one entry of the file says. The error is the app that it is about, if it says so.
fn line(path: &[String], value: Option<&str>) -> Result<Line, Option<String>> {
    let path: Vec<&str> = path.iter().map(String::as_str).collect();
    let (app, rest) = match &path[..] {
        ["all-apps", rest @ ..] => (ALL_APPS, rest),
        ["app", app, rest @ ..] if is_app(app) => (*app, rest),
        _ => return Err(None),
    };
    let name = match rest {
        [what] => what.to_string(),
        [what, thing] if !what.contains(' ') && !thing.is_empty() => format!("{what} {thing}"),
        _ => return Err(Some(app.into())),
    };
    let value = value.ok_or(Some(app.to_owned()))?;
    Ok((app.into(), name, value.into()))
}

fn entries(
    table: &dyn TableLike,
    path: &mut Vec<String>,
    found: &mut Vec<Result<Line, Option<String>>>,
) {
    for (key, item) in table.iter() {
        path.push(key.into());
        match item.as_table_like() {
            Some(table) if !table.is_empty() => entries(table, path, found),
            Some(_) if item.is_table() => {}
            _ => found.push(line(path, item.as_str())),
        }
        path.pop();
    }
}

fn parsed(text: &str) -> Option<Vec<Result<Line, Option<String>>>> {
    let doc: DocumentMut = text.parse().ok()?;
    let mut found = Vec::new();
    entries(doc.as_table(), &mut Vec::new(), &mut found);
    Some(found)
}

/// Whose line this is, if it is broken only further on.
fn whose(broken: &str) -> Option<String> {
    let broken = broken.trim_start();
    if broken.starts_with("all-apps.") {
        return Some(ALL_APPS.into());
    }
    let rest = broken.strip_prefix("app.")?;
    let dots = rest.match_indices('.').map(|(at, _)| at);
    let mut ids = dots.filter_map(|at| {
        let doc: DocumentMut = format!("{} = 1", &rest[..at]).parse().ok()?;
        let (id, item) = doc.iter().next()?;
        (item.is_integer() && is_app(id)).then(|| id.to_owned())
    });
    ids.next()
}

fn is_comment(line: &str) -> bool {
    let line = line.trim();
    line.is_empty() || line.starts_with('#') && !line.chars().any(char::is_control)
}

impl Answers {
    pub fn read(text: &str) -> Answers {
        let found = parsed(text).unwrap_or_else(|| {
            let lines = text.split('\n').filter(|line| !is_comment(line));
            let each = |line: &str| match parsed(line) {
                Some(found) if !found.is_empty() => found,
                _ => vec![Err(whose(line))],
            };
            lines.flat_map(each).collect()
        });
        let mut answers = Answers::default();
        let app = |at: usize| match found.get(at) {
            Some(Ok((app, ..)) | Err(Some(app))) => Some(app.clone()),
            _ => None,
        };
        for (at, entry) in found.iter().enumerate() {
            match entry {
                Ok((app, name, value)) => {
                    let lines = answers.apps.entry(app.clone()).or_default();
                    // Both sides of a merge that nobody has settled.
                    if lines
                        .insert(name.clone(), value.clone())
                        .is_some_and(|old| old != *value)
                    {
                        answers.unsure.insert(app.clone());
                    }
                }
                Err(Some(app)) => _ = answers.unsure.insert(app.clone()),
                Err(None) => {
                    let above = (0..at).rev().find_map(app);
                    answers.unsure.extend(above);
                    answers.unsure.extend((at + 1..found.len()).find_map(app));
                }
            }
        }
        for (id, lines) in &answers.apps {
            let is_fine = match id.as_str() {
                ALL_APPS => Everywhere::default().with_lines(lines).is_ok(),
                id => App::new(id).with_lines(lines).is_ok(),
            };
            if !is_fine {
                answers.unsure.insert(id.clone());
            }
        }
        answers.apps.retain(|id, _| !answers.unsure.contains(id));
        answers
    }

    /// `text` with these answers and no others. Comments stay, and so does what a newer Doma has written. Lines that can't be read go:
    /// whoever writes knows better.
    pub fn write(&self, text: &str) -> String {
        let mut wanted: BTreeSet<Line> = BTreeSet::new();
        for (id, lines) in &self.apps {
            wanted.extend(
                lines
                    .iter()
                    .map(|(name, value)| (id.clone(), name.clone(), value.clone())),
            );
        }
        let mut out: Vec<(Option<(String, String)>, String)> = Vec::new();
        for old in text.split_inclusive('\n') {
            let old = old.trim_end();
            if is_comment(old) {
                out.push((None, old.into()));
                continue;
            }
            // Nobody here knows better what these say, so they stay for whoever repairs them.
            let is_unsure = |app: &Option<String>| match app {
                Some(app) => self.unsure.contains(app),
                None => !self.unsure.is_empty(),
            };
            let found = parsed(old).filter(|found| found.len() == 1);
            let of = match found.as_deref() {
                Some([Ok((app, ..))]) => Some(app.clone()),
                Some([Err(app)]) => app.clone(),
                _ => whose(old),
            };
            if is_unsure(&of) {
                out.push((None, old.into()));
                continue;
            }
            // Below a header, a line doesn't say everything. Then the whole file is written anew, as here.
            let Some([Ok((app, name, _))]) = parsed(old)
                .as_deref()
                .map(|found| found.to_vec().try_into().unwrap_or([Err(None)]))
            else {
                continue;
            };
            let place = (app.clone(), name.clone());
            if !is_known(&name) && app != ALL_APPS {
                out.push((Some(place), old.into()));
            } else if let Some(line) = wanted
                .iter()
                .find(|line| line.0 == app && line.1 == name)
                .cloned()
            {
                let is_same = parsed(old).is_some_and(|found| found == [Ok(line.clone())]);
                out.push((
                    Some(place),
                    if is_same { old.into() } else { written(&line) },
                ));
                wanted.remove(&line);
            }
        }
        for line in wanted {
            let place = (line.0.clone(), line.1.clone());
            let after = out
                .iter()
                .rposition(|(other, _)| other.as_ref().is_some_and(|other| *other < place));
            let before = out.iter().position(|(other, _)| other.is_some());
            let at = after.map(|at| at + 1).or(before).unwrap_or(out.len());
            out.insert(at, (Some(place), written(&line)));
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
        match !self.unsure.is_empty() || parsed(&new).is_some() {
            true => new,
            false => Answers {
                unsure: BTreeSet::new(),
                ..self.clone()
            }
            .write(""),
        }
    }
}

fn key(text: &str) -> String {
    toml_edit::Key::new(text).display_repr().into_owned()
}

fn written((app, name, value): &Line) -> String {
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
        Item::from(toml_edit::Value::from(value.as_str()))
    )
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
    let doc: DocumentMut = format!("{key} = \"\"").parse().ok()?;
    let mut found = Vec::new();
    entries(doc.as_table(), &mut Vec::new(), &mut found);
    let (app, name, _) = found.pop()?.ok()?;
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
    // What was named by hand matters more than the rows of the first window.
    names.sort_by_key(|name| (*name != "everything", !name.contains(' ')));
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
    /// `None` if a side is no text.
    pub(crate) fn of(store: &Store, name: &Name, old: &Tree, new: &Tree) -> Option<Both> {
        let text = |tree: &Tree| match tree.get(name) {
            None => Some(String::new()),
            Some(entry) if entry.kind != Kind::Link => store.text(name, entry).ok(),
            Some(_) => None,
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
        !self.old.unsure.is_empty() || !self.new.unsure.is_empty()
    }

    pub(crate) fn differences(&self) -> Vec<(String, Difference)> {
        let ids: BTreeSet<&String> = self.old.apps.keys().chain(self.new.apps.keys()).collect();
        let none = Lines::new();
        let of = |answers: &Answers, id: &String| answers.apps.get(id).unwrap_or(&none).clone();
        let sides = ids
            .into_iter()
            .map(|id| (id, of(&self.old, id), of(&self.new, id)));
        // Nothing happens to an app whose lines can no longer be read.
        let news = sides.filter(|(id, old, new)| old != new && !self.new.unsure.contains(*id));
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

    fn ids(answers: &Answers) -> Vec<&str> {
        answers.apps.keys().map(String::as_str).collect()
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
    fn a_line_that_cant_be_read_takes_only_its_app_along() {
        for (broken, left) in [
            (
                "app.blender.folder.\"~/a = \"no\"",
                vec!["", "org.gimp.GIMP"],
            ),
            (
                "app.blender.folder.\"~/a\" = \"maybe\"",
                vec!["", "org.gimp.GIMP"],
            ),
            ("app.blender.internet = \"yes\"", vec!["", "org.gimp.GIMP"]),
            ("app.blender.folder = [\"~\"]", vec!["", "org.gimp.GIMP"]),
            ("all-apps.camera = off", vec!["blender", "org.gimp.GIMP"]),
            // Below the last line.
            (">>>>>>> theirs", vec!["", "blender"]),
        ] {
            let answers = Answers::read(&format!("{TEXT}{broken}\n"));
            assert_eq!(ids(&answers), left, "{broken}");
        }
        assert_eq!(ids(&Answers::read("\0\u{1}[[[")), [""; 0]);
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
    }
}
