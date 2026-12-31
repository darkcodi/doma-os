//! How somebody opens the window of Doma Keys at a certain place: Search, the desk, Control Panel, and a balloon. It is a program of its
//! own, and the session starts it. A second start brings the first window to the front and goes to the same place there.

use crate::Id;

/// Its name for the session manager and in the Start menu.
pub const APP: &str = "keys";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Page {
    #[default]
    Items,
    /// The field for the password.
    Unlock,
    Allowed,
    Log,
    ToLookAt,
    Deleted,
    Computers,
    /// The 24 words: typing them, or making new ones.
    Words,
    Import,
    Export,
    Generator,
    /// **Move in SSH keys…**
    MoveIn,
    OnePassword,
    /// **Put everything back…**, before Doma Keys is turned off.
    PutBack,
}

const PAGES: [(&str, Page); 14] = [
    ("items", Page::Items),
    ("unlock", Page::Unlock),
    ("allowed", Page::Allowed),
    ("log", Page::Log),
    ("to-look-at", Page::ToLookAt),
    ("deleted", Page::Deleted),
    ("computers", Page::Computers),
    ("words", Page::Words),
    ("import", Page::Import),
    ("export", Page::Export),
    ("generator", Page::Generator),
    ("move-in", Page::MoveIn),
    ("1password", Page::OnePassword),
    ("put-back", Page::PutBack),
];

/// Where the window goes.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Place {
    pub page: Page,
    /// This entry is chosen.
    pub entry: Option<Id>,
}

impl Place {
    pub fn page(page: Page) -> Place {
        Place { page, entry: None }
    }

    pub fn entry(id: Id) -> Place {
        Place {
            page: Page::Items,
            entry: Some(id),
        }
    }

    /// The words after `doma-keys`.
    pub fn arguments(&self) -> Vec<String> {
        let name = PAGES.iter().find(|(_, page)| *page == self.page);
        let page = name.map(|(name, _)| format!("--page={name}"));
        let entry = self.entry.as_ref().map(|id| format!("--entry={id}"));
        page.into_iter().chain(entry).collect()
    }

    /// What isn't known is left out, because it can be from a newer Doma or a stranger.
    pub fn of(arguments: &[String]) -> Place {
        let after = |start: &str| {
            arguments
                .iter()
                .rev()
                .find_map(|word| word.strip_prefix(start))
        };
        let page = after("--page=").and_then(|name| PAGES.iter().find(|(known, _)| *known == name));
        Place {
            page: page.map(|(_, page)| *page).unwrap_or_default(),
            entry: after("--entry=").and_then(Id::parse),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_place_comes_back() {
        let id = Id::parse("0123456789abcdef0123456789abcdef").unwrap();
        let pages = PAGES.iter().map(|(_, page)| Place::page(*page));
        for place in pages.chain([Place::entry(id)]) {
            assert_eq!(Place::of(&place.arguments()), place);
        }
        let odd = ["--entry=../x".to_owned(), "--page=moon".into(), "x".into()];
        assert_eq!(Place::of(&odd), Place::default());
    }
}
