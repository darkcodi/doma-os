//! How far Firefox has come with an import of bookmarks. It erases everything first and then puts one root after the other in, so whoever closes it in
//! the first seconds leaves half of them. **What is missing then looks as if somebody had deleted it,** and only two things tell it apart: when
//! "Mobile Bookmarks" has changed, and whether the last piece of the file is there.

use super::{BookmarksNow, Import};
use crate::bookmarks::{Item, Root, Tree};

impl Import {
    /// Firefox has only a part of everything, whatever this import has done itself.
    pub(super) fn has_erased(&self) -> bool {
        !self.is_whole && (self.is_half || self.half.is_some())
    }
}

/// How far Firefox has come with an import.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Progress {
    /// It has erased nothing. Compare as if there had been no import. If [it doesn't wait any more](BookmarksNow::import_waits), Firefox hasn't
    /// taken the file.
    NotBegun,
    /// It was closed in the middle. **Nothing that is missing was deleted by a person.** It has to be written again, with what is new in Firefox.
    Unfinished,
    /// All of it is there. What differs from [`Import::tree`] now is a click.
    Whole,
}

/// The items from this one on, in this root, are the last piece: a bookmark or a folder, with the lines behind it. In the file they come behind
/// everything else, in a second part of their root, which Firefox puts behind the first one. So nobody sees a difference, and once they are there,
/// everything else is.
///
/// `None`: nothing is in it.
pub fn last_piece(tree: &Tree) -> Option<(Root, usize)> {
    // Firefox puts tags and keywords in one by one, and somebody can change a folder before anybody looks.
    fn weight(item: &Item) -> usize {
        match item {
            Item::Line => 0,
            Item::Mark(mark) => mark.tags.len() + mark.keywords.len(),
            Item::Folder(folder) => 1 + folder.items.iter().map(weight).sum::<usize>(),
        }
    }
    // Everybody sees the toolbar, so it is the last choice.
    let roots = [Root::Other, Root::Menu, Root::Toolbar].into_iter();
    let ends = roots.filter_map(|root| {
        let items = tree.root(root);
        let last = items.iter().rposition(|item| *item != Item::Line);
        let last = last.or(items.len().checked_sub(1))?;
        Some((root, last))
    });
    ends.min_by_key(|(root, last)| weight(&tree.root(*root)[*last]))
}

pub fn progress(now: &BookmarksNow, import: &Import) -> Progress {
    if import.before == Some(now.mobile_changed) {
        return Progress::NotBegun;
    }
    let is_there = last_piece(&import.tree).is_none_or(|(root, at)| {
        // The same can be there several times, and only the last of them came at the end.
        let last = &import.tree.root(root)[at];
        count(&now.tree, last) >= count(&import.tree, last)
    });
    match is_there {
        true => Progress::Whole,
        false => Progress::Unfinished,
    }
}

fn count(tree: &Tree, wanted: &Item) -> usize {
    fn walk(items: &[Item], wanted: &Item) -> usize {
        let of = |item: &Item| {
            let inside = match item {
                Item::Folder(folder) => walk(&folder.items, wanted),
                _ => 0,
            };
            inside + usize::from(is_same(item, wanted))
        };
        items.iter().map(of).sum()
    }
    Root::ALL
        .iter()
        .map(|root| walk(tree.root(*root), wanted))
        .sum()
}

/// Also from the same second, if the file had one.
fn is_same(item: &Item, wanted: &Item) -> bool {
    let added = |item: &Item| match item {
        Item::Mark(mark) => mark.added,
        Item::Folder(folder) => folder.added,
        Item::Line => 0,
    };
    item.is_like(wanted) && (added(wanted) == 0 || added(item) == added(wanted))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bookmarks::Mark;
    use crate::bookmarks::tests::{folder, mark};

    fn dated(title: &str, url: &str, added: i64) -> Item {
        Item::Mark(Mark {
            title: title.into(),
            url: url.into(),
            added,
            ..Mark::default()
        })
    }

    fn now(tree: &Tree, mobile_changed: i64) -> BookmarksNow {
        BookmarksNow {
            tree: tree.clone(),
            mobile_changed,
            ..BookmarksNow::default()
        }
    }

    fn import(tree: &Tree, before: Option<i64>) -> Import {
        Import {
            tree: tree.clone(),
            before,
            ..Import::default()
        }
    }

    #[test]
    fn the_last_piece_is_something_that_anybody_recognizes() {
        let a = || mark("a", "https://a.example/");
        let mut tree = Tree {
            toolbar: vec![a()],
            menu: vec![a(), Item::Line, Item::Line],
            other: vec![a(), folder("x", vec![a()])],
        };
        assert_eq!(
            last_piece(&tree),
            Some((Root::Menu, 0)),
            "with both lines behind it"
        );
        tree.menu.clear();
        assert_eq!(last_piece(&tree), Some((Root::Toolbar, 0)));
        tree.toolbar.clear();
        assert_eq!(last_piece(&tree), Some((Root::Other, 1)));
        tree.other = vec![Item::Line, Item::Line];
        assert_eq!(
            last_piece(&tree),
            Some((Root::Other, 1)),
            "nothing but lines"
        );
        assert_eq!(last_piece(&Tree::default()), None);
        // Tags come one by one.
        let mut tagged = dated("t", "https://t.example/", 1);
        if let Item::Mark(mark) = &mut tagged {
            mark.tags = vec!["x".into()];
        }
        tree.other = vec![tagged];
        tree.toolbar = vec![a()];
        assert_eq!(last_piece(&tree), Some((Root::Toolbar, 0)));
    }

    #[test]
    fn an_import_is_whole_once_its_last_piece_is_there() {
        let tree = Tree {
            toolbar: vec![dated("a", "https://a.example/", 5)],
            other: vec![
                dated("b", "https://b.example/", 6),
                dated("c", "https://c.example/", 7),
            ],
            ..Tree::default()
        };
        let import = import(&tree, Some(100));
        assert_eq!(progress(&now(&tree, 100), &import), Progress::NotBegun);
        assert_eq!(progress(&now(&tree, 101), &import), Progress::Whole);
        let mut half = tree.clone();
        half.other.pop();
        assert_eq!(progress(&now(&half, 101), &import), Progress::Unfinished);
        // The same one from before, which the owner has added at another time.
        half.menu.push(dated("c", "https://c.example/", 3));
        assert_eq!(progress(&now(&half, 101), &import), Progress::Unfinished);
        // Somebody has added one since.
        let mut more = tree.clone();
        more.other.push(dated("d", "https://d.example/", 200));
        assert_eq!(progress(&now(&more, 101), &import), Progress::Whole);
    }

    #[test]
    fn one_that_is_there_twice_has_to_be_there_twice() {
        let a = || mark("a", "https://a.example/");
        let tree = Tree {
            toolbar: vec![a()],
            other: vec![a()],
            ..Tree::default()
        };
        let mut half = tree.clone();
        half.other.clear();
        let import = import(&tree, None);
        assert_eq!(progress(&now(&half, 0), &import), Progress::Unfinished);
        assert_eq!(progress(&now(&tree, 0), &import), Progress::Whole);
    }

    #[test]
    fn an_empty_tree_is_there_as_soon_as_everything_is_erased() {
        let import = import(&Tree::default(), Some(1));
        assert_eq!(
            progress(&now(&Tree::default(), 2), &import),
            Progress::Whole
        );
    }
}
