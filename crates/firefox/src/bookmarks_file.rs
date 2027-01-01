//! `firefox-bookmarks.toml`, in the folder of one computer. One list for each folder and one line for each bookmark, so that Git shows what
//! has changed:
//!
//! ```toml
//! [folders]
//! toolbar = [
//!   { name = "Doma", url = "https://example.org/doma" },
//!   { line = true },
//!   { folder = "Work" },
//!   { folder = "Films / Series", at = "Films - Series" },
//! ]
//! "toolbar/Work" = [
//!   { name = "Rust", url = "https://www.rust-lang.org/", tags = ["dev"], keyword = "r" },
//! ]
//! ```
//!
//! `at` is only there if the name can't be a part of the address of its list: it has a `/` in it, or a folder beside it has the same name.
//!
//! **No list is ever dropped.** One that no folder names, as after a merge, becomes a folder of its own.

use crate::bookmarks::{
    Folder, Item, Keyword, Mark, Root, Tree, address_of_mark, is_long_tag, may_be_in_profile,
    tags_of_mark,
};
use crate::check::Why;
use crate::file::{Broken, Note, begun, parsed, without_comments};
use crate::limits;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use toml_edit::{Array, DocumentMut, InlineTable, Item as Line, Table, TableLike, Value};

/// Relative to the folder of the computer.
pub const BOOKMARKS: &str = "firefox-bookmarks.toml";

const ABOUT: &str = "# Your bookmarks in Firefox. Doma writes them as you change them there. Firefox takes a change of this file at its next start.\n";
const FOLDERS: &str = "folders";

/// What the file says.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReadBookmarks {
    /// [Tidy](Tree::tidy).
    pub tree: Tree,
    /// What doesn't count.
    pub notes: Vec<Note>,
    /// Each line in it counts, and none is from a newer Doma. For [`FileNow`](crate::look::FileNow).
    pub is_whole: bool,
}

/// One line of a list.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Entry {
    Mark {
        title: String,
        url: String,
        tags: Vec<String>,
        keyword: String,
        post: String,
    },
    Folder {
        title: String,
        /// The last part of the address of its list.
        at: String,
    },
    Line,
}

fn entry(value: &Value) -> Result<Entry, Why> {
    let table = value.as_inline_table().ok_or(Why::NoSuchLine)?;
    let text = |name: &str| table.get(name).and_then(Value::as_str).map(String::from);
    if table.get("line").and_then(Value::as_bool) == Some(true) {
        return Ok(Entry::Line);
    }
    if let Some(title) = text("folder") {
        let at = text("at").unwrap_or_else(|| title.clone());
        return Ok(Entry::Folder { title, at });
    }
    let url = text("url").ok_or(Why::Lacks("url"))?;
    if url.len() > limits::ADDRESS {
        return Err(Why::TooLong);
    }
    let url = address_of_mark(&url).ok_or(Why::NoAddress)?;
    if !may_be_in_profile(&url) {
        return Err(Why::Password);
    }
    Ok(Entry::Mark {
        title: text("name").unwrap_or_default(),
        url,
        tags: tags_of_mark(tags(value)),
        keyword: text("keyword").unwrap_or_default(),
        post: text("post").unwrap_or_default(),
    })
}

fn tags(line: &Value) -> impl Iterator<Item = &str> {
    let table = line.as_inline_table();
    let tags = table.and_then(|table| table.get("tags")?.as_array());
    tags.into_iter().flatten().filter_map(Value::as_str)
}

/// Its place in the list, and what it says.
type Place = (usize, Result<Entry, Why>);

/// The lists of the file by their address, and which of them belong into another one that doesn't name them.
struct Lists<'a> {
    lists: BTreeMap<String, Vec<Place>>,
    lost: BTreeMap<String, Vec<(String, String)>>,
    file: &'a DocumentMut,
}

fn lists(file: &DocumentMut) -> Option<&dyn TableLike> {
    file.get(FOLDERS).and_then(Line::as_table_like)
}

impl Lists<'_> {
    fn of(file: &DocumentMut) -> Lists<'_> {
        let mut found = Lists {
            lists: BTreeMap::new(),
            lost: BTreeMap::new(),
            file,
        };
        for (path, list) in lists(file).into_iter().flat_map(|lists| lists.iter()) {
            if let Some(list) = list.as_array() {
                let entries = list.iter().map(entry).enumerate();
                found.lists.insert(path.into(), entries.collect());
            }
        }
        let mut named = BTreeSet::new();
        for (path, entries) in &found.lists {
            for (_, entry) in entries {
                if let Ok(Entry::Folder { at, .. }) = entry {
                    named.insert(format!("{path}/{at}"));
                }
            }
        }
        let mut waiting: Vec<String> = found.lists.keys().cloned().collect();
        while let Some(path) = waiting.pop() {
            if Root::ALL.iter().any(|root| root.name() == path) || !named.insert(path.clone()) {
                continue;
            }
            let (around, name) = match path.rsplit_once('/') {
                Some((around, name)) if !around.is_empty() => (around.to_string(), name),
                // Nobody knows where it was.
                _ => (Root::Other.name().to_string(), path.as_str()),
            };
            // A folder around it that nobody names either comes back, too.
            waiting.push(around.clone());
            let lost = found.lost.entry(around).or_default();
            lost.push((name.to_string(), path.clone()));
        }
        found
    }

    fn items(&self, path: &str, depth: usize) -> Result<Vec<Item>, Broken> {
        if depth > limits::DEPTH {
            return Err(Broken::TooLong);
        }
        let mut items = Vec::new();
        let mut seen = BTreeSet::new();
        let mut folder = |title: &str, path: String| -> Result<Option<Item>, Broken> {
            // The same list a second time would be the same bookmarks twice.
            if !seen.insert(path.clone()) {
                return Ok(None);
            }
            Ok(Some(Item::Folder(Folder {
                title: title.into(),
                items: self.items(&path, depth + 1)?,
                added: 0,
            })))
        };
        for (_, entry) in self.lists.get(path).into_iter().flatten() {
            match entry {
                Ok(Entry::Line) => items.push(Item::Line),
                Ok(Entry::Mark {
                    title,
                    url,
                    tags,
                    keyword,
                    post,
                }) => items.push(Item::Mark(Mark {
                    title: title.clone(),
                    url: url.clone(),
                    tags: tags.clone(),
                    keywords: vec![Keyword {
                        word: keyword.clone(),
                        post: post.clone(),
                    }],
                    added: 0,
                })),
                Ok(Entry::Folder { title, at }) => {
                    items.extend(folder(title, format!("{path}/{at}"))?);
                }
                Err(_) => {}
            }
        }
        for (name, path) in self.lost.get(path).into_iter().flatten() {
            items.extend(folder(name, path.clone())?);
        }
        Ok(items)
    }

    fn notes(&self) -> Vec<Note> {
        let mut notes = Vec::new();
        for (path, entries) in &self.lists {
            for (at, entry) in entries {
                if let Err(why) = entry {
                    let path = toml_edit::Key::new(path.as_str());
                    let entry = format!("{FOLDERS}.{} [{}]", path.display_repr(), at + 1);
                    notes.push(Note { entry, why: *why });
                }
            }
        }
        for (path, list) in lists(self.file).into_iter().flat_map(|lists| lists.iter()) {
            let Some(list) = list.as_array() else {
                notes.push(Note {
                    entry: format!("{FOLDERS}.{path}"),
                    why: Why::NoSuchLine,
                });
                continue;
            };
            // The bookmark counts, but Firefox doesn't take this tag.
            let long = |line: &Value| tags(line).flat_map(|tag| tag.split(',')).any(is_long_tag);
            for (at, _) in list.iter().enumerate().filter(|(_, line)| long(line)) {
                let path = toml_edit::Key::new(path);
                notes.push(Note {
                    entry: format!("{FOLDERS}.{} [{}] tags", path.display_repr(), at + 1),
                    why: Why::TooLong,
                });
            }
        }
        notes
    }
}

/// Reads the whole file. `Err`: it says nothing at all.
pub fn read(text: &str) -> Result<ReadBookmarks, Broken> {
    let file = parsed(text, limits::BOOKMARKS_FILE)?;
    let lists = Lists::of(&file);
    let mut tree = Tree::default();
    for root in Root::ALL {
        *tree.root_mut(root) = lists.items(root.name(), 0)?;
    }
    tree.tidy();
    let most = limits::BOOKMARKS;
    if tree.marks().len() > most || lists.lists.len() > most {
        return Err(Broken::TooLong);
    }
    let notes = lists.notes();
    Ok(ReadBookmarks {
        tree,
        is_whole: notes.is_empty() && file.iter().all(|(table, _)| table == FOLDERS),
        notes,
    })
}

/// The lists that the file has to have, in their order. `old` says which addresses folders have already.
fn wanted(tree: &Tree, old: &Lists<'_>) -> Vec<(String, Vec<Entry>)> {
    struct Walk<'a> {
        old: &'a Lists<'a>,
        lists: Vec<(String, Vec<Entry>)>,
        /// How many bookmarks with an address have their keyword already.
        given: HashMap<String, usize>,
    }
    impl Walk<'_> {
        /// How many bookmarks of a folder were in this list.
        fn shared(&self, path: &str, folder: &Folder) -> usize {
            let had = self.old.lists.get(path).into_iter().flatten();
            let had: BTreeSet<&str> = had
                .filter_map(|(_, entry)| match entry {
                    Ok(Entry::Mark { url, .. }) => Some(url.as_str()),
                    _ => None,
                })
                .collect();
            let is_there =
                |item: &&Item| matches!(item, Item::Mark(mark) if had.contains(mark.url.as_str()));
            folder.items.iter().filter(is_there).count()
        }

        fn list(&mut self, path: String, items: &[Item]) {
            let mut beside = Beside::default();
            for (_, entry) in self.old.lists.get(&path).into_iter().flatten() {
                if let Ok(Entry::Folder { title, at }) = entry {
                    beside.has(title, at);
                }
            }
            for (name, _) in self.old.lost.get(&path).into_iter().flatten() {
                beside.has(name, name);
            }
            let place = self.lists.len();
            self.lists.push((path.clone(), Vec::new()));
            let mut entries = Vec::new();
            for item in items {
                entries.push(match item {
                    Item::Line => Entry::Line,
                    Item::Mark(mark) => {
                        let given = self.given.entry(mark.url.clone()).or_default();
                        let keyword = mark.keywords.get(*given).cloned().unwrap_or_default();
                        *given += 1;
                        Entry::Mark {
                            title: mark.title.clone(),
                            url: mark.url.clone(),
                            tags: mark.tags.clone(),
                            keyword: keyword.word,
                            post: keyword.post,
                        }
                    }
                    Item::Folder(folder) => {
                        let shared = |at: &str| self.shared(&format!("{path}/{at}"), folder);
                        let at = beside.name(&folder.title, shared);
                        self.list(format!("{path}/{at}"), &folder.items);
                        Entry::Folder {
                            title: folder.title.clone(),
                            at,
                        }
                    }
                });
            }
            self.lists[place].1 = entries;
        }
    }
    let mut walk = Walk {
        old,
        lists: Vec::new(),
        given: HashMap::new(),
    };
    for root in Root::ALL {
        walk.list(root.name().into(), tree.root(root));
    }
    walk.lists
}

/// What the lists of the folders in one place are called.
#[derive(Default)]
struct Beside {
    /// By the title of the folder: names that nobody has taken yet.
    had: HashMap<String, Vec<String>>,
    names: HashSet<String>,
    /// The next number for a name that is there already.
    next: HashMap<String, usize>,
}

impl Beside {
    fn has(&mut self, title: &str, at: &str) {
        if self.names.insert(at.into()) {
            self.had.entry(title.into()).or_default().push(at.into());
        }
    }

    /// The name that this folder had, or a new one. Of several with this title, it is the list that has most of the same in it.
    fn name(&mut self, title: &str, shared: impl Fn(&str) -> usize) -> String {
        let had = self.had.entry(title.into()).or_default();
        // Nobody has more than a few, and somebody could make thousands.
        let some = had.iter().take(20).enumerate().rev();
        if let Some((at, _)) = some.max_by_key(|(_, name)| shared(name)) {
            return had.remove(at);
        }
        let plain = match title.replace('/', "-") {
            plain if plain.is_empty() => "folder".into(),
            plain => plain,
        };
        let mut name = plain.clone();
        let next = self.next.entry(plain.clone()).or_insert(2);
        while !self.names.insert(name.clone()) {
            name = format!("{plain} {next}");
            *next += 1;
        }
        name
    }
}

fn written(entry: &Entry) -> InlineTable {
    let mut table = InlineTable::new();
    match entry {
        Entry::Line => _ = table.insert("line", true.into()),
        Entry::Folder { title, at } => {
            table.insert("folder", title.as_str().into());
            if at != title {
                table.insert("at", at.as_str().into());
            }
        }
        Entry::Mark {
            title,
            url,
            tags,
            keyword,
            post,
        } => {
            table.insert("name", title.as_str().into());
            table.insert("url", url.as_str().into());
            if !tags.is_empty() {
                let tags: Array = tags.iter().map(String::as_str).collect();
                table.insert("tags", tags.into());
            }
            if !keyword.is_empty() {
                table.insert("keyword", keyword.as_str().into());
            }
            if !post.is_empty() {
                table.insert("post", post.as_str().into());
            }
        }
    }
    table
}

/// The list again, with the lines that were there as they were, comments and all.
fn filled(old: Option<&Array>, wanted: &[Entry]) -> Array {
    let mut there: HashMap<Entry, Vec<&Value>> = HashMap::new();
    let mut unread = Vec::new();
    let old_lines: Vec<&Value> = old.into_iter().flat_map(Array::iter).collect();
    for value in old_lines.into_iter().rev() {
        match entry(value) {
            Ok(entry) => there.entry(entry).or_default().push(value),
            // From a newer Doma, or something that the owner has to repair.
            Err(_) => unread.insert(0, value),
        }
    }
    let mut new = Array::new();
    for entry in wanted {
        match there.get_mut(entry).and_then(Vec::pop) {
            Some(value) => new.push_formatted(value.clone()),
            None => new.push_formatted(Value::from(written(entry)).decorated("\n  ", "")),
        }
    }
    for value in unread {
        new.push_formatted(value.clone());
    }
    if !new.is_empty() {
        let trailing = old.and_then(|old| old.trailing().as_str());
        let trailing = trailing.filter(|trailing| trailing.contains('\n'));
        new.set_trailing(trailing.unwrap_or("\n"));
        new.set_trailing_comma(true);
    }
    new
}

/// The text with this tree. It has to be [tidy](Tree::tidy) and [for the profile](Tree::for_profile). An empty text begins a file, and an
/// empty tree in an empty text stays empty.
pub fn write(text: &str, tree: &Tree) -> Result<String, Broken> {
    let mut file = parsed(without_comments(text), limits::BOOKMARKS_FILE)?;
    let old = Lists::of(&file);
    let wanted = wanted(tree, &old);
    let known: BTreeSet<String> = old.lists.keys().cloned().collect();
    // Before the first bookmark there is no file.
    if known.is_empty() && tree.is_empty() {
        return Ok(text.into());
    }
    let is_as_it_was = |path: &str, entries: &[Entry]| {
        let had = old.lists.get(path)?;
        let had = had.iter().filter_map(|(_, entry)| entry.as_ref().ok());
        Some(had.eq(entries))
    };
    let changed: Vec<bool> = wanted
        .iter()
        .map(|(path, entries)| is_as_it_was(path, entries) != Some(true))
        .collect();
    if lists(&file).is_none() {
        file.insert(FOLDERS, Line::Table(Table::new()));
    }
    let Some(folders) = file.get_mut(FOLDERS).and_then(Line::as_table_like_mut) else {
        return Ok(text.into());
    };
    let wanted_paths: BTreeSet<&String> = wanted.iter().map(|(path, _)| path).collect();
    for path in known.iter().filter(|path| !wanted_paths.contains(path)) {
        folders.remove(path);
    }
    for ((path, entries), is_changed) in wanted.iter().zip(changed) {
        // A folder with nothing in it needs no list, but the three that are always there show where to write.
        let is_root = Root::ALL.iter().any(|root| root.name() == path);
        if !is_changed || entries.is_empty() && !is_root && !known.contains(path) {
            continue;
        }
        match folders.get_mut(path) {
            Some(Line::Value(Value::Array(list))) => {
                let around = list.decor().clone();
                *list = filled(Some(list), entries);
                *list.decor_mut() = around;
            }
            Some(other) => *other = Line::Value(Value::Array(filled(None, entries))),
            None => {
                let list = Value::Array(filled(None, entries));
                folders.insert(path, Line::Value(list));
            }
        }
    }
    let mut new = file.to_string();
    if crate::is_blank(text) {
        new = begun(text, &new, ABOUT);
    }
    parsed(&new, limits::BOOKMARKS_FILE).map(|_| new)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bookmarks::tests::{folder, mark};

    const TEXT: &str = r#"# Your bookmarks in Firefox. Doma writes them as you change them there. Firefox takes a change of this file at its next start.

[folders]
toolbar = [
  { name = "Doma", url = "https://example.org/doma" },
  { line = true },
  { folder = "Work" },
  { folder = "Films / Series", at = "Films - Series" },
]
"toolbar/Work" = [
  { name = "Rust", url = "https://www.rust-lang.org/", tags = ["dev"], keyword = "r" },
]
"toolbar/Films - Series" = [
  { name = "", url = "https://films.example/", keyword = "f", post = "q=%s" },
]
menu = []
other = []
"#;

    fn tree(text: &str) -> Tree {
        let read = read(text).unwrap();
        assert_eq!(read.notes, [], "{text}");
        read.tree
    }

    #[test]
    fn the_file_says_the_same_again() {
        let tree = tree(TEXT);
        assert_eq!(tree.toolbar.len(), 4);
        assert_eq!(tree.marks()[1].0, "toolbar/Work");
        assert_eq!(write("", &tree).unwrap(), TEXT);
        assert_eq!(write(TEXT, &tree).unwrap(), TEXT);
        assert_eq!(write("", &Tree::default()).unwrap(), "");
        let empty = write(TEXT, &Tree::default()).unwrap();
        assert!(
            empty.contains("toolbar = []") && !empty.contains("Work"),
            "{empty}"
        );
    }

    #[test]
    fn comments_stay_in_front_of_the_first_list() {
        let tree = Tree {
            menu: vec![mark("A", "https://a.example/")],
            ..Tree::default()
        };
        let new = write("\n# Mine\n", &tree).unwrap();
        assert!(new.starts_with(&format!("\n# Mine\n{ABOUT}\n[folders]\n")));
        assert_eq!(read(&new).unwrap().tree, tree);
    }

    #[test]
    fn whatever_isnt_changed_stays_as_it_is() {
        let text = r#"# Mine

[folders]
toolbar = [
  # The first one.
  { url = "https://a.example/",   name = "A" }, # by hand
  { name = "B", url = "https://b.example/" },
  { later = 3 },
]
other = [ { name = "C", url = "https://c.example" } ]
note = "x"
"#;
        let read = read(text).unwrap();
        let entries: Vec<&str> = read.notes.iter().map(|note| note.entry.as_str()).collect();
        assert_eq!(entries, ["folders.toolbar [3]", "folders.note"]);
        let mut tree = read.tree;
        let as_it_was = write(text, &tree).unwrap();
        assert_eq!(
            as_it_was,
            text.replace("note = \"x\"\n", "note = \"x\"\nmenu = []\n")
        );
        tree.toolbar[1] = mark("New", "https://new.example/");
        let new = write(text, &tree).unwrap();
        assert!(
            new.contains("  # The first one.\n  { url = \"https://a.example/\",   name = \"A\" }"),
            "{new}"
        );
        assert!(
            new.contains("{ later = 3 }") && new.contains("note = \"x\""),
            "{new}"
        );
        assert!(
            new.contains("other = [ { name = \"C\", url = \"https://c.example\" } ]"),
            "{new}"
        );
        assert!(new.contains("New") && !new.contains("\"B\""), "{new}");
        assert!(self::read(&new).unwrap().tree.is_like(&tree));
    }

    #[test]
    fn two_folders_with_one_name_stay_two() {
        let mut wanted = Tree {
            menu: vec![
                folder("Work", vec![mark("A", "https://a.example/")]),
                folder("Work", vec![mark("B", "https://b.example/")]),
                folder(
                    "a/b",
                    vec![folder("", vec![mark("C", "https://c.example/")])],
                ),
                folder("a-b", vec![mark("D", "https://d.example/")]),
            ],
            ..Tree::default()
        };
        wanted.tidy();
        let text = write("", &wanted).unwrap();
        assert_eq!(tree(&text), wanted, "{text}");
        assert!(
            text.contains("at = \"Work 2\"") && text.contains("menu/a-b/folder"),
            "{text}"
        );
        // The other one goes, and the second keeps its list.
        wanted.menu.remove(0);
        let text = write(&text, &wanted).unwrap();
        assert_eq!(tree(&text), wanted, "{text}");
        assert!(
            text.contains("at = \"Work 2\"") && !text.contains("a.example"),
            "{text}"
        );
    }

    #[test]
    fn a_list_that_nobody_names_is_never_dropped() {
        let text = r#"
[folders]
"toolbar/Work" = [{ name = "A", url = "https://a.example/" }]
"menu/Gone/Deep" = [{ name = "B", url = "https://b.example/" }]
elsewhere = [{ name = "C", url = "https://c.example/" }]
"#;
        let tree = tree(text);
        let paths: Vec<String> = tree.marks().into_iter().map(|(path, _)| path).collect();
        assert_eq!(paths, ["toolbar/Work", "menu/Gone/Deep", "other/elsewhere"]);
        let new = write(text, &tree).unwrap();
        assert!(read(&new).unwrap().tree.is_like(&tree), "{new}");
        let again = write(&new, &tree).unwrap();
        assert_eq!(again, new, "it changes for ever");
    }

    #[test]
    fn what_may_not_be_there_doesnt_count() {
        let text = r#"
[folders]
menu = [
  { name = "No address" },
  { name = "Router", url = "https://me:secret@192.168.1.1/" },
  { name = "Nonsense", url = "http://" },
  { folder = "Twice" },
  { folder = "Twice" },
  3,
]
"menu/Twice" = [{ name = "A", url = "https://a.example/" }]
"#;
        let read = read(text).unwrap();
        assert_eq!(read.tree.marks().len(), 1);
        let why: Vec<Why> = read.notes.iter().map(|note| note.why).collect();
        assert_eq!(
            why,
            [
                Why::Lacks("url"),
                Why::Password,
                Why::NoAddress,
                Why::NoSuchLine
            ]
        );
        assert!(self::read("[").is_err());
        let mut deep = String::from("[folders]\n");
        let mut path = String::from("menu");
        for _ in 0..=limits::DEPTH {
            path += "/a";
        }
        deep += &format!("\"{path}\" = []\n");
        assert_eq!(self::read(&deep), Err(Broken::TooLong));
    }

    #[test]
    fn a_tag_that_firefox_cannot_keep_stays_only_in_the_file() {
        let long = "x".repeat(limits::TAG + 1);
        let line =
            format!(r#"{{ name = "A", url = "https://a.example/", tags = ["dev", "{long}"] }}"#);
        let text = format!("[folders]\nmenu = [\n  {line},\n]\n");
        let read = read(&text).unwrap();
        assert!(!read.is_whole);
        let note = &read.notes[0];
        assert_eq!((read.notes.len(), note.why), (1, Why::TooLong));
        assert_eq!(note.entry, "folders.menu [1] tags");
        let mut tree = read.tree;
        assert_eq!(tree.marks()[0].1.tags, ["dev"]);
        // Nobody has changed this line, so it stays as it is.
        tree.menu.push(mark("B", "https://b.example/"));
        assert!(write(&text, &tree).unwrap().contains(&line));
    }

    /// As many as there can be, half of them in folders with the same name. Some seconds would mean that something looks at all others for each.
    #[test]
    fn very_many_are_no_reason_to_wait() {
        let start = std::time::Instant::now();
        let page = |at: usize| mark(&format!("Page {at}"), &format!("https://a{at}.example/"));
        let half = limits::BOOKMARKS / 2;
        let mut wanted = Tree {
            menu: (0..half).map(page).collect(),
            other: (half..2 * half)
                .map(|at| folder("Same", vec![page(at)]))
                .collect(),
            ..Tree::default()
        };
        wanted.tidy();
        let text = write("", &wanted).unwrap();
        assert!(tree(&text).is_like(&wanted));
        wanted.other.remove(0);
        let text = write(&text, &wanted).unwrap();
        let steps = crate::steps(&tree(&text), &Tree::default());
        assert_eq!(steps.removed.len(), 2 * half - 1);
        assert!(start.elapsed().as_secs() < 60, "{:?}", start.elapsed());
    }

    #[test]
    fn a_title_cannot_break_the_file() {
        let mut wanted = Tree {
            other: vec![
                mark("a\"]\n[x] '''", "https://a.example/"),
                folder("]\n\"", vec![Item::Line]),
            ],
            ..Tree::default()
        };
        wanted.tidy();
        assert_eq!(tree(&write("", &wanted).unwrap()), wanted);
    }
}
