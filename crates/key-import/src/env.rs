//! `.env` files, the usual place for the keys of a project.

use crate::found::{Found, Import};

/// Reads the values of one project. `folder` is where it is.
///
/// Nothing is worked out: `$HOME` or `$(date)` in a value stays as it is, and is named, because some programs that read
/// these files would replace it.
pub fn env(folder: &str, text: &str) -> Import {
    let mut import = Import::default();
    let mut project = Found::new("project", format!("project:{folder}"));
    let title = folder.trim_end_matches('/').rsplit('/').next();
    project.add("title", title.unwrap_or(folder));
    project.add("folder", folder);
    let mut rest = text.trim_start_matches('\u{feff}');
    let mut number = 0;
    while !rest.is_empty() {
        let (line, after) = rest.split_once('\n').unwrap_or((rest, ""));
        number += 1;
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            rest = after;
            continue;
        }
        let named = trimmed.strip_prefix("export ").unwrap_or(trimmed);
        let name = named.split_once('=').map(|(name, _)| name.trim());
        let Some(name) = name.filter(|name| is_name(name)) else {
            import
                .left_out
                .push(format!("Line {number} isn't a value."));
            rest = after;
            continue;
        };
        let start = line.find('=').unwrap_or(0) + 1;
        let value = rest[start..].trim_start_matches([' ', '\t']);
        let quote = value
            .chars()
            .next()
            .filter(|c| ['"', '\'', '`'].contains(c));
        let text = match quote.and_then(|quote| quoted(&value[1..], quote)) {
            Some((text, left)) => {
                number += value[..value.len() - left.len()].matches('\n').count();
                rest = left.split_once('\n').map_or("", |(_, after)| after);
                text
            }
            None => {
                rest = after;
                let value = value.split('\n').next().unwrap_or_default();
                // A comment has a space in front. Otherwise it is part of the value, as in a password.
                let end = value.find(" #").unwrap_or(value.len());
                value[..end].trim().to_owned()
            }
        };
        if quote != Some('\'') && text.contains('$') {
            import.left_out.push(format!(
                "{name} has a $ in it. Doma Keys keeps it as it is and puts nothing in its place."
            ));
        }
        project
            .fields
            .retain(|(field, _)| *field != format!("env/{name}"));
        project.add(&format!("env/{name}"), &text);
    }
    if project
        .fields
        .iter()
        .any(|(name, _)| name.starts_with("env/"))
    {
        import.found.push(project);
    }
    import
}

fn is_name(name: &str) -> bool {
    let fine = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '.';
    !name.is_empty() && !name.starts_with(|c: char| c.is_ascii_digit()) && name.chars().all(fine)
}

/// The text up to the closing quotation mark, and what comes after it.
fn quoted(text: &str, quote: char) -> Option<(String, &str)> {
    let mut found = String::new();
    let mut chars = text.char_indices();
    while let Some((at, c)) = chars.next() {
        match c {
            c if c == quote => return Some((found, &text[at + 1..])),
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_usual_file() {
        let text = "# Shop\n\
            DATABASE_URL=postgres://sam:p#w@localhost/shop\n\
            export STRIPE_KEY = \"sk_test_1\" # test only\n\
            EMPTY=\n\
            PEM=\"-----BEGIN-----\nabc\n-----END-----\"\n\
            ESCAPED=\"a\\nb\\\"c\"\n\
            RAW='a\\n$b'\n\
            LATER=1 # one\r\n\
            not a line\n\
            LATER=2\n\
            HOME_OF=\"$HOME/x\"\n\
            OPEN=\"never closed";
        let import = env("~/Projects/shop", text);
        let [shop] = import.found.as_slice() else {
            panic!("{import:?}")
        };
        assert_eq!(shop.get("title"), Some("shop"));
        for (name, value) in [
            ("DATABASE_URL", "postgres://sam:p#w@localhost/shop"),
            ("STRIPE_KEY", "sk_test_1"),
            ("PEM", "-----BEGIN-----\nabc\n-----END-----"),
            ("ESCAPED", "a\nb\"c"),
            ("RAW", "a\\n$b"),
            ("LATER", "2"),
            ("HOME_OF", "$HOME/x"),
            ("OPEN", "\"never closed"),
        ] {
            assert_eq!(shop.get(&format!("env/{name}")), Some(value), "{name}");
        }
        assert_eq!(import.left_out.len(), 2, "{:?}", import.left_out);
        assert!(
            import.left_out[0].starts_with("Line 11 "),
            "{:?}",
            import.left_out
        );
        assert!(env("~/x", "# nothing\n").found.is_empty());
    }
}
