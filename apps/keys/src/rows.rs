//! What the list shows: which entries belong to a place at the left, which ones fit what somebody types under **Find**, and their order.

use doma_keys::{Field, Id, Kind, Row, Used, field, is_secret};
use doma_toolkit::Columns;
use std::cmp::Ordering;
use std::collections::BTreeMap;

/// What is chosen at the left.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Where {
    All,
    Kind(Kind),
    /// Kinds from a newer Doma, together.
    Others,
    /// The passwords of apps, which only show if somebody wants that.
    Apps,
    Allowed,
    Log,
    ToLookAt,
    Deleted,
}

impl Where {
    /// The last part of its ID, also in what is saved. The same for each version.
    pub fn key(&self) -> &str {
        match self {
            Where::All => "all",
            Where::Kind(kind) => kind.as_str(),
            Where::Others => "others",
            Where::Apps => "apps",
            Where::Allowed => "allowed",
            Where::Log => "log",
            Where::ToLookAt => "to-look-at",
            Where::Deleted => "deleted",
        }
    }

    pub fn title(&self) -> &str {
        match self {
            Where::All => "All items",
            Where::Kind(kind) => kind.several(),
            Where::Others => "Others",
            Where::Apps => Kind::App.several(),
            Where::Allowed => "Allowed now",
            Where::Log => "Log",
            Where::ToLookAt => "To look at",
            Where::Deleted => "Deleted",
        }
    }

    pub fn icon(&self) -> &'static str {
        match self {
            Where::All => "key",
            Where::Kind(kind) => icon(kind),
            Where::Others => "unknown-device",
            Where::Apps => icon(&Kind::App),
            Where::Allowed => "shield-on",
            Where::Log => "history",
            Where::ToLookAt => "warning",
            Where::Deleted => "trash-full",
        }
    }

    /// Whether the list has entries, and the lower half their tabs.
    pub fn has_entries(&self) -> bool {
        !matches!(self, Where::Allowed | Where::Log | Where::ToLookAt)
    }

    pub fn has(&self, row: &Row) -> bool {
        let is_there = row.deleted.is_none();
        match self {
            Where::All => is_there,
            Where::Kind(kind) => is_there && row.kind == *kind,
            Where::Others => is_there && matches!(row.kind, Kind::Other(_)),
            Where::Apps => is_there && row.kind == Kind::App,
            Where::Deleted => !is_there,
            Where::Allowed | Where::Log | Where::ToLookAt => false,
        }
    }
}

pub fn icon(kind: &Kind) -> &'static str {
    match kind {
        Kind::Login => "browser",
        Kind::SshKey => "key-file",
        Kind::Token => "smart-card",
        Kind::Project => "projects",
        Kind::Note => "note",
        Kind::App => "apps",
        Kind::Other(_) => "unknown-device",
    }
}

/// `an SSH key`, for a sentence.
pub fn a(kind: &Kind) -> &'static str {
    match kind {
        Kind::Login => "a login",
        Kind::SshKey => "an SSH key",
        Kind::Token => "a token",
        Kind::Project => "a project",
        Kind::Note => "a note",
        Kind::App => "the password of an app",
        Kind::Other(_) => "something newer",
    }
}

/// The vault of 1Password that it is from, if others can write in there, too. Then its title and its website can be from somebody else.
///
/// It is short, and has to stand in a place of its own: a long title must not push it out of sight.
pub fn shared(row: &Row) -> Option<String> {
    let vault = doma_guard::clean(&row.shared, 20);
    (!vault.is_empty()).then(|| format!("in {vault}"))
}

/// Every word has to be somewhere in what the list knows of an entry. The values themselves aren't there.
pub fn fits(row: &Row, words: &str) -> bool {
    let texts = [&row.title, &row.about, &row.user, &row.folder, &row.shared].into_iter();
    let more = [&row.websites, &row.tags, &row.values]
        .into_iter()
        .flatten();
    let all: Vec<String> = texts.chain(more).map(|text| text.to_lowercase()).collect();
    let words = words.to_lowercase();
    words
        .split_whitespace()
        .all(|word| all.iter().any(|text| text.contains(word)))
}

/// The same for a line of the log or anything else with some texts.
pub fn has_words(texts: &[&str], words: &str) -> bool {
    let words = words.to_lowercase();
    words
        .split_whitespace()
        .all(|word| texts.iter().any(|text| text.to_lowercase().contains(word)))
}

/// When entries were used last before somebody clicked **Show** or **Copy** in this window.
pub type Before = BTreeMap<Id, Option<Used>>;

/// Which of these show, in the order of the columns.
///
/// **An entry stays where it is while somebody uses it here.** Otherwise each **Copy** would take it from under the pointer to the top of the
/// list.
pub fn arranged(
    rows: &[Row],
    before: &Before,
    fits: impl Fn(&Row) -> bool,
    columns: &Columns,
) -> Vec<usize> {
    let used = |row: &Row| match before.get(&row.id) {
        Some(before) => before.clone(),
        None => row.used.clone(),
    };
    let mut list: Vec<usize> = (0..rows.len()).filter(|at| fits(&rows[*at])).collect();
    let (by, backwards) = columns.sort().unwrap_or(("name", false));
    let name = |row: &Row| (row.title.to_lowercase(), row.about.to_lowercase());
    // What was never used is at the end in both directions.
    let order = |a: &Row, b: &Row| match by {
        "for" => a.about.to_lowercase().cmp(&b.about.to_lowercase()),
        "used" => used(a)
            .map(|used| used.at)
            .cmp(&used(b).map(|used| used.at)),
        "by" => {
            let who = |row: &Row| used(row).map(|used| used.by.to_lowercase());
            who(a).cmp(&who(b))
        }
        "deleted" | "goes" => a.deleted.cmp(&b.deleted),
        _ => name(a).cmp(&name(b)),
    };
    let is_empty = |row: &Row| matches!(by, "used" | "by") && used(row).is_none();
    list.sort_by(|a, b| {
        let (a, b) = (&rows[*a], &rows[*b]);
        let order = match backwards {
            true => order(b, a),
            false => order(a, b),
        };
        let empty = is_empty(a).cmp(&is_empty(b));
        // Two with the same are in the order of their names, whichever way the column goes.
        empty
            .then(order)
            .then_with(|| name(a).cmp(&name(b)))
            .then(Ordering::Equal)
    });
    list
}

/// The fields of an entry in the order in which people want them, without those that have a place of their own.
pub fn in_order<'a>(kind: &Kind, fields: &'a [Field]) -> Vec<&'a Field> {
    const FIRST: [&str; 9] = [
        field::USER,
        field::PASSWORD,
        field::NEW_PASSWORD,
        field::CODE,
        field::TOKEN,
        field::PUBLIC_KEY,
        field::PRIVATE_KEY,
        field::FILE,
        field::PASSKEY,
    ];
    let place = |name: &str| {
        let first = FIRST.iter().position(|first| name.starts_with(first));
        let later = match () {
            _ if name.starts_with(field::WEBSITE) => 20,
            _ if name.starts_with(field::VALUE) => 21,
            _ if is_secret(kind, name) => 22,
            _ if name.starts_with(field::MORE) => 23,
            _ if name.starts_with(field::NOTE) => 24,
            _ => 25,
        };
        first.unwrap_or(later)
    };
    let mut there: Vec<&Field> = fields.iter().filter(|field| !field.is_gone).collect();
    // `website 10` is after `website 2`.
    let number = |name: &str| {
        let number = name
            .rsplit_once(' ')
            .and_then(|(_, number)| number.parse::<u32>().ok());
        number.unwrap_or(1)
    };
    there.sort_by_key(|field| (place(&field.name), number(&field.name), field.name.clone()));
    there
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view;
    use doma_keys::fake::content;

    fn titles(rows: &[Row], list: &[usize]) -> Vec<String> {
        list.iter().map(|at| rows[*at].title.clone()).collect()
    }

    #[test]
    fn the_last_used_come_first_as_in_the_picture() {
        let rows = content::rows(&content::now());
        let all = arranged(
            &rows,
            &Before::new(),
            |row| Where::All.has(row),
            &view::columns(),
        );
        let titles = titles(&rows, &all);
        let picture = [
            "PC",
            "gh",
            "shop",
            "npm",
            "Server",
            "GitHub",
            "Wi-Fi at home",
            "Claude API",
            "Hetzner",
            "weather-bot",
        ];
        assert_eq!(titles[..10], picture);
        assert_eq!(titles[14..], ["GitHub recovery codes", "Laptop", "npm"]);
        assert_eq!(titles.len(), 17);
    }

    #[test]
    fn find_looks_at_names_and_never_at_values() {
        let rows = content::rows(&content::now());
        let found = |words: &str| {
            let list = arranged(
                &rows,
                &Before::new(),
                |row| fits(row, words),
                &view::columns(),
            );
            titles(&rows, &list)
        };
        assert_eq!(found("stripe"), ["shop"]);
        assert_eq!(found("SAM 10.0"), ["Server"]);
        assert_eq!(found("github.com").len(), 4);
        assert!(found("battery").is_empty());
    }

    #[test]
    fn a_newer_kind_has_a_place() {
        let mut row = content::rows(&content::now()).remove(0);
        row.kind = Kind::Other("hologram".into());
        assert!(Where::All.has(&row) && Where::Others.has(&row));
        assert_eq!(icon(&row.kind), "unknown-device");
    }
}
