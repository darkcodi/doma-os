//! Bookmarks into Firefox: the file for its own import, and the two lines in `prefs.js`.
//!
//! **An import erases everything first and then brings in one root after the other, each with its tags, one by one.** So the file has an end that
//! tells whether Firefox has got there: [`last_piece`] stands behind everything else, in a second part of its root. Firefox puts it behind the first
//! part, so nobody sees a difference. [`progress`](doma_firefox::look::progress) looks for it afterwards.

use crate::{File, Lines, Place};
use doma_firefox::look::last_piece;
use doma_firefox::{Item, Root, Tree, Value};
use std::collections::HashMap;

/// In the order of the file. The toolbar comes first, because everybody sees it.
const ROOTS: [(Root, &str); 3] = [
    (Root::Toolbar, "PERSONAL_TOOLBAR_FOLDER"),
    (Root::Menu, "BOOKMARKS_MENU"),
    (Root::Other, "UNFILED_BOOKMARKS_FOLDER"),
];

/// The tree has to be [tidy](Tree::tidy). It has everything in it that Firefox shall have, also what [isn't for the profile](Tree::for_profile).
pub fn write(tree: &Tree) -> Vec<u8> {
    let mut out = Out::default();
    out.text.push_str(
        "<!DOCTYPE NETSCAPE-Bookmark-file-1>\n\
         <META HTTP-EQUIV=\"Content-Type\" CONTENT=\"text/html; charset=UTF-8\">\n\
         <TITLE>Bookmarks</TITLE>\n<H1>Bookmarks</H1>\n<DL>\n",
    );
    let last = last_piece(tree);
    for (root, attribute) in ROOTS {
        let all = tree.root(root);
        let end = last
            .filter(|(own, _)| *own == root)
            .map_or(all.len(), |(_, from)| from);
        out.root(root, attribute, &all[..end]);
    }
    if let Some((last, from)) = last {
        for (root, attribute) in ROOTS.into_iter().filter(|(root, _)| *root == last) {
            out.root(root, attribute, &tree.root(root)[from..]);
        }
    }
    out.text.push_str("</DL>\n");
    out.text.into_bytes()
}

#[derive(Default)]
struct Out<'t> {
    text: String,
    /// How many bookmarks with this address are in it already. Each of them can carry one of its keywords.
    marks: HashMap<&'t str, usize>,
}

impl<'t> Out<'t> {
    fn root(&mut self, root: Root, attribute: &str, items: &'t [Item]) {
        self.text += &format!("<H3 {attribute}=\"true\">{}</H3>\n<DL>\n", root.name());
        self.items(items);
        self.text += "</DL>\n";
    }

    fn items(&mut self, items: &'t [Item]) {
        for item in items {
            match item {
                Item::Line => self.text += "<HR>\n",
                Item::Folder(folder) => {
                    self.text += "<H3";
                    self.dates(folder.added);
                    self.text += ">";
                    self.escaped(&folder.title);
                    self.text += "</H3>\n<DL>\n";
                    self.items(&folder.items);
                    self.text += "</DL>\n";
                }
                Item::Mark(mark) => {
                    self.text += "<A";
                    self.attribute("HREF", &mark.url);
                    self.dates(mark.added);
                    if !mark.tags.is_empty() {
                        self.attribute("TAGS", &mark.tags.join(","));
                    }
                    let before = self.marks.entry(&mark.url).or_default();
                    let keyword = mark.keywords.get(*before);
                    *before += 1;
                    if let Some(keyword) = keyword {
                        self.attribute("SHORTCUTURL", &keyword.word);
                        if !keyword.post.is_empty() {
                            self.attribute("POST_DATA", &keyword.post);
                        }
                    }
                    self.text += ">";
                    self.escaped(&mark.title);
                    self.text += "</A>\n";
                }
            }
        }
    }

    /// Without a date, Firefox takes that of the import.
    fn dates(&mut self, added: i64) {
        if added > 0 {
            self.text += &format!(" ADD_DATE=\"{added}\" LAST_MODIFIED=\"{added}\"");
        }
    }

    fn attribute(&mut self, name: &str, value: &str) {
        self.text += &format!(" {name}=\"");
        self.escaped(value);
        self.text += "\"";
    }

    fn escaped(&mut self, text: &str) {
        for c in text.chars() {
            match c {
                '&' => self.text += "&amp;",
                '<' => self.text += "&lt;",
                '>' => self.text += "&gt;",
                '"' => self.text += "&quot;",
                // A bare one becomes a line feed.
                '\r' => self.text += "&#13;",
                c => self.text.push(c),
            }
        }
    }
}

/// Firefox reads the line with the path byte by byte, so an umlaut in there would lead nowhere.
fn is_plain(place: &Place) -> bool {
    place.folder.is_ascii()
}

/// How the file has to be called in the folder of the profile. The second one is where Firefox looks by itself. **If somebody has such a file
/// already, there is no import,** because it would be gone.
pub fn name(place: &Place) -> &'static str {
    match is_plain(place) {
        true => File::Import.name(),
        false => "bookmarks.html",
    }
}

/// The lines that make Firefox read it at its next start. Without `is_wanted`, those that take them out again. Do that as soon as everything is
/// there: if an old `prefs.js` comes back after a power cut, Firefox imports once more and deletes what is new.
pub fn lines(place: &Place, is_wanted: bool) -> Lines {
    let path = format!("{}/{}", place.folder, name(place));
    let path = (is_wanted && is_plain(place)).then_some(Value::Text(path));
    Lines::from([
        ("browser.bookmarks.file".into(), path),
        (
            "browser.places.importBookmarksHTML".into(),
            is_wanted.then_some(Value::Flag(true)),
        ),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;
    use doma_firefox::{Folder, Keyword, Mark};

    fn mark(title: &str, url: &str) -> Mark {
        Mark {
            title: title.into(),
            url: url.into(),
            added: 1_700_000_000,
            ..Mark::default()
        }
    }

    fn folder(title: &str, items: Vec<Item>) -> Item {
        Item::Folder(Folder {
            title: title.into(),
            items,
            added: 1_600_000_000,
        })
    }

    #[test]
    fn the_file_is_as_firefox_reads_it() {
        let word = |word: &str, post: &str| Keyword {
            word: word.into(),
            post: post.into(),
        };
        let search = Mark {
            tags: vec!["a \"b\"".into(), "dev".into()],
            keywords: vec![word("one", ""), word("two", "q=%s&x")],
            ..mark("<Search> & \"find\"\r\nit", "https://example.org/?q=%s&a=1")
        };
        let again = Mark {
            added: 0,
            ..search.clone()
        };
        let tree = Tree {
            toolbar: vec![Item::Mark(search), Item::Line, folder("Work ", vec![])],
            menu: vec![folder("", vec![Item::Mark(again)])],
            other: vec![
                Item::Mark(mark("First", "https://a.example/")),
                Item::Mark(mark("Last", "https://b.example/")),
                Item::Line,
            ],
        };
        let dates = |added: i64| format!("ADD_DATE=\"{added}\" LAST_MODIFIED=\"{added}\"");
        let [marks, folders] = [1_700_000_000, 1_600_000_000].map(dates);
        let expected = format!(
            r#"<!DOCTYPE NETSCAPE-Bookmark-file-1>
<META HTTP-EQUIV="Content-Type" CONTENT="text/html; charset=UTF-8">
<TITLE>Bookmarks</TITLE>
<H1>Bookmarks</H1>
<DL>
<H3 PERSONAL_TOOLBAR_FOLDER="true">toolbar</H3>
<DL>
<A HREF="https://example.org/?q=%s&amp;a=1" {marks} TAGS="a &quot;b&quot;,dev" SHORTCUTURL="one">&lt;Search&gt; &amp; &quot;find&quot;&#13;
it</A>
<HR>
<H3 {folders}>Work </H3>
<DL>
</DL>
</DL>
<H3 BOOKMARKS_MENU="true">menu</H3>
<DL>
<H3 {folders}></H3>
<DL>
<A HREF="https://example.org/?q=%s&amp;a=1" TAGS="a &quot;b&quot;,dev" SHORTCUTURL="two" POST_DATA="q=%s&amp;x">&lt;Search&gt; &amp; &quot;find&quot;&#13;
it</A>
</DL>
</DL>
<H3 UNFILED_BOOKMARKS_FOLDER="true">other</H3>
<DL>
<A HREF="https://a.example/" {marks}>First</A>
</DL>
<H3 UNFILED_BOOKMARKS_FOLDER="true">other</H3>
<DL>
<A HREF="https://b.example/" {marks}>Last</A>
<HR>
</DL>
</DL>
"#
        );
        assert_eq!(String::from_utf8(write(&tree)).unwrap(), expected);
    }

    #[test]
    fn an_umlaut_in_the_path_would_lead_nowhere() {
        let place = |folder: &str| Place {
            home: "/home/t".into(),
            folder: folder.into(),
        };
        let wanted = |file: Option<Value>, import: Option<bool>| {
            Lines::from([
                ("browser.bookmarks.file".into(), file),
                (
                    "browser.places.importBookmarksHTML".into(),
                    import.map(Value::Flag),
                ),
            ])
        };
        let plain = place("/home/t/.config/mozilla/firefox/a b.default");
        let file = Value::Text(format!("{}/doma-bookmarks.html", plain.folder));
        assert_eq!(lines(&plain, true), wanted(Some(file), Some(true)));
        assert_eq!(lines(&plain, false), wanted(None, None));
        let odd = place("/home/jürgen/.config/mozilla/firefox/a.default");
        assert_eq!(lines(&odd, true), wanted(None, Some(true)));
        assert_eq!(name(&odd), "bookmarks.html");
    }
}
