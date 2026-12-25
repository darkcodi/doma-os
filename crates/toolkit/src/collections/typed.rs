//! Finds an item by the beginning of its name, typed while the list has the keyboard.

use crate::event::Selection;

/// The letters typed one after the other. [`Typed::pick`] finds the item that was meant.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Typed {
    pub text: String,
}

impl Typed {
    /// The item whose name begins like this, counted from the one the keyboard is at. The same letter again and
    /// again goes from one to the next.
    pub fn find<'n>(
        &self,
        from: Option<usize>,
        count: usize,
        name: impl Fn(usize) -> &'n str,
    ) -> Option<usize> {
        let text = self.text.to_lowercase();
        let first = text.chars().next()?;
        let from = from.filter(|from| *from < count);
        // One letter looks for the next item. More letters may still mean the same one.
        let start = match from {
            Some(from) if text.chars().nth(1).is_some() => from,
            Some(from) => from + 1,
            None => 0,
        };
        let search = |text: &str, start: usize| {
            (0..count)
                .map(|step| (start + step) % count)
                .find(|at| begins(name(*at), text))
        };
        search(&text, start).or_else(|| {
            let same = text.chars().all(|letter| letter == first);
            same.then(|| {
                search(
                    first.encode_utf8(&mut [0; 4]),
                    from.map_or(0, |from| from + 1),
                )
            })?
        })
    }

    /// The new selection, or `None` if no name begins like this. Show it with [`Cx::reveal`](crate::Cx::reveal).
    pub fn pick<'n>(
        &self,
        now: &Selection,
        count: usize,
        name: impl Fn(usize) -> &'n str,
    ) -> Option<Selection> {
        self.find(now.lead, count, name).map(Selection::one)
    }
}

fn begins(name: &str, lower: &str) -> bool {
    let mut letters = name.chars().flat_map(char::to_lowercase);
    lower.chars().all(|letter| letters.next() == Some(letter))
}

#[cfg(test)]
mod tests {
    use super::*;

    const NAMES: [&str; 6] = [
        "Desktop",
        "Documents",
        "Downloads",
        "Music",
        "Ölbilder",
        "Projects",
    ];

    fn find(text: &str, from: Option<usize>) -> Option<usize> {
        let typed = Typed { text: text.into() };
        typed.find(from, NAMES.len(), |at| NAMES[at])
    }

    #[test]
    fn a_letter_goes_to_the_next_name_and_around() {
        assert_eq!(find("d", None), Some(0));
        assert_eq!(find("d", Some(0)), Some(1));
        assert_eq!(find("dd", Some(1)), Some(2));
        assert_eq!(find("ddd", Some(2)), Some(0));
    }

    #[test]
    fn more_letters_stay_where_they_fit() {
        assert_eq!(find("do", Some(1)), Some(1));
        assert_eq!(find("dow", Some(1)), Some(2));
        assert_eq!(find("DOW", Some(4)), Some(2));
        assert_eq!(find("ö", Some(0)), Some(4));
    }

    #[test]
    fn nothing_found_changes_nothing() {
        assert_eq!(find("x", Some(3)), None);
        assert_eq!(find("", Some(3)), None);
        assert_eq!(Typed { text: "a".into() }.find(Some(9), 0, |_| ""), None);
    }
}
