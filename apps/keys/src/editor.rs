//! The window that makes an entry or changes one.
//!
//! **A secret comes in here only when somebody wants to see it.** Until then its field has dots that stand for nothing, and what is typed over
//! them takes its place. The log says which one was looked at.
//!
//! What is half typed goes to the service when it is about to be locked, and a few seconds after each change. It is sealed there, and it is
//! here again afterwards.

use crate::app::{Own, SECRET, own};
use crate::part::Msg;
use crate::rows;
use crate::when;
use doma_guard::clean;
use doma_keys::{
    Code, Details, Id, Kind, NewEntry, PasskeyRow, Reason, Recipe, Refusal, Reply, Request, Row,
    Secret, field, generate, github, is_secret,
};
use doma_toolkit::*;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use zeroize::Zeroizing;

pub const WINDOW: &str = "keys.editor";
const START: &str = "keys.editor.";
/// The menu of **Add**.
pub const ADD: &str = "keys.editor.add";
/// The menu beside **New**.
pub const NEW: &str = "keys.editor.new";
pub const GENERATOR: &str = "keys.editor.generator";
/// The button beside a passkey, with its place behind.
const PASSKEY: &str = "passkey.";
/// Stands for a secret that nobody has looked at. No password has this letter, and the field shows a dot for it as for every other.
const DOT: char = '\u{e000}';

/// One field of the entry.
#[derive(Debug, Clone)]
struct Line {
    /// Stays the same while the window is open.
    number: u32,
    /// The name of the field, or what stands before its own part: `password`, `website`, `env/`.
    base: String,
    /// The name of a value: `DATABASE_URL`. Empty where the field has a name for everybody.
    label: String,
    /// The field that it was. `None` for a new one.
    was: Option<String>,
    /// `None`: a secret as it was, which this window doesn't know.
    now: Option<Secret>,
    /// What it was, if that is known.
    before: Option<Secret>,
    /// A secret that can be read.
    shows: bool,
}

impl Line {
    /// Whether it is called as it was. An import has names with a space at the end, and that is no other name.
    fn has_its_name(&self) -> bool {
        let was = self.was.as_deref().map(taken_apart);
        was.is_some_and(|(_, label)| label == self.label)
    }

    /// The name of a value as the entry has it, or as somebody has typed it. `None` without one.
    fn own_label(&self) -> Option<&str> {
        match self.has_its_name() {
            true => Some(&self.label),
            false => Some(self.label.trim()).filter(|label| !label.is_empty()),
        }
    }

    fn takes_its_name_back(&mut self) {
        if let Some(was) = &self.was {
            (_, self.label) = taken_apart(was);
        }
    }
}

/// How a new token is used, in the words of the drop-down, the name by which its program finds it, its server, and what it is called.
const USES: [(&str, &str, &str, &str); 3] = [
    ("Another program or server", "", "", ""),
    ("gh, at GitHub", github::TOKEN, "api.github.com", "gh"),
    (
        "Cargo, to publish at crates.io",
        "cargo:crates-io",
        "crates.io",
        "crates.io",
    ),
];

pub struct Editor {
    /// `None`: it is new.
    id: Option<Id>,
    pub kind: Kind,
    lines: Vec<Line>,
    /// Fields that somebody has taken away.
    removed: BTreeSet<String>,
    last: u32,
    /// For a new token: the place in [`USES`].
    use_: usize,
    /// For a new SSH key: the service makes one, and nobody ever sees it.
    makes: bool,
    problem: Option<(Option<u32>, String)>,
    /// Why the service can't keep what is half typed.
    not_kept: Option<String>,
    /// The service is at work, and nothing can be typed.
    pub saving: bool,
    /// Another entry has the same origin and another value.
    pub replaces: bool,
    /// Secrets that are on their way, whose lines have a new name.
    waits: BTreeSet<u32>,
    /// How a program finds it, for an entry that is there.
    from: String,
    /// Those of a login that is there. They can only go.
    passkeys: Vec<PasskeyRow>,
    /// What 1Password gets of it, for a login that is new.
    pub goes_to: Option<String>,
}

/// What it said to the main window after an event.
pub enum Wish {
    Nothing,
    /// Something is different, so it has to be kept.
    Changed,
    Cancel,
    Generator,
}

/// How the service gets half of an entry to keep. The other way round it can be from another version.
#[derive(Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
struct Draft {
    id: Option<Id>,
    kind: String,
    lines: Vec<DraftLine>,
    removed: BTreeSet<String>,
    use_: usize,
    makes: bool,
    from: String,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
struct DraftLine {
    base: String,
    label: String,
    was: Option<String>,
    now: Option<Secret>,
    before: Option<Secret>,
}

fn has_label(base: &str) -> bool {
    [field::VALUE, field::HIDDEN, field::MORE].contains(&base)
}

/// Those of which an entry can have several with a number: `website`, `website 2`.
fn is_numbered(base: &str) -> bool {
    [field::WEBSITE, field::TAG].contains(&base)
}

/// Its own part comes off: `env/PORT`, `website 2`.
fn taken_apart(name: &str) -> (String, String) {
    for base in [field::VALUE, field::HIDDEN, field::MORE] {
        if let Some(label) = name.strip_prefix(base) {
            return (base.into(), label.into());
        }
    }
    for base in [field::WEBSITE, field::TAG] {
        let number = name
            .strip_prefix(base)
            .and_then(|rest| rest.strip_prefix(' '));
        if number.is_some_and(|number| number.parse::<u32>().is_ok()) {
            return (base.into(), String::new());
        }
    }
    (name.into(), String::new())
}

/// What this window has no line for, because it belongs to something else.
fn is_elsewhere(name: &str) -> bool {
    let own = [
        field::FROM,
        // It says that others can change the entry, and nobody may take that away.
        field::SHARED,
        field::SIGNS,
        field::ASKS,
        field::WAS,
        field::WAS_IN,
        field::PUBLIC_KEY,
        field::PRIVATE_KEY,
        field::NEW_PASSWORD,
        field::APP,
        field::ATTRIBUTES,
        field::CONTENT_TYPE,
    ];
    own.contains(&name) || name.starts_with(field::PASSKEY) || name.starts_with(field::WAS_IN)
}

/// The fields that each kind has a line for, also while they are empty.
fn usual(kind: &Kind, is_new: bool) -> &'static [&'static str] {
    match kind {
        Kind::Login => &[
            field::TITLE,
            field::WEBSITE,
            field::USER,
            field::PASSWORD,
            field::CODE,
            field::NOTE,
        ],
        Kind::SshKey if is_new => &[
            field::TITLE,
            field::PRIVATE_KEY,
            field::WEBSITE,
            field::USER,
            field::NOTE,
        ],
        Kind::SshKey => &[field::TITLE, field::WEBSITE, field::USER, field::NOTE],
        Kind::Token => &[
            field::TITLE,
            field::WEBSITE,
            field::TOKEN,
            field::ENDS,
            field::NOTE,
        ],
        Kind::Project => &[field::TITLE, field::FOLDER, field::NOTE],
        Kind::Note => &[field::TITLE, field::NOTE],
        Kind::App | Kind::Other(_) => &[field::TITLE],
    }
}

/// In several lines, if somebody can read it.
fn is_long(kind: &Kind, base: &str) -> bool {
    match base {
        field::NOTE | field::PRIVATE_KEY => true,
        field::FILE => *kind == Kind::Note,
        _ => false,
    }
}

impl Editor {
    pub fn new(kind: Kind) -> Editor {
        let mut editor = Editor::empty(None, kind);
        for name in usual(&editor.kind.clone(), true) {
            editor.add(name, "");
        }
        if editor.kind == Kind::Project {
            editor.add(field::VALUE, "");
        }
        editor.makes = editor.kind == Kind::SshKey;
        editor
    }

    /// Changes this one. The secrets in it stay with the service. Only a note comes along at once, because it is nothing else.
    pub fn of(details: &Details, cx: &mut Cx<Msg>) -> Editor {
        let kind = details.row.kind.clone();
        let mut editor = Editor::empty(Some(details.row.id.clone()), kind.clone());
        editor.from = details.row.from.clone();
        editor.passkeys = details.row.passkeys.clone();
        let there = rows::in_order(&kind, &details.fields);
        let there = there.into_iter().filter(|field| !is_elsewhere(&field.name));
        let mut there: Vec<&doma_keys::Field> = there.collect();
        for name in usual(&kind, false) {
            let (mut own, rest): (Vec<_>, Vec<_>) = there
                .into_iter()
                .partition(|field| taken_apart(&field.name).0 == *name);
            there = rest;
            if own.is_empty() {
                editor.add(name, "");
            }
            for field in own.drain(..) {
                editor.take(field);
            }
        }
        // What an import has brought, and what a newer Doma knows.
        there.into_iter().for_each(|field| editor.take(field));
        // The name first, then what the kind usually has, and the note at the end.
        let is_note = |line: &Line| kind != Kind::Note && line.base == field::NOTE;
        editor.lines.sort_by_key(is_note);
        if kind == Kind::Note
            && let Some(line) = editor.lines.iter().find(|line| line.base == field::NOTE)
            && line.now.is_none()
        {
            let number = line.number;
            editor.ask_for(number, cx);
        }
        editor
    }

    fn empty(id: Option<Id>, kind: Kind) -> Editor {
        Editor {
            id,
            kind,
            lines: Vec::new(),
            removed: BTreeSet::new(),
            last: 0,
            use_: 0,
            makes: false,
            problem: None,
            not_kept: None,
            saving: false,
            replaces: false,
            waits: BTreeSet::new(),
            from: String::new(),
            passkeys: Vec::new(),
            goes_to: None,
        }
    }

    fn take(&mut self, field: &doma_keys::Field) {
        let (base, label) = taken_apart(&field.name);
        let value = field.value.as_deref().map(Secret::new);
        self.last += 1;
        self.lines.push(Line {
            number: self.last,
            base,
            label,
            was: Some(field.name.clone()),
            now: value.clone(),
            before: value,
            shows: false,
        });
    }

    /// A new line, before the note.
    fn add(&mut self, base: &str, label: &str) -> u32 {
        self.last += 1;
        let line = Line {
            number: self.last,
            base: base.into(),
            label: label.into(),
            was: None,
            now: Some(Secret::default()),
            before: None,
            shows: false,
        };
        let is_note = |line: &Line| line.base == field::NOTE && self.kind != Kind::Note;
        let at = self.lines.iter().position(is_note);
        self.lines.insert(at.unwrap_or(self.lines.len()), line);
        self.last
    }

    fn line(&self, number: u32) -> Option<&Line> {
        self.lines.iter().find(|line| line.number == number)
    }

    fn line_mut(&mut self, number: u32) -> Option<&mut Line> {
        self.lines.iter_mut().find(|line| line.number == number)
    }

    fn of_base(&self, base: &str) -> Option<&Line> {
        self.lines.iter().find(|line| line.base == base)
    }

    fn text(&self, base: &str) -> &str {
        let line = self.of_base(base).and_then(|line| line.now.as_ref());
        line.map_or("", |text| text.reveal().trim())
    }

    pub fn id(&self) -> Option<&Id> {
        self.id.as_ref()
    }

    /// `Edit login`, or `New login`. **Never the name of the entry:** every program of the owner can ask for the titles of all windows.
    pub fn title(&self) -> String {
        let does = if self.id.is_some() { "Edit" } else { "New" };
        let kind = rows::a(&self.kind);
        let kind = kind.split_once(' ').map_or(kind, |(_, kind)| kind);
        format!("{does} {kind}")
    }

    /// What a question calls it.
    pub fn name(&self) -> String {
        match clean(self.text(field::TITLE), 60) {
            name if name.is_empty() => self.title(),
            name => name,
        }
    }

    // --- What came of it --------------------------------------------------------------------------------------------------

    /// The name of the field for each line that has something, in the order of the window: `website`, `website 2`.
    fn names(&self) -> Vec<(String, &Line)> {
        let mut count: BTreeMap<&str, u32> = BTreeMap::new();
        let mut names = Vec::new();
        for line in &self.lines {
            let is_as_it_was =
                line.was.is_some() && (line.now.is_none() || line.now == line.before);
            let is_empty = line
                .now
                .as_ref()
                .is_some_and(|now| now.reveal().trim().is_empty());
            let label = line.own_label();
            if !is_as_it_was && is_empty || has_label(&line.base) && label.is_none() {
                continue;
            }
            let name = match &*line.base {
                base if has_label(base) => format!("{base}{}", label.unwrap_or_default()),
                base if is_numbered(base) => {
                    let count = count.entry(base).or_default();
                    *count += 1;
                    match *count {
                        1 => base.to_owned(),
                        number => format!("{base} {number}"),
                    }
                }
                base => base.to_owned(),
            };
            names.push((name, line));
        }
        names
    }

    fn value(&self, line: &Line) -> Secret {
        let text = line.now.clone().unwrap_or_default();
        if line.base == field::FOLDER {
            return Secret::new(folder_of(text.reveal()));
        }
        match is_secret(&self.kind, &line.base) || is_long(&self.kind, &line.base) {
            true => text,
            // Somebody has pasted it with a space.
            false => Secret::new(text.reveal().trim()),
        }
    }

    /// What the service has to do, for an entry that is there.
    fn changes(&self) -> Vec<(String, Option<Secret>)> {
        let names = self.names();
        let mut changes = Vec::new();
        let was = self.lines.iter().filter_map(|line| line.was.clone());
        for gone in was.chain(self.removed.iter().cloned()) {
            if !names.iter().any(|(name, _)| *name == gone) {
                changes.push((gone, None));
            }
        }
        for (name, line) in names {
            let is_same =
                line.was.as_ref() == Some(&name) && (line.now.is_none() || line.now == line.before);
            if !is_same {
                changes.push((name, Some(self.value(line))));
            }
        }
        // A project that has moved belongs to its new folder. Otherwise the next `.env` of the old one would end up in here.
        let folder = self
            .of_base(field::FOLDER)
            .filter(|_| self.kind == Kind::Project);
        if let Some(line) = folder
            && let Some(before) = &line.before
            && let new = folder_of(self.text(field::FOLDER))
            && new != before.reveal()
            && let Some(rest) = self.from.strip_prefix("project:")
            && let Some(rest) = rest.strip_prefix(before.reveal())
            && (rest.is_empty() || rest.starts_with('/'))
        {
            let from = Secret::new(format!("project:{new}{rest}"));
            changes.push((field::FROM.into(), Some(from)));
        }
        changes
    }

    /// Whether something would be lost with the window.
    pub fn is_changed(&self) -> bool {
        match self.id {
            Some(_) => !self.changes().is_empty(),
            None => !self.names().is_empty(),
        }
    }

    fn wrong(&self) -> Option<(Option<u32>, String)> {
        let at = |base: &str, why: &str| {
            let number = self.of_base(base).map(|line| line.number);
            Some((number, why.to_owned()))
        };
        if self.text(field::TITLE).is_empty() {
            return at(field::TITLE, "It needs a name.");
        }
        let main = match self.kind {
            Kind::Token => Some((field::TOKEN, "The token itself is missing.")),
            Kind::Note => Some((field::NOTE, "There is nothing in it yet.")),
            Kind::SshKey if self.id.is_none() && !self.makes => {
                Some((field::PRIVATE_KEY, "The key itself is missing."))
            }
            Kind::Project => Some((field::FOLDER, "It needs the folder of the project.")),
            _ => None,
        };
        if let Some((base, why)) = main
            && let Some(line) = self.of_base(base)
            && line
                .now
                .as_ref()
                .is_some_and(|now| now.reveal().trim().is_empty())
        {
            return at(base, why);
        }
        let ends = self.text(field::ENDS);
        if !ends.is_empty() && ends.parse::<jiff::civil::Date>().is_err() {
            return at(field::ENDS, "Write the day like this: 2027-01-31.");
        }
        let code = self
            .of_base(field::CODE)
            .filter(|line| line.now != line.before);
        if let Some(code) = code
            .and_then(|line| line.now.as_ref())
            .filter(|now| !now.is_empty())
            && let Err(why) = Code::parse(code.reveal())
        {
            return at(field::CODE, why);
        }
        let mut names = BTreeSet::new();
        for line in &self.lines {
            let own = Some(line.number);
            let is_empty = line.now.as_ref().is_some_and(Secret::is_empty);
            let is_new = !line.has_its_name();
            let label = line.own_label().unwrap_or_default();
            if line.base == field::VALUE && is_new && !label.is_empty() && !is_a_name(label) {
                let why =
                    "The name of a value has only letters, digits and _, such as DATABASE_URL.";
                return Some((own, why.into()));
            }
            if has_label(&line.base) && label.is_empty() && !is_empty {
                return Some((own, "This value needs a name.".into()));
            }
            if has_label(&line.base) && !label.is_empty() && !names.insert((&line.base, label)) {
                return Some((
                    own,
                    format!("There are two with the name {}.", clean(label, 40)),
                ));
            }
        }
        None
    }

    /// Whoever saves it asks for this. `Err` if something is missing, and then the window says what.
    pub fn save(&mut self) -> Option<Save> {
        self.problem = self.wrong();
        if self.problem.is_some() || self.saving || !self.waits.is_empty() {
            return None;
        }
        self.saving = true;
        let Some(id) = &self.id else {
            return Some(self.save_new());
        };
        let changes = self.changes();
        Some(match changes.is_empty() {
            true => Save::Nothing,
            false => Save::Change(id.clone(), changes),
        })
    }

    fn save_new(&self) -> Save {
        let fields = self.names().into_iter();
        let fields: Vec<(String, Secret)> = fields
            .map(|(name, line)| (name, self.value(line)))
            .collect();
        if self.kind == Kind::SshKey && self.makes {
            let title = self.text(field::TITLE).to_owned();
            let is_more = |(name, _): &(String, Secret)| {
                ![field::TITLE, field::PRIVATE_KEY].contains(&name.as_str())
            };
            let more = fields.into_iter().filter(is_more);
            return Save::Make(
                title,
                more.map(|(name, value)| (name, Some(value))).collect(),
            );
        }
        let mut entry = NewEntry::new(self.kind.clone(), "");
        for (name, value) in fields {
            entry = entry.with_secret(&name, value);
        }
        entry = match self.kind {
            Kind::Token => entry.with(field::FROM, USES[self.use_].1),
            Kind::Project => {
                let folder = folder_of(entry.plain(field::FOLDER)).to_owned();
                entry.with(field::FROM, &format!("project:{folder}"))
            }
            _ => entry,
        };
        Save::New(entry, self.replaces)
    }

    /// The service has made the key, and what belongs to it wasn't kept. So the next **Save** changes that one and makes no other.
    pub fn is_made(&mut self, id: Id, why: &Refusal) {
        self.id = Some(id);
        self.makes = false;
        self.lines.retain(|line| line.base != field::PRIVATE_KEY);
        self.refused(why);
    }

    /// The service has sealed what is half typed, or it can't.
    pub fn is_kept(&mut self, kept: Result<(), Refusal>) {
        self.not_kept = match kept {
            Err(Refusal::Other(why)) => Some(why),
            // While it is locked or gone, the main window says so.
            _ => None,
        };
    }

    /// Nobody sees a secret in here any more, and what was typed stays.
    pub fn hide(&mut self) {
        self.lines.iter_mut().for_each(|line| line.shows = false);
    }

    /// It didn't work, and what was typed stays.
    pub fn refused(&mut self, why: &Refusal) {
        self.saving = false;
        self.problem = Some((None, why.to_string()));
    }

    // --- What somebody does --------------------------------------------------------------------------------------------------

    fn ask_for(&mut self, number: u32, cx: &mut Cx<Msg>) {
        let (Some(id), Some(line)) = (self.id.clone(), self.line(number)) else {
            return;
        };
        let Some(field) = line.was.clone() else {
            return;
        };
        let ask = Request::Show {
            id: id.clone(),
            field,
            since: None,
            why: Reason::Edit,
        };
        own(cx, ask, move |answer| {
            let value = match answer {
                Ok(Reply::Secret(value)) => Ok(value),
                Ok(_) => Err(Refusal::NotKnown),
                Err(why) => Err(why),
            };
            Own::Editor { id, number, value }
        });
    }

    /// The value that [`Editor::ask_for`] wanted.
    pub fn came(&mut self, id: &Id, number: u32, value: Result<Secret, Refusal>) {
        if self.id.as_ref() != Some(id) {
            return;
        }
        let is_waiting = self.waits.remove(&number);
        match value {
            Ok(value) => {
                let Some(line) = self.line_mut(number) else {
                    return;
                };
                line.before = Some(value.clone());
                // Somebody may have typed another one meanwhile.
                line.now.get_or_insert(value);
                line.shows |= !is_waiting;
            }
            Err(why) => {
                // Nobody here knows the value, so it can't go along to another name.
                if let Some(line) = self.line_mut(number).filter(|line| line.now.is_none()) {
                    line.takes_its_name_back();
                }
                self.problem = Some((Some(number), why.to_string()));
            }
        }
    }

    /// A new password, from here or from the generator.
    pub fn made(&mut self, password: Secret) -> bool {
        let base = [field::PASSWORD, field::TOKEN];
        let line = self
            .lines
            .iter_mut()
            .find(|line| base.contains(&&*line.base));
        let Some(line) = line else { return false };
        line.now = Some(password);
        line.shows = true;
        true
    }

    fn remove(&mut self, number: u32) {
        let Some(at) = self.lines.iter().position(|line| line.number == number) else {
            return;
        };
        let line = self.lines.remove(at);
        self.removed.extend(line.was);
    }

    /// The values of a whole `.env`.
    fn paste_env(&mut self, text: &str) {
        let read = doma_key_import::env("", text);
        let mut fields = read.entries.into_iter().flat_map(|entry| entry.fields);
        let mut any = false;
        for (name, value) in fields.by_ref() {
            let Some(label) = name.strip_prefix(field::VALUE) else {
                continue;
            };
            any = true;
            let there = self
                .lines
                .iter()
                .find(|line| line.base == field::VALUE && line.label == label)
                .map(|line| line.number);
            let number = there.unwrap_or_else(|| self.add(field::VALUE, label));
            if let Some(line) = self.line_mut(number) {
                line.now = Some(value);
            }
        }
        // The empty line that it began with.
        self.lines.retain(|line| {
            !any || line.base != field::VALUE || !line.label.is_empty() || line.was.is_some()
        });
        self.problem = (!any).then(|| (None, "There is no .env on the clipboard.".to_owned()));
    }

    pub fn event(&mut self, event: Event, cx: &mut Cx<Msg>) -> Wish {
        if self.saving {
            return Wish::Nothing;
        }
        let Some(id) = event.id.strip_prefix(START) else {
            return match event.what {
                What::Close | What::Cancel => Wish::Cancel,
                _ => Wish::Nothing,
            };
        };
        match (id, event.what) {
            ("cancel", What::Activate) | (_, What::Cancel) => return Wish::Cancel,
            ("generator", What::Activate) => return Wish::Generator,
            // The whole button opens its menu, and not only the arrow.
            ("add", What::Activate) => {
                cx.open_menu(WINDOW, ADD);
                return Wish::Nothing;
            }
            ("add-value", What::Activate) => {
                let number = self.add(field::VALUE, "");
                cx.focus(WINDOW, format!("{START}line.{number}.label"));
            }
            (
                "add-website" | "add-tag" | "add-code" | "add-hidden" | "add-more",
                What::Activate,
            ) => {
                let base = match id {
                    "add-website" => field::WEBSITE,
                    "add-tag" => field::TAG,
                    "add-code" => field::CODE,
                    "add-hidden" => field::HIDDEN,
                    _ => field::MORE,
                };
                let number = self.add(base, "");
                if let Some(line) = self.line(number) {
                    let part = if has_label(base) { ".label" } else { "" };
                    cx.focus(WINDOW, format!("{}{part}", self.id_of(line)));
                }
            }
            ("paste-env", What::Activate) => {
                cx.paste(WINDOW, format!("{START}paste-env"));
                return Wish::Nothing;
            }
            ("paste-env", What::Paste(text)) => {
                let text = Zeroizing::new(text);
                self.paste_env(&text);
            }
            ("makes", What::Change(Value::Bool(true))) => self.makes = true,
            ("has-one", What::Change(Value::Bool(true))) => self.makes = false,
            ("use", What::Change(Value::Choice(at))) if at < USES.len() => {
                let before = USES[self.use_];
                self.use_ = at;
                for (base, old, new) in [
                    (field::WEBSITE, before.2, USES[at].2),
                    (field::TITLE, before.3, USES[at].3),
                ] {
                    // What somebody has typed stays.
                    if self.text(base) == old
                        && let Some(line) = self.lines.iter_mut().find(|line| line.base == base)
                    {
                        line.now = Some(Secret::new(new));
                    }
                }
            }
            (id, What::Activate) if id.starts_with(PASSKEY) => {
                let at = id[PASSKEY.len()..].parse::<usize>().ok();
                let Some(passkey) = at.and_then(|at| self.passkeys.get(at)) else {
                    return Wish::Nothing;
                };
                let name = format!("{}{}", field::PASSKEY, passkey.number);
                if !self.removed.remove(&name) {
                    self.removed.insert(name);
                }
            }
            (id, what) => return self.line_event(id, what, cx),
        }
        Wish::Changed
    }

    fn line_event(&mut self, id: &str, what: What, cx: &mut Cx<Msg>) -> Wish {
        let found = self.lines.iter().find_map(|line| {
            let own = self.id_of(line);
            let own = own.strip_prefix(START)?;
            let part = id.strip_prefix(own)?;
            let part = if part.is_empty() {
                part
            } else {
                part.strip_prefix('.')?
            };
            Some((line.number, part.to_owned()))
        });
        let Some((number, part)) = found else {
            return Wish::Nothing;
        };
        let Some(line) = self.line_mut(number) else {
            return Wish::Nothing;
        };
        match (&*part, what) {
            ("", What::Change(Value::Text(text))) => {
                let text = match line.now {
                    Some(_) => Secret::new(text),
                    // Typed over the dots, before them or behind them.
                    None => {
                        let text = Zeroizing::new(text);
                        let typed = text.chars().filter(|letter| *letter != DOT);
                        Secret::new(typed.collect::<String>())
                    }
                };
                line.now = Some(text);
            }
            ("label", What::Change(Value::Text(text))) => {
                line.label = text;
                // Its value goes along to the new name, and for that it has to be known.
                if line.now.is_none() && self.waits.insert(number) {
                    self.ask_for(number, cx);
                }
            }
            ("show", What::Activate) => match line.now {
                Some(_) => {
                    line.shows = !line.shows;
                    return Wish::Nothing;
                }
                None => {
                    self.ask_for(number, cx);
                    return Wish::Nothing;
                }
            },
            ("remove", What::Activate) => self.remove(number),
            ("new", What::Activate) => match generate(&Recipe::default()) {
                Ok(password) => {
                    self.made(password);
                }
                Err(why) => self.problem = Some((Some(number), why.to_string())),
            },
            _ => return Wish::Nothing,
        }
        if self
            .problem
            .as_ref()
            .is_some_and(|(at, _)| at.is_none_or(|at| at == number))
        {
            self.problem = None;
        }
        Wish::Changed
    }

    pub fn menu(&self, id: &str) -> Vec<MenuItem> {
        let item = |what: &str, words: &str| MenuItem::new(format!("{START}{what}"), words);
        match id {
            ADD => {
                let has_code = self.of_base(field::CODE).is_some();
                let is_login = self.kind == Kind::Login;
                let code = (is_login && !has_code).then(|| item("add-code", "One-time code"));
                let more = [
                    item("add-tag", "Tag"),
                    item("add-hidden", "Hidden value"),
                    item("add-more", "Other value"),
                ];
                let site = match self.kind {
                    Kind::SshKey | Kind::Token => Some(item("add-website", "Server")),
                    Kind::Login => Some(item("add-website", "Website")),
                    _ => None,
                };
                site.into_iter().chain(code).chain(more).collect()
            }
            id if id.ends_with(".new") => vec![
                MenuItem::new(id, "New password").bold(),
                item("generator", "Choose length and signs..."),
            ],
            _ => Vec::new(),
        }
    }

    // --- While it is locked ---------------------------------------------------------------------------------------------------

    /// What is half typed, for the service to seal. `None` if nothing is.
    pub fn draft(&self) -> Option<Secret> {
        if !self.is_changed() {
            return None;
        }
        let line = |line: &Line| DraftLine {
            base: line.base.clone(),
            label: line.label.clone(),
            was: line.was.clone(),
            now: line.now.clone(),
            before: line.before.clone(),
        };
        let draft = Draft {
            id: self.id.clone(),
            kind: self.kind.as_str().into(),
            lines: self.lines.iter().map(line).collect(),
            removed: self.removed.clone(),
            use_: self.use_,
            makes: self.makes,
            from: self.from.clone(),
        };
        written(&draft).ok()
    }

    /// The other way round. `there` are the entries: one that has gone meanwhile can't be changed any more, and becomes a new one.
    pub fn from_draft(text: &Secret, there: &[Row]) -> Option<Editor> {
        let draft: Draft = serde_json::from_str(text.reveal()).ok()?;
        let there = there
            .iter()
            .filter(|row| row.deleted.is_none())
            .find(|row| Some(&row.id) == draft.id.as_ref());
        let id = there.map(|row| row.id.clone());
        let is_new = id.is_none();
        let mut editor = Editor::empty(id, Kind::parse(&draft.kind));
        for line in draft.lines {
            editor.last += 1;
            // A secret that this window had never seen went with its entry.
            if is_new && line.now.is_none() {
                continue;
            }
            let mut line = Line {
                number: editor.last,
                base: line.base,
                label: line.label,
                was: line.was.filter(|_| !is_new),
                now: line.now,
                before: line.before,
                shows: false,
            };
            if line.now.is_none() {
                line.takes_its_name_back();
            }
            editor.lines.push(line);
        }
        editor.from = draft.from;
        editor.passkeys = there.map_or_else(Vec::new, |row| row.passkeys.clone());
        editor.removed = draft.removed;
        editor.use_ = draft.use_.min(USES.len() - 1);
        editor.makes = draft.makes;
        (!editor.lines.is_empty()).then_some(editor)
    }
}

/// How [`Editor::save`] is done.
pub enum Save {
    Nothing,
    New(NewEntry, bool),
    /// A new SSH key with this name, and what belongs to it.
    Make(String, Vec<(String, Option<Secret>)>),
    Change(Id, Vec<(String, Option<Secret>)>),
}

/// As JSON, without leaving a copy anywhere: its length is known before the memory for it is there.
fn written(draft: &Draft) -> serde_json::Result<Secret> {
    struct Count(usize);
    impl Write for Count {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0 += bytes.len();
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut count = Count(0);
    serde_json::to_writer(&mut count, draft)?;
    let mut text = Zeroizing::new(Vec::with_capacity(count.0));
    serde_json::to_writer(&mut *text, draft)?;
    let text = String::from_utf8(std::mem::take(&mut *text));
    Ok(Secret::new(text.expect("JSON is text")))
}

/// Without the line at its end, as an import writes it.
fn folder_of(text: &str) -> &str {
    let text = text.trim();
    match text.trim_end_matches('/') {
        "" => text,
        folder => folder,
    }
}

fn is_a_name(text: &str) -> bool {
    let begins = text.starts_with(|one: char| one.is_ascii_alphabetic() || one == '_');
    begins
        && text
            .chars()
            .all(|one| one.is_ascii_alphanumeric() || one == '_')
}

// --- How it looks -------------------------------------------------------------------------------------------------------------

pub fn spec(editor: &Editor) -> WindowSpec {
    let sizes = &Look::built_in().size.keys;
    WindowSpec::dialog(WINDOW, editor.title(), crate::view::MAIN, sizes.editor)
}

fn label_of(kind: &Kind, base: &str) -> &'static str {
    match base {
        field::TITLE => "Name:",
        field::WEBSITE if *kind == Kind::Login => "Website:",
        field::WEBSITE => "Server:",
        field::USER => "User name:",
        field::PASSWORD => "Password:",
        field::CODE => "One-time code:",
        field::TOKEN => "Token:",
        field::ENDS => "Ends on:",
        field::PRIVATE_KEY => "Private key:",
        field::FOLDER => "Folder:",
        field::NOTE if *kind == Kind::Note => "Text:",
        field::NOTE => "Note:",
        field::TAG => "Tag:",
        field::FILE => "File:",
        _ => "",
    }
}

fn hint_of(kind: &Kind, base: &str) -> &'static str {
    match (base, kind) {
        (field::WEBSITE, Kind::Login) => "https://",
        (field::WEBSITE, Kind::SshKey) => "github.com, or the address of a server",
        (field::WEBSITE, _) => "The server that takes it",
        (field::USER, Kind::SshKey) => "git, or your name on that server",
        (field::CODE, _) => "What the site shows as a key or an address",
        (field::ENDS, _) => "2027-01-31, or nothing",
        (field::FOLDER, _) => "~/Projects/shop",
        (field::PRIVATE_KEY, _) => "-----BEGIN OPENSSH PRIVATE KEY-----",
        _ => "",
    }
}

impl Editor {
    /// Whether it is the one that every entry of this kind has, and not another website.
    fn is_usual(&self, line: &Line) -> bool {
        let first = self.of_base(&line.base).map(|line| line.number);
        usual(&self.kind, self.id.is_none()).contains(&&*line.base) && first == Some(line.number)
    }

    /// `keys.editor.password`, and with a number for what isn't in every entry.
    fn id_of(&self, line: &Line) -> String {
        match self.is_usual(line) {
            true => format!("{START}{}", line.base),
            false => format!("{START}line.{}", line.number),
        }
    }

    /// Where something is missing, for the keyboard.
    pub fn wrong_field(&self) -> Option<String> {
        let (number, _) = self.problem.as_ref()?;
        let line = self.line((*number)?)?;
        // It is always the name that is wrong with one of these.
        let part = if has_label(&line.base) { ".label" } else { "" };
        Some(format!("{}{part}", self.id_of(line)))
    }

    fn field(&self, line: &Line, cx: &ViewCx) -> View {
        let sizes = &cx.look().size.keys;
        let id = self.id_of(line);
        let is_hidden = is_secret(&self.kind, &line.base) && self.kind != Kind::Note;
        let is_wrong = self
            .problem
            .as_ref()
            .is_some_and(|(at, _)| *at == Some(line.number));
        let name = match label_of(&self.kind, &line.base).trim_end_matches(':') {
            "" => clean(&line.label, 40),
            name => name.to_owned(),
        };
        let hint = hint_of(&self.kind, &line.base);
        let is_first = line.base == field::TITLE && self.text(field::TITLE).is_empty();
        let done = |view: View| {
            let view = view
                .name(name.as_str())
                .invalid(is_wrong)
                .disabled(self.saving);
            view.min_width(40.0)
                .grow()
                .when(is_first, View::first_focus)
        };
        let text = line.now.as_ref().map(Secret::reveal);
        if is_long(&self.kind, &line.base) {
            let height = match self.kind == Kind::Note {
                true => sizes.long,
                false => sizes.note,
            };
            let area = text_area(id, text.unwrap_or_default()).hint(hint);
            let area = done(area.bar_when_needed())
                .share(0.0)
                .height(height)
                .disabled(self.saving || text.is_none())
                .on_purpose(Flaw::Crooked);
            // As wide as the fields above it.
            return column([area]).align(Align::Stretch).grow();
        }
        match text {
            Some(text) if !is_hidden || line.shows => done(text_field(id, text).hint(hint)),
            Some(text) => done(password_field(id, text).hint(hint)),
            None => {
                let dots: String = std::iter::repeat_n(DOT, SECRET).collect();
                done(password_field(id, dots).click_selects_all())
            }
        }
    }

    fn row(&self, line: &Line, cx: &ViewCx) -> [View; 2] {
        let sizes = &cx.look().size.keys;
        let id = self.id_of(line);
        let small = |what: &str, words: &str| {
            let button = button(format!("{id}.{what}"), words).compact();
            button.width(sizes.button).rigid().disabled(self.saving)
        };
        let is_hidden = is_secret(&self.kind, &line.base) && !is_long(&self.kind, &line.base);
        let is_empty = line.now.as_ref().is_some_and(Secret::is_empty);
        let mut parts = vec![self.field(line, cx)];
        if is_hidden {
            let words = if line.shows { "Hide" } else { "Show" };
            parts.push(small("show", words).disabled(self.saving || is_empty));
        }
        if line.base == field::PASSWORD {
            let new = split_button(format!("{id}.new"), "New").tooltip("Makes a new password");
            parts.push(new.rigid().disabled(self.saving));
        }
        if !self.is_usual(line) {
            let remove = button(format!("{id}.remove"), "Remove").compact();
            parts.push(remove.rigid().disabled(self.saving));
        }
        let label = match label_of(&self.kind, &line.base) {
            "" if has_label(&line.base) => text_field(format!("{id}.label"), line.label.as_str())
                .name("Name of the value")
                .hint(if line.base == field::VALUE {
                    "NAME"
                } else {
                    "Name"
                })
                .disabled(self.saving)
                .width(sizes.label),
            "" => text(format!("{}:", clean(doma_keys::label(&line.base), 24))),
            words => text(words),
        };
        let top = is_long(&self.kind, &line.base);
        let label = match top {
            // At 150%, a text of several lines begins one pixel lower than any whole distance.
            true => label
                .align_self(Align::Start)
                .margins(4.0, 0.0, 0.0, 0.0)
                .on_purpose(Flaw::Crooked),
            false => label.align_self(Align::Center),
        };
        [label, row(parts).gap(6.0).align(Align::Center)]
    }

    /// A site can lose the passkey that it has just got, and then it is only in the way.
    fn passkey(&self, at: usize, passkey: &PasskeyRow, cx: &ViewCx) -> [View; 2] {
        let site = clean(&passkey.site, 60);
        let day = when::day(passkey.made, cx.now());
        let goes = self
            .removed
            .contains(&format!("{}{}", field::PASSKEY, passkey.number));
        let (words, does) = match (goes, site.is_empty()) {
            (true, true) => (
                "Goes with Save. Nobody can sign in with it then.".into(),
                "Keep",
            ),
            (true, _) => (
                format!("Goes with Save. Then you can't sign in at {site} with it."),
                "Keep",
            ),
            (false, true) => (format!("From {day}"), "Remove"),
            (false, _) => (format!("For {site}, from {day}"), "Remove"),
        };
        let button = button(format!("{START}{PASSKEY}{at}"), does).compact();
        let words = paragraph(words).id(format!("{START}{PASSKEY}{at}.words"));
        let parts = [
            icon("fingerprint", 16.0),
            words.grow(),
            button.rigid().disabled(self.saving),
        ];
        [
            text("Passkey:").align_self(Align::Center),
            row(parts).gap(6.0).align(Align::Center),
        ]
    }

    pub fn view(&self, cx: &ViewCx) -> View {
        let sizes = &cx.look().size.keys;
        let mut lines: Vec<[View; 2]> = Vec::new();
        for line in &self.lines {
            if line.base == field::NOTE {
                let passkeys = self.passkeys.iter().enumerate();
                lines.extend(passkeys.map(|(at, passkey)| self.passkey(at, passkey, cx)));
            }
            if line.base == field::PRIVATE_KEY {
                lines.push(self.which_key());
                if self.makes {
                    continue;
                }
            }
            lines.push(self.row(line, cx));
            if line.base == field::TITLE && self.kind == Kind::Token && self.id.is_none() {
                let choices = USES.map(|(words, ..)| words);
                let uses = drop_down(format!("{START}use"), Some(self.use_), choices);
                let uses = uses.name("Used by").disabled(self.saving).grow();
                lines.push([text("Used by:").align_self(Align::Center), row([uses])]);
            }
        }
        let many = lines.len() > 11;
        let form = form(lines)
            .label_width(Track::Is(Len::Px(sizes.label)))
            .gap(8.0)
            .line_gap(6.0);
        // As high as its lines, until they are more than fit onto a small display.
        let form = match many {
            true => scroll(format!("{START}lines"), form.paddings(0.0, 6.0, 0.0, 0.0))
                .bar_when_needed()
                .share(0.0)
                .height(sizes.lines),
            false => form,
        };
        let more = match self.kind {
            Kind::Project => row([
                button(format!("{START}add-value"), "Add a value").compact(),
                button(format!("{START}paste-env"), "Paste a .env").compact(),
            ]),
            _ => row([split_button(ADD, "Add").disabled(self.saving)]),
        };
        let more = more.gap(6.0).margins(8.0, 0.0, 0.0, sizes.label + 8.0);
        let problem = match (&self.problem, &self.not_kept) {
            (Some((_, why)), _) => why.clone(),
            (None, Some(why)) => format!("If the screen locks now, this is lost. {why}"),
            _ => String::new(),
        };
        let is_long = self.kind == Kind::Note;
        let foot = [
            button(
                format!("{START}save"),
                if self.saving { "Saving..." } else { "Save" },
            )
            .disabled(self.saving || !self.waits.is_empty())
            .when(!is_long, View::on_return),
            button(format!("{START}cancel"), "Cancel")
                .on_escape()
                .disabled(self.saving),
        ];
        let goes_to = self
            .goes_to
            .as_ref()
            .filter(|_| self.kind == Kind::Login && self.id.is_none());
        let goes_to = goes_to.map(|words| {
            row([
                icon("phone", 16.0),
                paragraph(words.as_str())
                    .id(format!("{START}goes-to"))
                    .grow(),
            ])
            .gap(6.0)
            .align(Align::Center)
            .margins(8.0, 0.0, 0.0, sizes.label + 8.0)
        });
        column([form, more].into_iter().chain(goes_to).chain([
            field_note(format!("{START}problem"), problem),
            buttons(foot).margins(4.0, 0.0, 0.0, 0.0),
        ]))
        .align(Align::Stretch)
        .padding(12.0)
    }

    fn which_key(&self) -> [View; 2] {
        let choices = [
            radio(
                format!("{START}makes"),
                "Make a new one, which never leaves Doma Keys",
                self.makes,
            ),
            radio(format!("{START}has-one"), "I have one already", !self.makes),
        ];
        let choices = radios(format!("{START}which"), "Key", choices).gap(2.0);
        let label = text("Key:")
            .align_self(Align::Start)
            .margins(2.0, 0.0, 0.0, 0.0);
        [label, choices.disabled(self.saving)]
    }
}

#[cfg(test)]
mod tests;
