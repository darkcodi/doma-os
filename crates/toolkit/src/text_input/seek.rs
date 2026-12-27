//! Looks for words in a text that is kept in parts.

use std::{ops::Range, sync::Arc};

/// Where this is written within `range`: the first place there, or the last one if it doesn't look forward. The words may go on
/// from one part into the next, but have no line break.
pub(super) fn seek(
    parts: &[Arc<str>],
    what: &str,
    case: bool,
    range: Range<usize>,
    forward: bool,
) -> Option<Range<usize>> {
    if what.is_empty() {
        return None;
    }
    let ends = parts.iter().scan(0, |end, part| {
        *end += part.len();
        Some(*end)
    });
    let starts: Vec<usize> = std::iter::once(0).chain(ends).collect();
    let find = |at: usize| {
        let (part, start) = (&parts[at], starts[at]);
        if start >= range.end || start + part.len() <= range.start {
            return None;
        }
        // A line that is cut in two goes on in the next part.
        let mut joined = String::new();
        let mut text: &str = part;
        if !part.ends_with('\n')
            && let Some(next) = parts.get(at + 1)
        {
            joined.push_str(part);
            joined.push_str(&next[..next.floor_char_boundary(what.len() * 4)]);
            text = &joined;
        }
        let from = range.start.saturating_sub(start).min(text.len());
        let to = (range.end - start).min(text.len());
        let is_here = |found: &Range<usize>| found.start < part.len() && found.end <= to;
        let found = if case {
            exact(text, what, from, to, forward).filter(is_here)
        } else {
            folded(text, what, from, to.min(part.len()), forward, is_here)
        };
        found.map(|found| start + found.start..start + found.end)
    };
    if forward {
        (0..parts.len()).find_map(find)
    } else {
        (0..parts.len()).rev().find_map(find)
    }
}

/// Whether two words are the same.
pub(super) fn is(text: &str, what: &str, case: bool) -> bool {
    if case {
        text == what
    } else {
        begins(text, what) == Some(text.len())
    }
}

fn exact(text: &str, what: &str, from: usize, to: usize, forward: bool) -> Option<Range<usize>> {
    let part = &text.as_bytes()[from..to];
    let at = if forward {
        memchr::memmem::find(part, what.as_bytes())
    } else {
        memchr::memmem::rfind(part, what.as_bytes())
    }?;
    Some(from + at..from + at + what.len())
}

fn folded(
    text: &str,
    what: &str,
    from: usize,
    to: usize,
    forward: bool,
    is_here: impl Fn(&Range<usize>) -> bool,
) -> Option<Range<usize>> {
    let first = fold(what.chars().next()?);
    let try_at = |at: usize| {
        let long = begins(&text[at..], what)?;
        Some(at..at + long).filter(&is_here)
    };
    let part = &text[from..to];
    // `k` and `s` have relatives outside of ASCII: the sign for Kelvin, and an old long s.
    if first.is_ascii() && !matches!(first, 'k' | 's') {
        let (one, other) = (first as u8, first.to_ascii_uppercase() as u8);
        let mut places = memchr::memchr2_iter(one, other, part.as_bytes()).map(|at| from + at);
        return if forward {
            places.find_map(try_at)
        } else {
            places.rev().find_map(try_at)
        };
    }
    let mut places = part
        .char_indices()
        .filter(|(_, letter)| fold(*letter) == first)
        .map(|(at, _)| from + at);
    if forward {
        places.find_map(try_at)
    } else {
        places.rev().find_map(try_at)
    }
}

/// How long the beginning of the text is that is the same as this, whether in upper or lower case.
fn begins(text: &str, what: &str) -> Option<usize> {
    let mut letters = text.chars();
    for own in what.chars() {
        if fold(letters.next()?) != fold(own) {
            return None;
        }
    }
    Some(text.len() - letters.as_str().len())
}

fn fold(letter: char) -> char {
    match letter {
        'ς' => 'σ',
        'ſ' => 's',
        _ if letter.is_ascii() => letter.to_ascii_lowercase(),
        _ => {
            let mut lower = letter.to_lowercase();
            lower
                .next()
                .filter(|_| lower.next().is_none())
                .unwrap_or(letter)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all(parts: &[&str], what: &str, case: bool) -> Vec<Range<usize>> {
        let parts: Vec<Arc<str>> = parts.iter().map(|part| Arc::from(*part)).collect();
        let end = parts.iter().map(|part| part.len()).sum();
        let mut found = Vec::new();
        let mut from = 0;
        while let Some(next) = seek(&parts, what, case, from..end, true) {
            from = next.end;
            found.push(next);
        }
        let mut back = Vec::new();
        let mut to = end;
        while let Some(next) = seek(&parts, what, case, 0..to, false) {
            to = next.start;
            back.insert(0, next);
        }
        assert_eq!(found, back, "the same in both directions");
        found
    }

    #[test]
    fn words_are_found_in_any_case_and_script() {
        assert_eq!(
            all(&["Bread, bread, bread"], "bread", true),
            [7..12, 14..19]
        );
        assert_eq!(
            all(&["Bread and bread\n", "BREAD"], "bread", false),
            [0..5, 10..15, 16..21]
        );
        assert_eq!(all(&["Спасибо, СПАСИБО"], "спасибо", false).len(), 2);
        assert_eq!(all(&["Kelvin: \u{212a}, k"], "k", false).len(), 3);
        assert_eq!(all(&["ὈΔΟΣ οδός"], "ός", false).len(), 1);
        assert!(all(&["abc"], "", false).is_empty());
        assert!(all(&["abc"], "abcd", false).is_empty());
    }

    #[test]
    fn a_word_goes_on_in_the_next_part() {
        assert_eq!(
            all(&["a long li", "ne with a line"], "line", false),
            [7..11, 19..23]
        );
        assert_eq!(
            all(&["a long li", "ne with a line"], "line", true),
            [7..11, 19..23]
        );
        assert_eq!(all(&["да", "ша и Даша"], "даша", false).len(), 2);
    }
}
