//! `.env` files: where each value stands, and the references that Doma Keys puts in the place of one.
//!
//! `DATABASE_URL=doma://shop/DATABASE_URL` says that this value is in Doma Keys, in the entry *shop*. `doma keys run` fetches it.

use std::ops::Range;
use zeroize::Zeroizing;

/// What a reference begins with.
const START: &str = "doma://";

/// One value in the text of a file.
pub struct Value {
    pub name: String,
    /// Where it stands, with its quotation marks.
    pub range: Range<usize>,
    /// Without them.
    pub text: Zeroizing<String>,
}

impl Value {
    /// The entry and the name in it, if it is a reference.
    pub fn reference(&self) -> Option<(&str, &str)> {
        // The name of an entry may have a slash in it, and that of a value doesn't.
        let (entry, name) = self.text.strip_prefix(START)?.rsplit_once('/')?;
        (!entry.is_empty() && !name.is_empty()).then_some((entry, name))
    }
}

/// Every value of the file, in its order. **A line that nobody understands is left out,** as the programs do that read such files. It is
/// the same language as in `crates/key-import/src/env.rs`, which has no use for places.
pub fn values(text: &str) -> Vec<Value> {
    let mut found = Vec::new();
    let mut at = if text.starts_with('\u{feff}') { 3 } else { 0 };
    while at < text.len() {
        let line_ends = text[at..].find('\n').map_or(text.len(), |end| at + end);
        let line = &text[at..line_ends];
        let next = (line_ends + 1).min(text.len());
        let sign = line.find('=').filter(|_| !line.trim().starts_with('#'));
        let Some(sign) = sign else {
            at = next;
            continue;
        };
        let name = line[..sign].trim();
        let name = name.strip_prefix("export ").unwrap_or(name).trim();
        if !is_name(name) {
            at = next;
            continue;
        }
        let from = at + sign + 1;
        let from = from + text[from..].len() - text[from..].trim_start_matches([' ', '\t']).len();
        let quote = text[from..]
            .chars()
            .next()
            .filter(|c| ['"', '\'', '`'].contains(c));
        // A private key stands in quotation marks over many lines.
        let quoted = quote.and_then(|quote| quoted(&text[from + 1..], quote));
        let (range, value) = match quoted {
            Some((value, length)) => (from..from + length + 2, value),
            None => {
                let plain = &text[from.min(line_ends)..line_ends];
                // A comment has a space in front. Otherwise it is part of the value, as in a password.
                let plain = &plain[..plain.find(" #").unwrap_or(plain.len())];
                let plain = plain.trim_end();
                (from..from + plain.len(), Zeroizing::new(plain.to_owned()))
            }
        };
        at = text[range.end..]
            .find('\n')
            .map_or(text.len(), |end| range.end + end + 1);
        found.push(Value {
            name: name.into(),
            range,
            text: value,
        });
    }
    found
}

pub(crate) fn is_name(name: &str) -> bool {
    let fine = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '.';
    !name.is_empty() && !name.starts_with(|c: char| c.is_ascii_digit()) && name.chars().all(fine)
}

/// The text up to the closing quotation mark, and how long it is in the file.
fn quoted(text: &str, quote: char) -> Option<(Zeroizing<String>, usize)> {
    let mut found = Zeroizing::new(String::with_capacity(text.len().min(64 * 1024)));
    let mut chars = text.char_indices();
    while let Some((at, c)) = chars.next() {
        match c {
            c if c == quote => return Some((found, at)),
            '\\' if quote == '"' => match chars.next()?.1 {
                'n' => found.push('\n'),
                'r' => found.push('\r'),
                't' => found.push('\t'),
                c @ ('"' | '\\' | '$') => found.push(c),
                c => found.extend(['\\', c]),
            },
            c => found.push(c),
        }
    }
    None
}

/// A value as such a file has it, so that everybody reads the same text out of it again.
pub fn written(value: &str) -> Zeroizing<String> {
    let plain = |c: char| c.is_ascii_alphanumeric() || "_-./:@%+,=~?&*".contains(c);
    let mut text = Zeroizing::new(String::with_capacity(value.len() * 2 + 2));
    if !value.is_empty() && value.chars().all(plain) {
        text.push_str(value);
    } else if !value.contains(['\'', '\n', '\r']) {
        text.push('\'');
        text.push_str(value);
        text.push('\'');
    } else {
        text.push('"');
        for c in value.chars() {
            match c {
                '\n' => text.push_str("\\n"),
                '\r' => text.push_str("\\r"),
                '"' | '\\' | '$' => text.extend(['\\', c]),
                c => text.push(c),
            }
        }
        text.push('"');
    }
    text
}

/// What stands in a file in place of this value.
pub fn reference(entry: &str, name: &str) -> String {
    written(&format!("{START}{entry}/{name}")).to_string()
}

/// `doma://shop/DATABASE_URL`, or the same without its beginning, as somebody types it.
pub fn parse_reference(text: &str) -> Option<(&str, &str)> {
    let text = text.strip_prefix(START).unwrap_or(text);
    text.rsplit_once('/')
        .filter(|(entry, name)| !entry.is_empty() && !name.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = "# Shop\n\
        DATABASE_URL=postgres://sam:p#w@localhost/shop\n\
        export STRIPE_KEY = \"sk_test_1\" # test only\n\
        EMPTY=\n\
        PEM=\"-----BEGIN-----\nA=b\n-----END-----\"\n\
        ESCAPED=\"a\\nb\\\"c\"\n\
        RAW='a\\n$b'\n\
        LATER=1 # one\r\n\
        not a line\n\
        #OFF=1\n\
        IN=doma://shop/IN\n\
        SPACE='doma://Claude API/token'\n\
        OPEN=\"never closed";

    #[test]
    fn each_value_and_its_place() {
        let found = values(FILE);
        let texts: Vec<(&str, &str, &str)> = found
            .iter()
            .map(|value| {
                (
                    value.name.as_str(),
                    value.text.as_str(),
                    &FILE[value.range.clone()],
                )
            })
            .collect();
        assert_eq!(
            texts,
            [
                (
                    "DATABASE_URL",
                    "postgres://sam:p#w@localhost/shop",
                    "postgres://sam:p#w@localhost/shop"
                ),
                ("STRIPE_KEY", "sk_test_1", "\"sk_test_1\""),
                ("EMPTY", "", ""),
                (
                    "PEM",
                    "-----BEGIN-----\nA=b\n-----END-----",
                    "\"-----BEGIN-----\nA=b\n-----END-----\""
                ),
                ("ESCAPED", "a\nb\"c", "\"a\\nb\\\"c\""),
                ("RAW", "a\\n$b", "'a\\n$b'"),
                ("LATER", "1", "1"),
                ("IN", "doma://shop/IN", "doma://shop/IN"),
                (
                    "SPACE",
                    "doma://Claude API/token",
                    "'doma://Claude API/token'"
                ),
                ("OPEN", "\"never closed", "\"never closed"),
            ]
        );
        let references: Vec<_> = found.iter().filter_map(Value::reference).collect();
        assert_eq!(references, [("shop", "IN"), ("Claude API", "token")]);
        assert_eq!(parse_reference("shop/A"), Some(("shop", "A")));
        assert_eq!(parse_reference("doma://a/b/C"), Some(("a/b", "C")));
        assert_eq!(parse_reference("shop"), None);
    }

    #[test]
    fn what_is_written_is_read_again() {
        for value in [
            "sk_live_1",
            "postgres://sam:p#w@localhost/shop",
            "with space # and more",
            "it's",
            "a\nb\r\"$HOME\"\\n'",
            "",
            "ü",
        ] {
            let text = format!("A={}\nB=1\n", *written(value));
            let found = values(&text);
            assert_eq!(found[0].text.as_str(), value, "{text}");
            assert_eq!(found[1].text.as_str(), "1", "{text}");
        }
        assert_eq!(
            reference("shop", "DATABASE_URL"),
            "doma://shop/DATABASE_URL"
        );
        assert_eq!(
            reference("Claude API", "token"),
            "'doma://Claude API/token'"
        );
    }

    #[test]
    fn hostile_files_end() {
        for text in [
            "=",
            "A=",
            "A",
            "\u{feff}",
            "\u{feff}A=1",
            "A=\"",
            "A=\"\\",
            "A='ü",
            "ü=1",
            "\n\n=\n",
        ] {
            for value in values(text) {
                assert!(text.get(value.range).is_some(), "{text:?}");
            }
        }
    }
}
