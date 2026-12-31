//! `.env` files, the usual place for the keys of a project.

use crate::found::Found;
use crate::{Import, Question, Source};
use doma_keys::{Kind, field};
use zeroize::Zeroizing;

/// Reads the values of one project.
///
/// Nothing is worked out: `$HOME` or `$(date)` in a value stays as it is, and is named, because some programs that read
/// these files would replace it. A value that is in Doma Keys already is left alone.
pub fn env(question: &Question, text: &str) -> Import {
    let mut import = Import {
        source: Source::Env,
        ..Import::default()
    };
    let folder = question.folder.trim_end_matches('/');
    // `.env.production` has the same names with other values, so it is an entry of its own.
    let own = question.name.strip_prefix(".env").unwrap_or(&question.name);
    let from = match own {
        "" => format!("project:{folder}"),
        _ => format!("project:{folder}/{}", question.name),
    };
    let mut project = Found::new(Kind::Project, from);
    let title = folder.rsplit('/').next().unwrap_or(folder);
    let more = own.trim_end_matches(".env").trim_start_matches('.');
    let more = if more.is_empty() {
        String::new()
    } else {
        format!(".{more}")
    };
    project.add(field::TITLE, &format!("{title}{more}"));
    project.add(field::FOLDER, folder);
    project.add(field::WAS_IN, &question.path);
    let mut rest = text;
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
                Zeroizing::new(value[..end].trim().to_owned())
            }
        };
        let own = format!("{}{name}", field::VALUE);
        project.fields.retain(|(field, _)| *field != own);
        if is_reference(&text) {
            // What stands here is only its name. It would push the value itself out.
            import
                .remarks
                .push(format!("{name} is in Doma Keys already."));
            continue;
        }
        if quote != Some('\'') && text.contains('$') {
            import.remarks.push(format!(
                "{name} has a $ in it. Doma Keys keeps it as it is and puts nothing in its place."
            ));
        }
        project.add(&own, &text);
    }
    let mut names = project.fields.iter();
    if names.any(|(name, _)| name.starts_with(field::VALUE)) {
        import.entries.push(project.entry());
    }
    import
}

/// `doma://shop/STRIPE_KEY`, which Doma Keys puts in the place of a value. `doma-key-programs` writes and reads it.
fn is_reference(text: &str) -> bool {
    let entry = text
        .strip_prefix("doma://")
        .and_then(|rest| rest.rsplit_once('/'));
    entry.is_some_and(|(entry, name)| !entry.is_empty() && !name.is_empty())
}

fn is_name(name: &str) -> bool {
    let fine = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '.';
    !name.is_empty() && !name.starts_with(|c: char| c.is_ascii_digit()) && name.chars().all(fine)
}

/// The text up to the closing quotation mark, and what comes after it.
fn quoted(text: &str, quote: char) -> Option<(Zeroizing<String>, &str)> {
    let mut found = Zeroizing::new(String::new());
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

    fn shop(name: &str) -> Question {
        Question {
            name: name.into(),
            folder: "/home/sam/Projects/shop".into(),
            path: format!("~/Projects/shop/{name}"),
            passphrase: None,
        }
    }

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
        let import = env(&shop(".env"), text);
        let [entry] = import.entries.as_slice() else {
            panic!("{import:?}")
        };
        assert_eq!(entry.plain(field::TITLE), "shop");
        assert_eq!(entry.plain(field::WAS_IN), "~/Projects/shop/.env");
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
            let own = entry.get(&format!("env/{name}")).unwrap();
            assert_eq!(own.reveal(), value, "{name}");
        }
        assert_eq!(import.left_out, ["Line 11 isn't a value."]);
        assert_eq!(import.remarks.len(), 1);
        assert!(env(&shop(".env"), "# nothing\n").entries.is_empty());
    }

    /// The values are in Doma Keys already, and these words stand in their place. They would push the real ones out.
    #[test]
    fn a_value_that_is_in_doma_keys_stays_there() {
        let text = "PORT=8080\nSTRIPE_KEY=before\nSTRIPE_KEY=doma://shop/STRIPE_KEY\nCLAUDE='doma://Claude API/token'\nSITE=doma://\n";
        let import = env(&shop(".env"), text);
        let entry = &import.entries[0];
        let get = |name: &str| entry.get(name).map(|text| text.reveal());
        assert_eq!(get("env/PORT"), Some("8080"));
        assert_eq!(get("env/SITE"), Some("doma://"));
        assert_eq!((get("env/STRIPE_KEY"), get("env/CLAUDE")), (None, None));
        assert_eq!(
            import.remarks,
            [
                "STRIPE_KEY is in Doma Keys already.",
                "CLAUDE is in Doma Keys already."
            ]
        );
        let all = env(&shop(".env"), "STRIPE_KEY=doma://shop/STRIPE_KEY\n");
        assert!(all.entries.is_empty() && all.remarks.len() == 1);
    }

    #[test]
    fn the_same_project_is_the_same_entry_wherever_it_comes_from() {
        let read = env(&shop(".env"), "PORT=1\n");
        let moved = doma_keys::NewEntry::project("shop", "/home/sam/Projects/shop", []);
        assert_eq!(read.entries[0].plain(field::FROM), moved.plain(field::FROM));
        // Its names are the same, and its values aren't.
        let other = env(&shop(".env.production"), "PORT=2\n");
        assert_eq!(other.entries[0].plain(field::TITLE), "shop.production");
        assert_eq!(
            other.entries[0].plain(field::FROM),
            "project:/home/sam/Projects/shop/.env.production"
        );
        let third = env(&shop("test.env"), "PORT=3\n");
        assert_eq!(third.entries[0].plain(field::TITLE), "shop.test");
    }
}
