//! Bookmarks out of `places.sqlite`, `user_version` 86 and 89, at any time. Doma never writes into it: the history is in there, too, so new
//! bookmarks go in with [Firefox's own import](crate::bookmarks_html).
//!
//! Of the history, only the addresses of bookmarks are read. What an import would lose is [looked for here](BookmarksNow::cant_be_carried), because
//! afterwards everything is in its [one form](Tree::tidy).

use crate::Trouble;
use crate::prefs::Prefs;
use crate::sqlite::{self, Cell, Line, Moment};
use doma_firefox::bookmarks::address_of_mark;
use doma_firefox::look::BookmarksNow;
use doma_firefox::{Folder, Item, Keyword, Mark, Root, Tree, Value, limits};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs::File;

#[cfg(test)]
mod tests;

/// Firefox ESR 153, and 162. What is between them, nobody has seen.
const VERSIONS: [u32; 2] = [86, 89];

/// How Firefox calls a folder, whatever its title is.
fn guid(root: Root) -> &'static str {
    match root {
        Root::Toolbar => "toolbar_____",
        Root::Menu => "menu________",
        Root::Other => "unfiled_____",
    }
}
/// Above all others.
const TOP: &str = "root________";
/// A folder for each tag, with bookmarks in them that nobody sees.
const TAGS: &str = "tags________";
const MOBILE: &str = "mobile______";

/// Firefox takes no longer address, in bytes.
const ADDRESS: usize = 65_536;

/// More than 23,000 bookmarks have, with addresses of a thousand letters. In bytes.
const TEXT: usize = 64 << 20;

/// In seconds since 1970.
const YEAR_10000: i64 = 253_402_300_800;

/// `log`: the `-wal`, if there is one.
pub fn read(file: &File, log: Option<&File>, prefs: &Prefs) -> Result<BookmarksNow, Trouble> {
    // The moment is over as soon as everything is in memory, because Firefox doesn't wait.
    let rows = sqlite::steady(file, log, Rows::of)?;
    let is_on = |name| prefs.get(name) == Some(&Value::Flag(true));
    Ok(BookmarksNow {
        import_waits: is_on("browser.places.importBookmarksHTML"),
        exports: is_on("browser.bookmarks.autoExportHTML"),
        ..rows.bookmarks()?
    })
}

/// What is read out of the file.
struct Rows {
    /// Kind, place, parent, position, title, when it was added, when it was changed, and `guid`.
    bookmarks: Vec<Line>,
    /// Word, place and what a form sends.
    keywords: Vec<Line>,
    /// The address of each place that somebody has a bookmark for.
    addresses: HashMap<i64, String>,
}

const KIND: usize = 0;
const PLACE: usize = 1;
const PARENT: usize = 2;
const POSITION: usize = 3;
const TITLE: usize = 4;
const ADDED: usize = 5;
const CHANGED: usize = 6;
const GUID: usize = 7;

const MARK: i64 = 1;
const FOLDER: i64 = 2;
const LINE: i64 = 3;

impl Rows {
    fn of(moment: &Moment<'_>) -> Result<Rows, Trouble> {
        if !VERSIONS.contains(&moment.version()?) {
            return Err(Trouble::UnknownForm);
        }
        let fields = [
            "type",
            "fk",
            "parent",
            "position",
            "title",
            "dateadded",
            "lastmodified",
            "guid",
        ];
        let bookmarks = moment.table("moz_bookmarks", &fields)?.rows()?;
        let keywords = moment
            .table("moz_keywords", &["keyword", "place_id", "post_data"])?
            .rows()?;
        // In their order, so that most of them come from a page that is there already.
        let marks = bookmarks
            .iter()
            .filter(|(_, row)| row[KIND].number() == MARK);
        let wanted: BTreeSet<i64> = marks.map(|(_, row)| row[PLACE].number()).collect();
        let places = moment.table("moz_places", &["url"])?;
        let mut addresses = HashMap::new();
        for number in wanted {
            if let Some(row) = places.row(number)? {
                addresses.insert(number, row[0].text().into());
            }
        }
        Ok(Rows {
            bookmarks,
            keywords,
            addresses,
        })
    }

    fn bookmarks(&self) -> Result<BookmarksNow, Trouble> {
        let with = |name: &str| {
            let mut rows = self.bookmarks.iter();
            let row = rows.find(|(_, row)| row[GUID].text() == name);
            row.ok_or(Trouble::Damaged)
        };
        let mut below: HashMap<i64, Vec<&Line>> = HashMap::new();
        for row in &self.bookmarks {
            below.entry(row.1[PARENT].number()).or_default().push(row);
        }
        for items in below.values_mut() {
            items.sort_by_key(|(number, row)| (row[POSITION].number(), *number));
        }
        // Those that are always there keep their `guid`.
        let stay = Root::ALL.map(guid).into_iter().chain([TOP, TAGS, MOBILE]);
        let stay: Vec<&str> = stay.collect();
        let folders = self.bookmarks.iter();
        let folders = folders.filter(|(_, row)| row[KIND].number() == FOLDER);
        let folders = folders.map(|(_, row)| row[GUID].text());
        let mut walk = Walk {
            addresses: &self.addresses,
            folders: folders.filter(|guid| !stay.contains(guid)).collect(),
            tags: HashMap::new(),
            keywords: HashMap::new(),
            loses: false,
            seen: HashSet::new(),
            marks: 0,
            text: 0,
            below,
        };
        walk.tags(with(TAGS)?.0);
        for (_, row) in &self.keywords {
            let keyword = Keyword {
                word: row[0].text().into(),
                post: row[2].text().into(),
            };
            let place = row[1].number();
            walk.keywords.entry(place).or_default().push(keyword);
        }
        let mut tree = Tree::default();
        for root in Root::ALL {
            *tree.root_mut(root) = walk.folder(with(guid(root))?.0, 0)?;
        }
        let had = words(&tree);
        tree.tidy();
        // Firefox keeps only one word for the same address with the same form data. An old database can have more of them.
        walk.loses |= words(&tree) < had || loses_keywords(&tree);
        let mobile = with(MOBILE)?;
        Ok(BookmarksNow {
            made: with(TOP)?.1[ADDED].number(),
            mobile_changed: mobile.1[CHANGED].number(),
            has_mobile: walk.below.contains_key(&mobile.0),
            cant_be_carried: walk.loses,
            tree,
            ..BookmarksNow::default()
        })
    }
}

/// The folders that a bookmark such as `place:parent=zKTm5d1MG46d` shows, by their `guid`.
fn leads_to(url: &str) -> impl Iterator<Item = &str> {
    let what = url.strip_prefix("place:").unwrap_or_default();
    what.split('&')
        .filter_map(|part| part.strip_prefix("parent="))
}

/// How many words for the address bar there are. A blank one is nobody's loss.
fn words(tree: &Tree) -> usize {
    let marks = tree.marks().into_iter();
    let words = marks.flat_map(|(_, mark)| mark.keywords.iter().map(|one| one.word.trim()));
    let words: BTreeSet<&str> = words.filter(|word| !word.is_empty()).collect();
    words.len()
}

/// Each bookmark carries one keyword into the file, but an address can have several.
fn loses_keywords(tree: &Tree) -> bool {
    let mut marks: BTreeMap<&str, (usize, usize)> = BTreeMap::new();
    for (_, mark) in tree.marks() {
        let (count, keywords) = marks.entry(&mark.url).or_default();
        *count += 1;
        *keywords = mark.keywords.len();
    }
    marks.values().any(|(count, keywords)| keywords > count)
}

/// From the rows to the tree.
struct Walk<'r> {
    addresses: &'r HashMap<i64, String>,
    /// The `guid` of each folder that has another one after an import. What shows such a folder would show nothing then.
    folders: HashSet<&'r str>,
    /// By the number of the place.
    tags: HashMap<i64, Vec<String>>,
    keywords: HashMap<i64, Vec<Keyword>>,
    /// What is in each folder, in its order.
    below: HashMap<i64, Vec<&'r Line>>,
    /// An import would lose something.
    loses: bool,
    seen: HashSet<i64>,
    marks: usize,
    /// How much text is in the tree. An address is in it once for each bookmark.
    text: usize,
}

impl<'r> Walk<'r> {
    fn tags(&mut self, tags: i64) {
        let nothing = Vec::new();
        for (tag, row) in self.below.get(&tags).unwrap_or(&nothing) {
            let name = row[TITLE].text();
            // Commas stand between them in the file.
            self.loses |= name.contains(',') || name.encode_utf16().count() > limits::TAG;
            for (_, row) in self.below.get(tag).unwrap_or(&nothing) {
                let place = row[PLACE].number();
                self.tags.entry(place).or_default().push(name.into());
            }
        }
    }

    fn folder(&mut self, number: i64, depth: usize) -> Result<Vec<Item>, Trouble> {
        if depth > limits::DEPTH {
            return Err(Trouble::TooLarge);
        }
        // Each row has one folder above it, but one of the three can lie in itself.
        if !self.seen.insert(number) {
            return Err(Trouble::Damaged);
        }
        let mut items = Vec::new();
        for (number, row) in self.below.get(&number).cloned().unwrap_or_default() {
            // The file for an import has whole seconds, and Firefox takes no year with five digits.
            let added = row[ADDED].number() / 1_000_000;
            let added = if (1..YEAR_10000).contains(&added) {
                added
            } else {
                0
            };
            match row[KIND].number() {
                MARK => items.extend(self.mark(row, added)?),
                FOLDER => items.push(Item::Folder(Folder {
                    title: row[TITLE].text().into(),
                    items: self.folder(*number, depth + 1)?,
                    added,
                })),
                LINE => items.push(Item::Line),
                _ => self.loses = true,
            }
        }
        Ok(items)
    }

    fn mark(&mut self, row: &[Cell], added: i64) -> Result<Option<Item>, Trouble> {
        let place = row[PLACE].number();
        // Firefox doesn't show it either.
        let Some(url) = self.addresses.get(&place) else {
            self.loses = true;
            return Ok(None);
        };
        // What goes into the file can be longer than what is in the database.
        let is_fine = |url: &str| url.len() <= ADDRESS;
        self.loses |= !is_fine(url) || !address_of_mark(url).is_some_and(|url| is_fine(&url));
        self.loses |= leads_to(url).any(|folder| self.folders.contains(folder));
        let mark = Mark {
            title: row[TITLE].text().into(),
            url: url.clone(),
            tags: self.tags.get(&place).cloned().unwrap_or_default(),
            keywords: self.keywords.get(&place).cloned().unwrap_or_default(),
            added,
        };
        self.marks += 1;
        self.text += mark.title.len() + mark.url.len();
        self.text += mark.tags.iter().map(String::len).sum::<usize>();
        self.text += mark
            .keywords
            .iter()
            .map(|one| one.word.len() + one.post.len())
            .sum::<usize>();
        match self.marks > limits::BOOKMARKS || self.text > TEXT {
            true => Err(Trouble::TooLarge),
            false => Ok(Some(Item::Mark(mark))),
        }
    }
}
