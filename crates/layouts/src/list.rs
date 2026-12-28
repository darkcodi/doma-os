//! Every layout that xkeyboard-config has, by name.

use crate::Layout;
use crate::countries::country;
use roxmltree::{Document, Node, ParsingOptions};
use std::path::PathBuf;
use std::sync::OnceLock;
use xkbcommon::xkb;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub layout: Layout,
    /// Such as `German (no dead keys)`. The keyboard itself has the same name for it.
    pub name: String,
    /// What it can be found by, in small letters.
    words: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct List {
    entries: Vec<Entry>,
}

impl List {
    /// The list of this computer. It is read once, when somebody asks for the first time.
    pub fn here() -> &'static List {
        static HERE: OnceLock<List> = OnceLock::new();
        HERE.get_or_init(List::read)
    }

    /// Reads the list that belongs to the layouts of this computer. It is empty if there is none.
    pub fn read() -> List {
        let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
        let places: Vec<PathBuf> = context
            .include_paths()
            .map(|folder| PathBuf::from(folder).join("rules/evdev.xml"))
            .collect();
        for place in &places {
            let Ok(text) = std::fs::read_to_string(place) else {
                continue;
            };
            match List::of(&text) {
                Ok(list) => return list,
                Err(why) => tracing::warn!("{} can't be read: {why}", place.display()),
            }
        }
        tracing::warn!("There is no list of keyboard layouts in {places:?}.");
        List::default()
    }

    fn of(text: &str) -> Result<List, roxmltree::Error> {
        let options = ParsingOptions {
            allow_dtd: true,
            ..ParsingOptions::default()
        };
        let document = Document::parse_with_options(text, options)?;
        let mut entries = Vec::new();
        let layouts = document.descendants();
        for layout in layouts.filter(|node| node.has_tag_name("layout")) {
            let Some(item) = child(layout, "configItem") else {
                continue;
            };
            let code = said(item, "name");
            // An empty place for a layout of one's own.
            if code.is_empty() || code == "custom" {
                continue;
            }
            let here = countries(item);
            entries.push(entry(item, Layout::new(code, ""), &here));
            let variants = child(layout, "variantList");
            let variants = variants.iter().flat_map(Node::children);
            for item in variants.filter_map(|variant| child(variant, "configItem")) {
                let own = countries(item);
                let there = if own.is_empty() { &here } else { &own };
                entries.push(entry(item, Layout::new(code, said(item, "name")), there));
            }
        }
        entries.sort_by_key(|entry| entry.name.to_lowercase());
        Ok(List { entries })
    }

    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn position(&self, layout: &Layout) -> Option<usize> {
        self.entries.iter().position(|one| one.layout == *layout)
    }

    /// What people call a layout. One that isn't in the list keeps what the profile calls it.
    pub fn name(&self, layout: &Layout) -> String {
        let at = self.position(layout);
        at.map_or_else(|| layout.to_string(), |at| self.entries[at].name.clone())
    }

    /// Those with all of these words: a language, a country, or the code of a layout. Those that begin with them come first, and
    /// after them those with a word that begins with each of them: `us` is rather in "English (US)" than in "Australia".
    pub fn find(&self, words: &str) -> Vec<usize> {
        let words = words.to_lowercase();
        let wanted: Vec<&str> = words.split_whitespace().collect();
        let fits = |entry: &Entry| wanted.iter().all(|word| entry.words.contains(word));
        let all = self.entries.iter().enumerate();
        let mut found: Vec<usize> = all
            .filter(|(_, entry)| fits(entry))
            .map(|(at, _)| at)
            .collect();
        // Stable, so those of the same rank stay in the order of the names.
        found.sort_by_key(|at| {
            let entry = &self.entries[*at];
            let whole = words.trim();
            let begins = entry.words.starts_with(whole) || entry.layout.to_string() == whole;
            let parts = entry.words.split(|c: char| !c.is_alphanumeric());
            let rank = match begins {
                true => 0,
                false
                    if wanted
                        .iter()
                        .all(|word| parts.clone().any(|part| part.starts_with(word))) =>
                {
                    1
                }
                false => 2,
            };
            (rank, !entry.layout.variant.is_empty())
        });
        found
    }
}

fn entry(item: Node<'_, '_>, layout: Layout, countries: &[&str]) -> Entry {
    let name = said(item, "description").to_owned();
    let mut words = format!("{} {layout}", name.to_lowercase());
    for country in countries.iter().filter_map(|code| country(code)) {
        words.push(' ');
        words.push_str(&country.to_lowercase());
    }
    Entry {
        layout,
        name,
        words,
    }
}

fn child<'a, 'i>(node: Node<'a, 'i>, name: &str) -> Option<Node<'a, 'i>> {
    node.children().find(|child| child.has_tag_name(name))
}

fn said<'a>(item: Node<'a, '_>, name: &str) -> &'a str {
    let text = child(item, name).and_then(|node| node.text());
    text.unwrap_or_default().trim()
}

fn countries<'a>(item: Node<'a, '_>) -> Vec<&'a str> {
    let list = child(item, "countryList");
    let codes = list.iter().flat_map(Node::children);
    codes.filter_map(|code| code.text()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn first(list: &List, words: &str) -> String {
        let found = list.find(words);
        let first = found.first().map(|at| list.entries()[*at].name.clone());
        first.unwrap_or_default()
    }

    #[test]
    fn a_layout_is_found_by_language_country_and_code() {
        let list = List::read();
        assert!(list.entries().len() > 300, "{}", list.entries().len());
        for (words, name) in [
            ("german", "German"),
            ("Austria", "German (Austria)"),
            ("de", "German"),
            ("gr", "Greek"),
            ("greece", "Greek"),
            ("english us", "English (US)"),
            ("swiss", ""),
            ("switzerland", "German (Switzerland)"),
            ("dead german no", "German (Austria, no dead keys)"),
            ("no such thing", ""),
        ] {
            assert_eq!(first(&list, words), name, "{words}");
        }
        assert_eq!(list.find("").len(), list.entries().len());
        assert_eq!(
            list.name(&Layout::new("us", "intl")).split(' ').next(),
            Some("English")
        );
        assert_eq!(list.name(&Layout::new("own", "x")), "own(x)");
    }

    #[test]
    fn a_broken_list_is_no_list() {
        assert!(List::of("<xkbConfigRegistry><layoutList>").is_err());
        assert!(List::of("<a/>").unwrap().is_empty());
    }
}
