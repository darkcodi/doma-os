//! The names of what is in Doma Keys. The service gives this program names and never a value (`crates/keys/src/rights.rs`).

use crate::model::{Entry, Input};
use doma_keys::window::Place;
use doma_keys::{Client, Kind, Refusal, Row};

fn picture(kind: &Kind) -> &'static str {
    match kind {
        Kind::Login => "browser",
        Kind::SshKey => "key-file",
        Kind::Token => "smart-card",
        Kind::Project => "projects",
        Kind::Note => "note",
        Kind::App | Kind::Other(_) => "key",
    }
}

fn entry(row: Row) -> Entry {
    // A name can come from a file that somebody has imported.
    let clean = |text: &str| doma_guard::clean(text, 100);
    // Others can write in that vault, so the name can be from somebody else.
    let vault = doma_guard::clean(&row.shared, 20);
    let about = match (vault.is_empty(), clean(&row.about)) {
        (true, about) => about,
        (false, about) if about.is_empty() => {
            format!("In the vault {vault}, which others can change, too")
        }
        (false, about) => format!("In the vault {vault}, which others can change, too: {about}"),
    };
    Entry {
        name: clean(&row.title),
        about,
        picture: picture(&row.kind),
        words: Place::entry(row.id).arguments(),
    }
}

/// Asks the service, and waits for it. `None` if there is nothing to tell: it is locked, or there is none.
pub fn read() -> Option<Input> {
    let rows = Client::connect().and_then(|mut keys| match keys.status()?.is_open() {
        true => keys.rows(),
        false => Err(Refusal::Locked),
    });
    let rows = rows.ok()?.into_iter();
    let there = rows.filter(|row| row.deleted.is_none());
    Some(Input::Entries(there.map(entry).collect()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use doma_keys::fake::content;

    #[test]
    fn a_deleted_one_isnt_found_and_no_id_shows() {
        let rows = content::rows(&content::now());
        let github = rows.iter().find(|row| row.title == "GitHub").unwrap();
        let shown = entry(github.clone());
        assert_eq!(
            (shown.name.as_str(), shown.about.as_str()),
            ("GitHub", "sam")
        );
        assert_eq!(Place::of(&shown.words).entry, Some(github.id.clone()));
        let said = format!("{:?}", Input::Entries(vec![shown]));
        assert!(!said.contains("GitHub"), "{said}");
    }

    #[test]
    fn one_that_others_can_change_says_so() {
        let mut rows = content::rows(&content::now());
        let github = rows.iter_mut().find(|row| row.title == "GitHub").unwrap();
        github.shared = "Family".into();
        assert_eq!(
            entry(github.clone()).about,
            "In the vault Family, which others can change, too: sam"
        );
    }
}
