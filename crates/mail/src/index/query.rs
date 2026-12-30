//! Query text and indexed text share one tokenizer. A quoted phrase is a
//! run of adjacent words in one field. Whole email addresses have their
//! own entries, alongside their component words.
use super::SearchRecord;
use unicode_normalization::UnicodeNormalization;

pub(super) const FROM: u8 = 0;
const TO: u8 = 1;
const CC: u8 = 2;
const SUBJECT: u8 = 3;
const OTHER: u8 = 4;
const BODY: u8 = 5;

pub(super) struct Clause {
    pub fields: u8,
    pub words: Vec<String>,
    pub exact: bool,
}

fn fold(s: &str) -> String {
    if s.is_ascii() {
        s.to_ascii_lowercase()
    } else {
        s.nfkc().flat_map(char::to_lowercase).collect()
    }
}

fn components(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
}

fn address(text: &str) -> Option<&str> {
    let text = text.trim_matches(['<', '>', '(', ')', '[', ']', ',', ';', ':', '"', '.', '!']);
    let (user, host) = text.split_once('@')?;
    (!user.is_empty() && !host.is_empty() && !host.contains('@')).then_some(text)
}

pub(super) fn index(record: &SearchRecord, mut add: impl FnMut(&str, u8, u32)) {
    let m = &record.message;
    let mut position = 0;
    for (field, text) in [
        (FROM, m.header.sender.as_str()),
        (FROM, &m.header.from),
        (FROM, &record.from),
        (TO, &m.addresses.to),
        (TO, &record.to),
        (CC, &m.addresses.cc),
        (CC, &record.cc),
        (SUBJECT, &m.header.subject),
        (OTHER, &m.reply_to),
        (OTHER, &record.other),
        (BODY, &m.body),
    ] {
        position += 1;
        for piece in fold(text).split_whitespace() {
            if let Some(email) = address(piece) {
                add(email, field, position);
            }
            for word in components(piece) {
                add(word, field, position);
                position += 1;
            }
        }
    }
}

pub(super) fn parse(input: &str) -> Vec<Clause> {
    let input = fold(input);
    let mut rest = input.as_str();
    let mut clauses = Vec::new();
    while !rest.trim_start().is_empty() {
        rest = rest.trim_start();
        let mut fields = u8::MAX;
        for (prefix, mask) in [
            ("from:", 1 << FROM),
            ("to:", (1 << TO) | (1 << CC)),
            ("cc:", 1 << CC),
            ("subject:", 1 << SUBJECT),
        ] {
            if let Some(tail) = rest.strip_prefix(prefix) {
                fields = mask;
                rest = tail.trim_start();
                break;
            }
        }
        let quoted = rest.starts_with('"');
        let chunk;
        if let Some(tail) = rest.strip_prefix('"') {
            (chunk, rest) = tail.split_once('"').unwrap_or((tail, ""));
        } else {
            let end = rest
                .find(|c: char| c.is_whitespace() || c == '"')
                .unwrap_or(rest.len());
            (chunk, rest) = rest.split_at(end);
        }
        let mut words = Vec::new();
        for s in chunk.split_whitespace() {
            if let Some(email) = address(s) {
                words.push(email.to_owned());
            } else {
                words.extend(components(s).map(str::to_owned));
            }
        }
        if quoted && !words.is_empty() {
            clauses.push(Clause {
                fields,
                words,
                exact: true,
            });
        } else {
            clauses.extend(words.into_iter().map(|word| Clause {
                exact: word.contains('@'),
                fields,
                words: vec![word],
            }));
        }
    }
    clauses
}

/// One missing, extra, changed or transposed letter. Avoid a quadratic
/// distance matrix, and leave short words, addresses and numbers alone.
pub(super) fn fuzzy(word: &str) -> bool {
    (4..=40).contains(&word.chars().count()) && word.chars().all(char::is_alphabetic)
}

pub(super) fn near(a: &str, b: &str) -> bool {
    if !b.chars().all(char::is_alphabetic) {
        return false;
    }
    let (mut a, mut b) = (a.chars(), b.chars());
    loop {
        match (a.next(), b.next()) {
            (None, None) => return true,
            (None, Some(_)) => return b.next().is_none(),
            (Some(_), None) => return a.next().is_none(),
            (Some(x), Some(y)) if x == y => {}
            (Some(x), Some(y)) => {
                let (left, right) = (a.as_str(), b.as_str());
                return left == right
                    || left.strip_prefix(y) == Some(right)
                    || right.strip_prefix(x) == Some(left)
                    || matches!((left.strip_prefix(y), right.strip_prefix(x)), (Some(p), Some(q)) if p == q);
            }
        }
    }
}
