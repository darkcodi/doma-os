//! Bookmarks as a tree, in the one form in which two of them can be compared.

use crate::check::no_key;
use crate::limits;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use url::Url;

/// All bookmarks but "Mobile Bookmarks", which only Firefox Sync fills and Doma never touches.
///
/// `==` looks at everything, also at [when something was added](Mark::added). To compare what somebody has, use [`Tree::is_like`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Tree {
    pub toolbar: Vec<Item>,
    pub menu: Vec<Item>,
    /// "Other Bookmarks".
    pub other: Vec<Item>,
}

/// One of the three folders that are always there. In the order of the file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Root {
    Toolbar,
    Menu,
    Other,
}

impl Root {
    pub const ALL: [Root; 3] = [Root::Toolbar, Root::Menu, Root::Other];

    /// Its name in `firefox-bookmarks.toml`.
    pub fn name(self) -> &'static str {
        match self {
            Root::Toolbar => "toolbar",
            Root::Menu => "menu",
            Root::Other => "other",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Item {
    Mark(Mark),
    Folder(Folder),
    /// A line between two others.
    Line,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Mark {
    pub title: String,
    pub url: String,
    /// Firefox has them for an address, so each bookmark with this one has all of them.
    pub tags: Vec<String>,
    /// The same.
    pub keywords: Vec<Keyword>,
    /// Seconds since 1970, or 0 if nobody knows. Not in the profile, and no difference.
    pub added: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Folder {
    pub title: String,
    pub items: Vec<Item>,
    pub added: i64,
}

/// A word for the address bar that opens a bookmark.
#[derive(Debug, Clone, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Keyword {
    pub word: String,
    /// What a form sends, for the few that need it.
    pub post: String,
}

/// What JavaScript takes for blank. Rust's `trim` is another set: it takes U+0085 and leaves U+FEFF.
fn is_blank(c: char) -> bool {
    matches!(c, '\t'..='\r' | ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'..='\u{200a}' | '\u{2028}' | '\u{2029}' | '\u{202f}'
        | '\u{205f}' | '\u{3000}' | '\u{feff}')
}

/// SQLite takes these at the front for the order of the bytes.
fn is_order(c: char) -> bool {
    matches!(c, '\u{feff}' | '\u{fffe}')
}

/// At most as many units of UTF-16 as Firefox keeps, and never half a letter.
fn cut(text: &str) -> &str {
    let mut units = 0;
    for (at, c) in text.char_indices() {
        units += c.len_utf16();
        if units > limits::TITLE {
            return &text[..at];
        }
    }
    text
}

/// The title of a bookmark as it is after Firefox has read it from a file.
pub fn title_of_mark(title: &str) -> String {
    let title = title.replace('\0', "");
    let title = title.trim_start_matches(|c| is_order(c) || is_blank(c));
    cut(title.trim_end_matches(is_blank))
        .trim_matches(is_blank)
        .into()
}

/// The same for a folder. There, blanks stay.
pub fn title_of_folder(title: &str) -> String {
    let title = title.replace('\0', "");
    cut(title.trim_start_matches(is_order)).into()
}

/// Firefox keeps the text behind these as it is, up to the first `#`. The crate `url` takes `/* a comment */` at the front for a path and tidies it
/// up, and then the program in there is another one.
const TEXTS: [&str; 3] = ["javascript", "data", "about"];

/// An address as Firefox writes it. `None`: it can't read this one, and an import would lose the bookmark.
pub fn address_of_mark(url: &str) -> Option<String> {
    let text = url.trim_matches(|c| c <= ' ');
    let text = text.replace(['\t', '\n', '\r'], "");
    let (scheme, rest) = text.split_once(':')?;
    let scheme = scheme.to_ascii_lowercase();
    if !TEXTS.contains(&scheme.as_str()) {
        return Url::parse(url).ok().map(String::from);
    }
    let mut text = scheme + ":";
    let mut is_behind_hash = false;
    for byte in rest.bytes() {
        is_behind_hash |= byte == b'#';
        let is_kept = match byte {
            b' ' | b'"' | b'<' | b'>' | b'`' => !is_behind_hash,
            _ => matches!(byte, b' '..=b'~'),
        };
        match is_kept {
            true => text.push(byte.into()),
            false => text += &format!("%{byte:02X}"),
        }
    }
    Some(text)
}

/// The tags of a bookmark as Firefox reads them from a file: with commas between, and none that is too long.
pub(crate) fn tags_of_mark<'t>(tags: impl IntoIterator<Item = &'t str>) -> Vec<String> {
    let tags = tags.into_iter().flat_map(|tag| tag.split(','));
    let tags = tags.map(|tag| tag.trim_matches(is_blank));
    tags.filter(|tag| !tag.is_empty() && !is_long_tag(tag))
        .map(String::from)
        .collect()
}

pub(crate) fn is_long_tag(tag: &str) -> bool {
    tag.trim_matches(is_blank).encode_utf16().count() > limits::TAG
}

/// Which word belongs to which address and form data. **Firefox keeps a word for one address, and one word for the same address with the same form
/// data.** The last one counts there, and here too.
#[derive(Default)]
struct Words {
    places: BTreeMap<String, (String, String)>,
    words: BTreeMap<(String, String), String>,
}

impl Words {
    fn put(&mut self, url: &str, keyword: &Keyword) {
        let place = (url.to_string(), keyword.post.clone());
        let old = self.places.insert(keyword.word.clone(), place.clone());
        if let Some(old) = old {
            self.words.remove(&old);
        }
        let old = self.words.insert(place, keyword.word.clone());
        if let Some(old) = old.filter(|old| *old != keyword.word) {
            self.places.remove(&old);
        }
    }

    fn by_address(self) -> BTreeMap<String, Vec<Keyword>> {
        let mut all: BTreeMap<String, Vec<Keyword>> = BTreeMap::new();
        for (word, (url, post)) in self.places {
            all.entry(url).or_default().push(Keyword { word, post });
        }
        all
    }
}

impl Item {
    pub(crate) fn is_like(&self, other: &Item) -> bool {
        match (self, other) {
            (Item::Line, Item::Line) => true,
            (Item::Mark(one), Item::Mark(other)) => one.is_like(other),
            (Item::Folder(one), Item::Folder(other)) => {
                one.title == other.title && are_like(&one.items, &other.items)
            }
            _ => false,
        }
    }
}

impl Mark {
    /// Everything but when it was added.
    pub fn is_like(&self, other: &Mark) -> bool {
        self.content() == other.content()
    }

    fn content(&self) -> (&str, &str, Vec<String>, &[Keyword]) {
        let tags = self.tags.iter().map(|tag| tag.to_lowercase());
        (&self.title, &self.url, tags.collect(), &self.keywords)
    }
}

fn are_like(some: &[Item], others: &[Item]) -> bool {
    some.len() == others.len()
        && some
            .iter()
            .zip(others)
            .all(|(one, other)| one.is_like(other))
}

fn each_mark(items: &mut [Item], what: &mut dyn FnMut(&mut Mark)) {
    for item in items {
        match item {
            Item::Mark(mark) => what(mark),
            Item::Folder(folder) => each_mark(&mut folder.items, what),
            Item::Line => {}
        }
    }
}

fn keep(items: &mut Vec<Item>, is_kept: &mut dyn FnMut(&Mark) -> bool) {
    items.retain_mut(|item| match item {
        Item::Mark(mark) => is_kept(mark),
        Item::Folder(folder) => {
            keep(&mut folder.items, is_kept);
            true
        }
        Item::Line => true,
    });
}

impl Tree {
    pub fn root(&self, root: Root) -> &Vec<Item> {
        match root {
            Root::Toolbar => &self.toolbar,
            Root::Menu => &self.menu,
            Root::Other => &self.other,
        }
    }

    pub fn root_mut(&mut self, root: Root) -> &mut Vec<Item> {
        match root {
            Root::Toolbar => &mut self.toolbar,
            Root::Menu => &mut self.menu,
            Root::Other => &mut self.other,
        }
    }

    pub fn is_empty(&self) -> bool {
        Root::ALL.iter().all(|root| self.root(*root).is_empty())
    }

    /// Whether somebody has the same in both. No date counts.
    pub fn is_like(&self, other: &Tree) -> bool {
        Root::ALL
            .iter()
            .all(|root| are_like(self.root(*root), other.root(*root)))
    }

    /// Each bookmark, with the folders around it: `toolbar/Work`.
    pub fn marks(&self) -> Vec<(String, &Mark)> {
        fn walk<'a>(items: &'a [Item], path: &str, out: &mut Vec<(String, &'a Mark)>) {
            for item in items {
                match item {
                    Item::Mark(mark) => out.push((path.into(), mark)),
                    Item::Folder(folder) => {
                        walk(&folder.items, &format!("{path}/{}", folder.title), out);
                    }
                    Item::Line => {}
                }
            }
        }
        let mut out = Vec::new();
        for root in Root::ALL {
            walk(self.root(root), root.name(), &mut out);
        }
        out
    }

    fn folders(&self) -> Vec<String> {
        fn walk(items: &[Item], path: &str, out: &mut Vec<String>) {
            for item in items {
                if let Item::Folder(folder) = item {
                    let path = format!("{path}/{}", folder.title);
                    walk(&folder.items, &path, out);
                    out.push(path);
                }
            }
        }
        let mut out = Vec::new();
        for root in Root::ALL {
            walk(self.root(root), root.name(), &mut out);
        }
        out
    }

    /// Puts everything into the one form that it has after an import. Every tree has to go through this once: that of Firefox, that of the
    /// profile, and what goes into the file for an import.
    pub fn tidy(&mut self) {
        fn titles(items: &mut [Item]) {
            for item in items {
                match item {
                    Item::Mark(mark) => {
                        mark.title = title_of_mark(&mark.title);
                        if let Some(url) = address_of_mark(&mark.url) {
                            mark.url = url;
                        }
                        mark.tags = tags_of_mark(mark.tags.iter().map(String::as_str));
                        for keyword in &mut mark.keywords {
                            keyword.word = keyword.word.trim_matches(is_blank).to_lowercase();
                            keyword.post = keyword.post.trim_matches(is_blank).into();
                        }
                        mark.keywords.retain(|keyword| !keyword.word.is_empty());
                    }
                    Item::Folder(folder) => {
                        folder.title = title_of_folder(&folder.title);
                        titles(&mut folder.items);
                    }
                    Item::Line => {}
                }
            }
        }
        for root in Root::ALL {
            titles(self.root_mut(root));
        }
        // Of two spellings of a tag, Firefox keeps the last one.
        let mut tags: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
        let mut words = Words::default();
        for (_, mark) in self.marks() {
            let own = tags.entry(mark.url.clone()).or_default();
            own.extend(
                mark.tags
                    .iter()
                    .map(|tag| (tag.to_lowercase(), tag.clone())),
            );
            for keyword in &mark.keywords {
                words.put(&mark.url, keyword);
            }
        }
        let words = words.by_address();
        for root in Root::ALL {
            each_mark(self.root_mut(root), &mut |mark| {
                mark.tags = tags[&mark.url].values().cloned().collect();
                mark.keywords = words.get(&mark.url).cloned().unwrap_or_default();
            });
        }
    }

    /// What of this may be in the profile, and how many bookmarks stay only in Firefox: those with a name, a password or a key in the
    /// address, and far too long ones. **Compare what Firefox has with the profile only after this.** What it leaves out still has to be in the
    /// file for an import, or the import deletes it.
    pub fn for_profile(&self) -> (Tree, usize) {
        let mut tree = self.clone();
        let mut left_out = 0;
        for root in Root::ALL {
            keep(tree.root_mut(root), &mut |mark| {
                let is_kept = may_be_in_profile(&mark.url) && no_key(&mark.title).is_ok();
                left_out += usize::from(!is_kept);
                is_kept
            });
        }
        // A line of the file has one keyword.
        let mut lines: BTreeMap<String, usize> = BTreeMap::new();
        for (_, mark) in tree.marks() {
            *lines.entry(mark.url.clone()).or_default() += 1;
        }
        for root in Root::ALL {
            each_mark(tree.root_mut(root), &mut |mark| {
                mark.keywords.truncate(lines[&mark.url]);
            });
        }
        (tree, left_out)
    }

    /// Without the bookmarks that each new Firefox has. They are nobody's choice.
    pub fn without_usual(&self) -> Tree {
        const USUAL: [&str; 4] = [
            "https://support.mozilla.org/products/firefox",
            "https://support.mozilla.org/kb/customize-firefox-controls-buttons-and-toolbars",
            "https://www.mozilla.org/contribute/",
            "https://www.mozilla.org/about/",
        ];
        let is_usual = |item: &Item| match item {
            Item::Mark(mark) => USUAL.contains(&mark.url.split('?').next().unwrap_or_default()),
            _ => false,
        };
        let mut tree = self.clone();
        tree.menu.retain(|item| match item {
            Item::Folder(folder) => folder.items.is_empty() || !folder.items.iter().all(is_usual),
            _ => true,
        });
        tree
    }
}

pub(crate) fn may_be_in_profile(url: &str) -> bool {
    if url.len() > limits::ADDRESS {
        return false;
    }
    let Ok(read) = Url::parse(url) else {
        return false;
    };
    read.username().is_empty() && read.password().is_none() && no_key(url).is_ok()
}

/// What gets from one tree to the other, for people.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Steps {
    pub added: Vec<Mark>,
    pub removed: Vec<Mark>,
    /// The same bookmark with another title, address, tag or keyword: before and after.
    pub changed: Vec<(Mark, Mark)>,
    /// The same bookmark in another folder.
    pub moved: usize,
    pub folders_added: usize,
    pub folders_removed: usize,
    /// Only the order or a line is another one.
    pub is_only_order: bool,
    /// There was no bookmark before.
    pub is_first: bool,
}

impl Steps {
    pub fn is_empty(&self) -> bool {
        *self == Steps::default()
    }
}

/// Takes pairs with the same key out of both lists.
fn pairs<'a, K: Ord>(
    old: &mut Vec<(String, &'a Mark)>,
    new: &mut Vec<(String, &'a Mark)>,
    key: impl Fn(&str, &'a Mark) -> K,
) -> Vec<(&'a Mark, &'a Mark)> {
    let mut there: BTreeMap<K, VecDeque<usize>> = BTreeMap::new();
    for (at, (path, mark)) in old.iter().enumerate() {
        there.entry(key(path, mark)).or_default().push_back(at);
    }
    let mut found = Vec::new();
    let mut gone = BTreeSet::new();
    new.retain(|(path, mark)| {
        let Some(at) = there
            .get_mut(&key(path, mark))
            .and_then(VecDeque::pop_front)
        else {
            return true;
        };
        gone.insert(at);
        found.push((old[at].1, *mark));
        false
    });
    let mut at = 0;
    old.retain(|_| {
        at += 1;
        !gone.contains(&(at - 1))
    });
    found
}

/// Both have to be [tidy](Tree::tidy).
pub fn steps(from: &Tree, to: &Tree) -> Steps {
    if from.is_like(to) {
        return Steps::default();
    }
    let (mut old, mut new) = (from.marks(), to.marks());
    let is_first = old.is_empty();
    pairs(&mut old, &mut new, |path, mark| {
        let (title, url, tags, keywords) = mark.content();
        (path.to_string(), title, url, tags, keywords)
    });
    let moved = pairs(&mut old, &mut new, |_, mark| mark.content()).len();
    let mut changed = pairs(&mut old, &mut new, |_, mark| mark.url.as_str());
    changed.extend(pairs(&mut old, &mut new, |path, mark| {
        (path.to_string(), mark.title.as_str())
    }));
    // In another folder, too. Two without a title have nothing in common.
    changed.extend(pairs(&mut old, &mut new, |_, mark| {
        let title = mark.title.as_str();
        (
            title,
            if title.is_empty() {
                mark.url.as_str()
            } else {
                ""
            },
        )
    }));
    let of =
        |marks: Vec<(String, &Mark)>| marks.into_iter().map(|(_, mark)| mark.clone()).collect();
    let mut steps = Steps {
        added: of(new),
        removed: of(old),
        changed: changed
            .into_iter()
            .map(|(old, new)| (old.clone(), new.clone()))
            .collect(),
        moved,
        ..Steps::default()
    };
    // More of a path than before, or fewer.
    let mut folders: BTreeMap<String, isize> = BTreeMap::new();
    for path in to.folders() {
        *folders.entry(path).or_default() += 1;
    }
    for path in from.folders() {
        *folders.entry(path).or_default() -= 1;
    }
    for more in folders.into_values() {
        match more {
            0.. => steps.folders_added += more.unsigned_abs(),
            _ => steps.folders_removed += more.unsigned_abs(),
        }
    }
    steps.is_only_order = steps.is_empty();
    steps.is_first = is_first;
    steps
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn mark(title: &str, url: &str) -> Item {
        Item::Mark(Mark {
            title: title.into(),
            url: url.into(),
            ..Mark::default()
        })
    }

    pub(crate) fn folder(title: &str, items: Vec<Item>) -> Item {
        Item::Folder(Folder {
            title: title.into(),
            items,
            added: 0,
        })
    }

    #[test]
    fn titles_are_as_after_an_import() {
        assert_eq!(title_of_mark("\u{feff}\u{a0} a b \u{3000}\n"), "a b");
        // Rust would take this one away, and Firefox doesn't.
        assert_eq!(title_of_mark("\u{85}a"), "\u{85}a");
        assert_eq!(title_of_mark("a\0b"), "ab");
        assert_eq!(title_of_folder("\u{fffe} a "), " a ");
        let long = "𝄞".repeat(3000);
        assert_eq!(title_of_mark(&long).encode_utf16().count(), limits::TITLE);
        let odd = format!("a{long}");
        assert_eq!(
            title_of_mark(&odd).encode_utf16().count(),
            limits::TITLE - 1
        );
    }

    #[test]
    fn tags_and_keywords_belong_to_the_address() {
        let mut tree = Tree::default();
        let with = |tags: &[&str], word: &str| {
            Item::Mark(Mark {
                title: " Rust ".into(),
                url: "https://WWW.rust-lang.org".into(),
                tags: tags.iter().map(|tag| tag.to_string()).collect(),
                keywords: vec![Keyword {
                    word: word.into(),
                    post: String::new(),
                }],
                added: 7,
            })
        };
        tree.toolbar.push(with(&["Dev", "b,a"], " R "));
        tree.other.push(folder("x", vec![with(&["dev"], "")]));
        tree.tidy();
        let marks = tree.marks();
        assert_eq!(marks[0].1.tags, ["a", "b", "dev"]);
        assert_eq!(
            (&marks[1].0, marks[1].1),
            (&"other/x".to_string(), marks[0].1)
        );
        assert_eq!(marks[0].1.url, "https://www.rust-lang.org/");
        assert_eq!(marks[0].1.keywords[0].word, "r");
        let once = tree.clone();
        tree.tidy();
        assert_eq!(tree, once, "it changes for ever");
    }

    /// Each of these was one bookmark in a real Firefox, and something else after the import.
    #[test]
    fn code_in_an_address_stays_as_it_is() {
        for url in [
            r#"javascript:/* Stars */(function(){document.title=document.title.replace(/./g,"*")})()"#,
            r#"javascript:/* Up */location.href=location.href+"/../";void 0"#,
            r#"javascript:(function(){var a = window.x ? "yes" : "no"; if (a < 3) {}})()"#,
            "data:/a/../b?x y",
            "about:/a/./b",
        ] {
            assert_eq!(address_of_mark(url).as_deref(), Some(url));
        }
        // By hand in the file. Firefox makes the same of it.
        assert_eq!(
            address_of_mark(" JavaScript:alert('ä\n\u{1}', 1) \u{2} ").as_deref(),
            Some("javascript:alert('%C3%A4%01', 1)")
        );
        assert_eq!(
            address_of_mark(r##"javascript:$("#a b").text("<>`")"##).as_deref(),
            Some(r##"javascript:$("#a%20b%22).text(%22%3C%3E%60%22)"##)
        );
        assert_eq!(address_of_mark("javascript"), None);
        // Everywhere else, that is a path.
        assert_eq!(
            address_of_mark("https://example.org/a/../b").as_deref(),
            Some("https://example.org/b")
        );
    }

    fn worded(url: &str, tag: &str, words: &[(&str, &str)]) -> Item {
        let word = |(word, post): &(&str, &str)| Keyword {
            word: word.to_string(),
            post: post.to_string(),
        };
        Item::Mark(Mark {
            url: url.into(),
            tags: vec![tag.into()],
            keywords: words.iter().map(word).collect(),
            ..Mark::default()
        })
    }

    /// Otherwise an import would never be there as it was meant.
    #[test]
    fn what_firefox_cannot_keep_is_gone_before() {
        let (a, b) = ("https://a.example/", "https://b.example/");
        let long = "x".repeat(limits::TAG + 1);
        let mut tree = Tree {
            toolbar: vec![
                worded(a, &long, &[("one", ""), ("form", "q=%s")]),
                worded(b, &long[1..], &[("two", "")]),
            ],
            // The address has another word now, and the word another address.
            menu: vec![worded(a, "", &[("new", "")])],
            other: vec![worded("https://c.example/", "", &[("two", "")])],
        };
        tree.tidy();
        let words = |mark: &Mark| -> Vec<String> {
            let words = mark.keywords.iter();
            words.map(|one| one.word.clone()).collect()
        };
        let has: Vec<Vec<String>> = tree.marks().iter().map(|(_, mark)| words(mark)).collect();
        assert_eq!(
            has,
            [
                vec!["form", "new"],
                vec![],
                vec!["form", "new"],
                vec!["two"]
            ]
        );
        let tags = tree.marks().iter().map(|(_, mark)| mark.tags.len()).sum();
        assert_eq!(
            (tags, &tree.marks()[1].1.tags[0]),
            (1_usize, &long[1..].to_string())
        );
        let once = tree.clone();
        tree.tidy();
        assert_eq!(tree, once, "it changes for ever");
    }

    #[test]
    fn what_is_secret_stays_in_firefox() {
        let key = doma_key_finder::fake::github(1);
        let tree = Tree {
            menu: vec![
                mark("Fine", "https://example.org/"),
                mark("Router", "https://me:secret@192.168.1.1/"),
                folder(
                    "Work",
                    vec![mark("Token", &format!("https://example.org/?token={key}"))],
                ),
                mark(
                    "Long",
                    &format!("https://example.org/{}", "x".repeat(limits::ADDRESS)),
                ),
                mark("Old", "http://"),
                mark("Script", "javascript:alert(1)"),
            ],
            ..Tree::default()
        };
        let (kept, left_out) = tree.for_profile();
        assert_eq!(left_out, 4);
        let titles: Vec<_> = kept
            .marks()
            .iter()
            .map(|(_, mark)| mark.title.clone())
            .collect();
        assert_eq!(titles, ["Fine", "Script"]);
        assert_eq!(kept.menu.len(), 3, "an empty folder stays");
    }

    #[test]
    fn each_line_of_the_file_has_one_keyword() {
        let mut tree = Tree::default();
        let Item::Mark(mut two) = mark("a", "https://a.example/") else {
            unreachable!()
        };
        for word in ["x", "y"] {
            two.keywords.push(Keyword {
                word: word.into(),
                post: String::new(),
            });
        }
        tree.menu.push(Item::Mark(two.clone()));
        assert_eq!(tree.for_profile().0.marks()[0].1.keywords.len(), 1);
        tree.menu.push(Item::Mark(two));
        assert_eq!(tree.for_profile().0.marks()[0].1.keywords.len(), 2);
    }

    #[test]
    fn a_step_is_what_a_person_did() {
        let from = Tree {
            toolbar: vec![
                mark("Doma", "https://doma.example/"),
                mark("Bank", "https://bank.example/"),
                mark("Old", "https://old.example/"),
                folder("Work", vec![mark("Rust", "https://rust.example/")]),
            ],
            ..Tree::default()
        };
        let mut to = from.clone();
        to.toolbar = vec![
            mark("Doma OS", "https://doma.example/"),
            mark("Bank", "https://bonk.example/"),
            mark("Rust", "https://rust.example/"),
            mark("New", "https://new.example/"),
        ];
        let steps = super::steps(&from, &to);
        assert_eq!(
            (steps.added.len(), steps.removed.len(), steps.moved),
            (1, 1, 1)
        );
        assert_eq!((steps.changed.len(), steps.folders_removed), (2, 1));
        assert_eq!(steps.added[0].title, "New");
        assert_eq!(steps.changed[1].1.url, "https://bonk.example/");
        assert!(!steps.is_only_order);
        let mut turned = from.clone();
        turned.toolbar.swap(0, 1);
        assert!(super::steps(&from, &turned).is_only_order);
        let mut dated = from.clone();
        if let Item::Mark(mark) = &mut dated.toolbar[0] {
            mark.added = 9;
        }
        assert!(super::steps(&from, &dated).is_empty());
        // In another folder it is still the same one.
        let mut elsewhere = from.clone();
        elsewhere.toolbar.remove(1);
        elsewhere.menu.push(mark("Bank", "https://bonk.example/"));
        let steps = super::steps(&from, &elsewhere);
        assert_eq!(
            (steps.added.len(), steps.removed.len(), steps.changed.len()),
            (0, 0, 1)
        );
        assert!(!steps.is_first && super::steps(&Tree::default(), &from).is_first);
    }

    #[test]
    fn what_each_new_firefox_has_is_no_choice() {
        let help = mark("Get Help", "https://support.mozilla.org/products/firefox");
        let own = mark("Mine", "https://example.org/");
        let mut tree = Tree {
            menu: vec![folder("Mozilla Firefox", vec![help.clone()]), own.clone()],
            ..Tree::default()
        };
        assert_eq!(tree.without_usual().menu, vec![own.clone()]);
        // Somebody has put one of their own into it.
        tree.menu = vec![folder("Mozilla Firefox", vec![help, own])];
        assert_eq!(tree.without_usual(), tree);
    }
}
