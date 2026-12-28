//! One folder's window: what is in it, in which order, and what each row says.

use super::{Ask, Explorer};
use crate::disk::read::Entry;
use crate::home::{Home, shown};
use crate::kinds::Kind;
use crate::rules::{InFolder, Lasting, Repo, Rules};
use crate::words::{self, Now};
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

/// The ways to show what is in a folder.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum View {
    Thumbnails,
    SmallIcons,
    List,
    Details,
    /// Also what a newer version may have written that this one doesn't know.
    #[default]
    #[serde(other)]
    LargeIcons,
}

/// How a folder is shown. Every folder remembers its own.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Look {
    pub view: View,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
    pub sort: Sort,
    /// From Z to A, from new to old.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub backwards: bool,
    /// Where icons were put by hand, by name.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub places: BTreeMap<String, (i32, i32)>,
}

impl Look {
    /// How a folder looks before anybody has changed that: Pictures and what is in it as thumbnails, and any other with large
    /// icons.
    pub fn first(home: &Home, folder: &Path) -> Look {
        let view = match home.is_picture_folder(folder) {
            true => View::Thumbnails,
            false => View::default(),
        };
        Look {
            view,
            ..Look::default()
        }
    }

    /// Which of two comes first. `by_rules` is what the profile says about them, if that is what they are sorted by.
    pub fn compare(&self, x: &Entry, y: &Entry, by_rules: Ordering) -> Ordering {
        let by = match self.sort {
            Sort::Name | Sort::AfterRestart | Sort::Repository => by_rules,
            Sort::Size if x.folder && y.folder => x.items.cmp(&y.items),
            Sort::Size => x.size.cmp(&y.size),
            Sort::Type => x.kind.words().cmp(y.kind.words()),
            Sort::Changed => x.changed.cmp(&y.changed),
            Sort::Created => x.created.cmp(&y.created),
            Sort::Items => x.items.cmp(&y.items),
        };
        let by = by.then_with(|| natural(&x.shown_name(), &y.shown_name()));
        let by = if self.backwards { by.reverse() } else { by };
        y.folder.cmp(&x.folder).then(by)
    }
}

/// What a list is ordered by. Folders come first in any case.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Sort {
    #[serde(alias = "after-reboot")]
    AfterRestart,
    Repository,
    Size,
    Type,
    Changed,
    Created,
    /// How many things are in a folder.
    Items,
    /// Also what a newer version may have written that this one doesn't know.
    #[default]
    #[serde(other)]
    Name,
}

/// Whether the contents are there yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reading {
    /// Too early to say anything. Most folders are read before anybody notices.
    Early,
    /// It takes a while, and the window says so.
    Slow,
    Ready,
    /// It can't be read, for this reason.
    Failed(String),
}

/// One file or folder as it is shown.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub id: String,
    pub name: String,
    pub kind: Kind,
    pub folder: bool,
    /// The icon has a clock.
    pub temporary: bool,
    /// `Kept` or `Erased`. Empty if nobody knows, or if the profile has no say.
    pub after_restart: &'static str,
    /// `persistent`, `temporary`, `inherited`.
    pub value: &'static str,
    /// How far it is on its way into persistent storage.
    pub percent: Option<u8>,
    /// `Included`, `Encrypted` or nothing.
    pub repo: &'static str,
    /// The folder it is in, if the list goes through several.
    pub place: String,
    /// Of a file. Empty for a folder.
    pub size: String,
    /// How many things are in a folder.
    pub items: String,
    pub changed: String,
    /// Empty where the disk doesn't know.
    pub created: String,
    pub selected: bool,
    /// Waits to be moved to another folder.
    pub cut: bool,
    pub link: bool,
    pub broken: bool,
}

/// What the pane beside the files says about what is kept.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Persistence {
    pub words: String,
    /// `persistent`, `temporary`, `inherited`, or nothing if it isn't the same for all.
    pub value: &'static str,
    /// Something in the selection goes with the next restart, so it can be kept.
    pub temporary: bool,
    /// How far a folder is on its way to being kept.
    pub percent: Option<u8>,
    /// While it waits for programs: one row for each, under the bar.
    pub waits: Vec<String>,
}

/// What a folder's window is about.
#[derive(Debug, Clone)]
pub struct Folder {
    pub path: PathBuf,
    pub entries: Vec<Entry>,
    pub reading: Reading,
    pub selected: BTreeSet<OsString>,
    pub look: Look,
    /// Places in [`Folder::entries`], in the order they are shown.
    pub items: Vec<usize>,
    /// It shows what has this in its name, here and in all folders below, instead of what is in here.
    pub finding: Option<String>,
    /// There is more than what was found.
    pub more: bool,
    pub(super) rules: InFolder,
    /// What is kept inside of it, although it isn't kept itself.
    pub(super) kept_inside: BTreeMap<OsString, Vec<String>>,
    /// The turn of the last question about its contents.
    pub(super) turn: u64,
    /// Something changed while it was being read, so it has to be read once more.
    pub(super) again: bool,
    /// Nobody asked for it. It shows because the folder that was here is gone.
    pub(super) is_way_out: bool,
    /// These get selected as soon as they are there.
    pub(super) select_next: BTreeSet<OsString>,
}

/// A search shows no more than that. Nobody looks through more.
pub const MOST_FOUND: usize = 2000;

/// What a row depends on besides its folder.
pub struct Around<'a> {
    pub now: &'a Now,
    pub home: &'a Home,
    pub keeping: &'a dyn Fn(&str) -> Option<u8>,
    pub cut: &'a dyn Fn(&std::path::Path) -> bool,
}

impl Folder {
    pub(super) fn new(
        path: PathBuf,
        look: Look,
        turn: u64,
        rules: Option<&Rules>,
        home: &Home,
    ) -> Self {
        let mut folder = Folder {
            rules: InFolder::new(rules, home, &path),
            path,
            entries: Vec::new(),
            reading: Reading::Early,
            selected: BTreeSet::new(),
            look,
            items: Vec::new(),
            finding: None,
            more: false,
            kept_inside: BTreeMap::new(),
            turn,
            again: false,
            is_way_out: false,
            select_next: BTreeSet::new(),
        };
        folder.arrange(rules, home);
        folder
    }

    /// The state of something in here.
    pub fn state_of(&self, name: &OsStr) -> (Lasting, Repo) {
        self.rules.of(name.to_str())
    }

    pub fn entry(&self, name: &OsStr) -> Option<&Entry> {
        self.entries.iter().find(|entry| entry.name == name)
    }

    /// Everything that is shown, in order.
    pub fn shown(&self) -> impl Iterator<Item = &Entry> {
        let entries = |place: &usize| self.entries.get(*place);
        self.items.iter().filter_map(entries)
    }

    /// The entry in this row.
    pub fn at(&self, row: usize) -> Option<&Entry> {
        self.entries.get(*self.items.get(row)?)
    }

    pub fn count(&self) -> usize {
        self.items.len()
    }

    /// How many of those that are shown go with the next restart.
    pub fn temporary(&self) -> usize {
        self.shown()
            .filter(|entry| self.state_of(&entry.name).0.is_temporary())
            .count()
    }

    /// What has to be asked to know what is in here.
    pub(super) fn read(&self, turn: u64) -> Ask {
        let folder = self.path.clone();
        match &self.finding {
            None => Ask::Read { folder, turn },
            Some(words) => Ask::Find {
                folder,
                turn,
                words: words.clone(),
                hidden: self.look.hidden,
            },
        }
    }

    /// Whether what is in here survives a restart, where nothing says otherwise.
    pub fn most(&self) -> &Lasting {
        self.rules.most()
    }

    /// The selected entries that are shown, in order.
    pub fn chosen(&self) -> Vec<&Entry> {
        self.shown()
            .filter(|entry| self.selected.contains(&entry.name))
            .collect()
    }

    /// Puts everything in its order. Called whenever the files, the rules or the order change.
    pub(super) fn arrange(&mut self, rules: Option<&Rules>, home: &Home) {
        self.rules = InFolder::new(rules, home, &self.path);
        self.rules.exclude_non_files(&self.entries);
        self.kept_inside.clear();
        if let (Some(rules), Some(short)) = (rules, home.short(&self.path)) {
            let short = short.trim_end_matches('/').to_owned();
            for entry in self.entries.iter().filter(|entry| entry.folder) {
                let Some(name) = entry.text() else { continue };
                let inside = rules.kept_inside(&format!("{short}/{name}"));
                if !inside.is_empty() {
                    self.kept_inside.insert(entry.name.clone(), inside);
                }
            }
        }
        let mut order: Vec<usize> = (0..self.entries.len())
            .filter(|at| self.look.hidden || !self.entries[*at].is_hidden())
            .collect();
        let states: Vec<(Lasting, Repo)> = self
            .entries
            .iter()
            .map(|e| self.state_of(&e.name))
            .collect();
        order.sort_by(|a, b| {
            let (x, y) = (&self.entries[*a], &self.entries[*b]);
            let by_rules = match self.look.sort {
                Sort::AfterRestart => lasting_rank(&states[*a].0).cmp(&lasting_rank(&states[*b].0)),
                Sort::Repository => repo_rank(states[*a].1).cmp(&repo_rank(states[*b].1)),
                _ => Ordering::Equal,
            };
            self.look.compare(x, y, by_rules)
        });
        self.items = order;
    }

    /// What one row says.
    pub fn row(&self, entry: &Entry, around: &Around) -> Row {
        let (lasting, repo) = self.state_of(&entry.name);
        let path = self.path.join(&entry.name);
        let short = around.home.short(&path);
        Row {
            id: format!("explorer.item.{}", shown(&entry.name)),
            kind: match entry.kind {
                // Encrypted text is something to keep to oneself.
                Kind::Text if repo == Repo::Encrypted => Kind::Key,
                kind => kind,
            },
            folder: entry.folder,
            temporary: lasting.is_temporary(),
            after_restart: match lasting {
                Lasting::Temporary => "Erased",
                Lasting::Kept | Lasting::With(_) | Lasting::InRepo => "Kept",
                Lasting::Unknown | Lasting::Elsewhere => "",
            },
            value: lasting.value(),
            percent: short.as_deref().and_then(around.keeping),
            repo: repo.words(),
            place: match (&self.finding, path.parent()) {
                (Some(_), Some(folder)) => around.home.whereabouts(folder),
                _ => String::new(),
            },
            size: match entry.folder || entry.broken {
                true => String::new(),
                false => words::size(entry.size),
            },
            items: match (entry.folder, entry.items) {
                (true, Some(items)) => words::items(items),
                _ => String::new(),
            },
            changed: around.now.moment(entry.changed),
            created: entry
                .created
                .map_or_else(String::new, |at| around.now.moment(at)),
            selected: self.selected.contains(&entry.name),
            cut: (around.cut)(&path),
            link: entry.link.is_some(),
            broken: entry.broken,
            name: entry.shown_name(),
        }
    }

    /// The left end of the status bar: `13 items (4 temporary)`, or `3 items selected, 48 KB`.
    pub fn status(&self) -> String {
        let size = |entry: &Entry| (!entry.folder && !entry.broken).then_some(entry.size);
        if let Some(selected) = words::selected(self.chosen().into_iter().map(size)) {
            return selected;
        }
        match (&self.reading, self.temporary()) {
            (Reading::Early | Reading::Slow | Reading::Failed(_), _) if self.items.is_empty() => {
                String::new()
            }
            _ if self.finding.is_some() => {
                let found = words::counted(self.count() as u64, "item found", "items found");
                match self.more {
                    true => format!("The first {found}. There are more."),
                    false => found,
                }
            }
            (_, 0) => words::items(self.count() as u64),
            (_, temporary) => format!(
                "{} ({} temporary)",
                words::items(self.count() as u64),
                words::number(temporary as u64)
            ),
        }
    }

    /// What the pane says about what is kept.
    pub(super) fn persistence(&self, files: &Explorer) -> Persistence {
        let chosen = self.chosen();
        let states: Vec<Lasting> = chosen.iter().map(|e| self.state_of(&e.name).0).collect();
        let temporary = states.iter().filter(|state| state.is_temporary()).count();
        let value = |states: &[Lasting]| match states {
            [first, rest @ ..] if rest.iter().all(|state| state.value() == first.value()) => {
                first.value()
            }
            _ => "",
        };
        match chosen.as_slice() {
            [] => {
                let count = words::items(self.count() as u64);
                let words = match (self.rules.most(), self.temporary()) {
                    (Lasting::Elsewhere, _) => format!("{count}."),
                    (Lasting::Unknown, _) => {
                        let why = files.why_unknown().unwrap_or_default();
                        format!("{count}. Doma can't say what is kept. {why}")
                    }
                    _ if self.count() == 0 => format!("{count}."),
                    (_, 0) if self.count() == 1 => format!("{count}, and it isn't temporary."),
                    (_, 1) if self.count() == 1 => format!("{count}, and it is temporary."),
                    (_, 0) => format!("{count}, none of them temporary."),
                    (_, some) if some == self.count() => {
                        format!("{count}, all of them temporary.")
                    }
                    (_, some) => {
                        format!("{count}, {} of them temporary.", words::number(some as u64))
                    }
                };
                let own = match files.home().is_home(&self.path) {
                    true => "",
                    false => files.state(&self.path).0.value(),
                };
                Persistence {
                    words: words.trim_end().to_owned(),
                    value: own,
                    ..Persistence::default()
                }
            }
            [one] => {
                let path = self.path.join(&one.name);
                if let Some(keeping) = files.keeping_at(&path) {
                    return Persistence {
                        words: keeping.words(),
                        value: "temporary",
                        percent: Some(keeping.percent()),
                        waits: keeping.waits(),
                        ..Persistence::default()
                    };
                }
                let inside = self.kept_inside.get(&one.name);
                let words = match &states[0] {
                    Lasting::Temporary if files.is_lapsing(&path) => {
                        "No longer kept. It will be erased at the next restart.".into()
                    }
                    Lasting::Temporary => match inside {
                        Some(kept) => format!(
                            "Temporary. It will be erased at the next restart, except {}.",
                            words::names(kept)
                        ),
                        None => "Temporary. It will be erased at the next restart.".into(),
                    },
                    Lasting::Kept | Lasting::InRepo => "Kept after a restart.".into(),
                    Lasting::With(folder) => format!("Kept after a restart, with {folder}."),
                    Lasting::Unknown => {
                        let why = files.why_unknown().unwrap_or_default();
                        format!("Doma can't say what is kept. {why}")
                            .trim_end()
                            .to_owned()
                    }
                    Lasting::Elsewhere => String::new(),
                };
                Persistence {
                    words,
                    value: states[0].value(),
                    temporary: temporary > 0,
                    percent: None,
                    waits: Vec::new(),
                }
            }
            _ => {
                let words = match temporary {
                    _ if states[0].value().is_empty() => String::new(),
                    0 => "All of them are kept after a restart.".into(),
                    all if all == states.len() => {
                        "Temporary. They will be erased at the next restart.".into()
                    }
                    1 => "One of them is temporary, and will be erased at the next restart.".into(),
                    some => format!(
                        "{} of them are temporary, and will be erased at the next restart.",
                        words::number(some as u64)
                    ),
                };
                Persistence {
                    words,
                    value: value(&states),
                    temporary: temporary > 0,
                    percent: None,
                    waits: Vec::new(),
                }
            }
        }
    }

    /// Selects the entries with these names, and nothing else.
    pub(super) fn select(&mut self, names: impl IntoIterator<Item = OsString>) {
        self.selected = names.into_iter().collect();
    }

    /// Whether another file here has this name.
    pub fn is_taken(&self, name: &str, except: &OsStr) -> bool {
        let others = self.entries.iter().filter(|entry| entry.name != except);
        others
            .into_iter()
            .any(|entry| entry.name.as_os_str() == OsStr::new(name))
    }
}

fn lasting_rank(lasting: &Lasting) -> u8 {
    match lasting {
        Lasting::Kept | Lasting::InRepo => 0,
        Lasting::With(_) => 1,
        Lasting::Temporary => 2,
        Lasting::Unknown | Lasting::Elsewhere => 3,
    }
}

fn repo_rank(repo: Repo) -> u8 {
    match repo {
        Repo::Included => 0,
        Repo::Encrypted => 1,
        Repo::LeftOut => 2,
        Repo::No => 3,
    }
}

/// The order people expect: `walk-2` before `walk-10`, and `a` beside `A`.
pub fn natural(a: &str, b: &str) -> Ordering {
    let (mut x, mut y) = (a.chars().peekable(), b.chars().peekable());
    loop {
        let (p, q) = match (x.peek().copied(), y.peek().copied()) {
            // Names that only differ in what was skipped still need an order.
            (None, None) => return a.cmp(b),
            (None, _) => return Ordering::Less,
            (_, None) => return Ordering::Greater,
            (Some(p), Some(q)) => (p, q),
        };
        if p.is_ascii_digit() && q.is_ascii_digit() {
            let (m, n) = (number(&mut x), number(&mut y));
            // The longer number is the larger one, once zeros in front are gone.
            let by = m.len().cmp(&n.len()).then_with(|| m.cmp(&n));
            if by != Ordering::Equal {
                return by;
            }
            continue;
        }
        let by = p.to_lowercase().cmp(q.to_lowercase());
        if by != Ordering::Equal {
            return by;
        }
        x.next();
        y.next();
    }
}

fn number(chars: &mut std::iter::Peekable<std::str::Chars>) -> String {
    let mut digits = String::new();
    while let Some(digit) = chars.next_if(char::is_ascii_digit) {
        if digit != '0' || !digits.is_empty() {
            digits.push(digit);
        }
    }
    digits
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_in_names_count() {
        let mut names = [
            "walk-10", "walk-2", "Walk-1", "apple", "walk-02", "Zebra", "über", "walk",
        ];
        names.sort_by(|a, b| natural(a, b));
        assert_eq!(
            names,
            [
                "apple", "walk", "Walk-1", "walk-02", "walk-2", "walk-10", "Zebra", "über"
            ]
        );
        assert_eq!(natural("a", "a"), Ordering::Equal);
        assert_eq!(
            natural("99999999999999999999999", "100000000000000000000000"),
            Ordering::Less
        );
    }

    #[test]
    fn a_look_from_another_version_is_read_as_far_as_it_goes() {
        let look: Look =
            serde_json::from_str(r#"{"sort":"by-smell","view":"list","icons":true,"new":1}"#)
                .unwrap();
        assert_eq!(
            look,
            Look {
                view: View::List,
                ..Look::default()
            }
        );
    }
}
