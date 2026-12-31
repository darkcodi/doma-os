//! Settings of tools as strangers have written them, and commands for people.

use crate::files::{Got, Root};
use serde_json::Value;
use std::path::Path;

/// Nobody reads more of a command, and the record shouldn't grow with it.
const COMMAND: usize = 2000;

/// A file with settings. `Err` says why Doma can't read it although the tool perhaps can.
pub fn json(root: &Root, at: &Path) -> Result<Option<Value>, String> {
    Ok(match text(root, at)? {
        Some(text) => Some(
            serde_json::from_str(without_comments(&text).as_str())
                .map_err(|_| cant(at, "Doma can't read"))?,
        ),
        None => None,
    })
}

pub fn toml(root: &Root, at: &Path) -> Result<Option<toml::Table>, String> {
    Ok(match text(root, at)? {
        Some(text) => Some(text.parse().map_err(|_| cant(at, "Doma can't read"))?),
        None => None,
    })
}

pub fn text(root: &Root, at: &Path) -> Result<Option<String>, String> {
    match root.read(at) {
        Got::Nothing => Ok(None),
        Got::Outside(to) => Err(format!("{}, outside of the project", to.display())),
        Got::TooLong => Err(cant(at, "is too long to look at")),
        Got::Refused => Err(cant(at, "Doma can't read")),
        Got::Bytes(bytes) => {
            let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes);
            Ok(Some(String::from_utf8_lossy(bytes).into_owned()))
        }
    }
}

fn cant(at: &Path, why: &str) -> String {
    format!("{}, which {why}", at.display())
}

/// Most tools allow comments and a comma at the end, which JSON doesn't have.
fn without_comments(text: &str) -> String {
    let mut out: Vec<u8> = Vec::with_capacity(text.len());
    let bytes = text.as_bytes();
    let mut at = 0;
    let mut in_words = false;
    while at < bytes.len() {
        let (this, next) = (bytes[at], bytes.get(at + 1).copied());
        if in_words {
            out.push(this);
            if this == b'\\' && next.is_some() {
                out.push(bytes[at + 1]);
                at += 1;
            }
            in_words = this != b'"';
        } else if this == b'/' && next == Some(b'/') {
            while at < bytes.len() && bytes[at] != b'\n' {
                at += 1;
            }
            continue;
        } else if this == b'/' && next == Some(b'*') {
            let end = bytes[at + 2..].windows(2).position(|two| two == b"*/");
            at = end.map_or(bytes.len(), |end| at + 2 + end + 2);
            continue;
        } else {
            if matches!(this, b'}' | b']') {
                let last = out.iter().rposition(|byte| !byte.is_ascii_whitespace());
                if let Some(last) = last.filter(|last| out[*last] == b',') {
                    out.remove(last);
                }
            }
            in_words = this == b'"';
            out.push(this);
        }
        at += 1;
    }
    // Only whole characters were taken out or left in.
    String::from_utf8(out).unwrap_or_default()
}

/// A program with its arguments, as somebody would type it.
pub fn command<'a>(words: impl IntoIterator<Item = &'a str>) -> String {
    let quoted = |word: &str| {
        let plain = |c: char| c.is_alphanumeric() || "@%+=:,./-_~".contains(c);
        if !word.is_empty() && word.chars().all(plain) {
            word.to_owned()
        } else {
            format!("'{}'", word.replace('\'', "'\\''"))
        }
    };
    let words: Vec<String> = words.into_iter().map(quoted).collect();
    short(&words.join(" "))
}

/// A command that is a line for a shell already.
pub fn short(line: &str) -> String {
    let line = line.trim();
    match line.char_indices().nth(COMMAND) {
        Some((end, _)) => format!("{}…", &line[..end]),
        None => line.to_owned(),
    }
}

/// For a terminal: one line in which everything can be seen. Some characters would turn the words around or draw over them.
pub fn clean(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        out.push(match c {
            '\n' | '\t' => ' ',
            c if c.is_control() || crate::hidden::is_unseen(c) => '?',
            c => c,
        });
    }
    out
}

/// All words in an array of a setting.
pub fn words(value: &Value) -> Vec<&str> {
    value
        .as_array()
        .map(|all| all.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default()
}

/// The lines between the two `---` at the start of a Markdown file.
pub fn front_matter(text: &str) -> &str {
    let Some(rest) = text.strip_prefix("---") else {
        return "";
    };
    rest.find("\n---").map_or("", |end| &rest[..end])
}

/// `name: value` in a line of YAML, without quotes.
pub fn yaml_value<'a>(line: &'a str, name: &str) -> Option<&'a str> {
    let line = line.trim_start().trim_start_matches("- ").trim_start();
    let rest = line.strip_prefix(name)?.trim_start().strip_prefix(':')?;
    let value = rest.trim().trim_matches(['"', '\'']);
    (!value.is_empty()).then_some(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comments_and_commas_go_and_words_stay() {
        let text = r#"{ // one
            "a": "// no /* comment */ , }", /* two */ "b": [1, 2, /* x */ ], "c": "\"//",
        }"#;
        let value: Value = serde_json::from_str(&without_comments(text)).unwrap();
        assert_eq!(value["a"], "// no /* comment */ , }");
        assert_eq!(value["b"], serde_json::json!([1, 2]));
        assert_eq!(value["c"], "\"//");
        for odd in ["/*", "\"\\", "/", "[,", "\u{fffd}/*é"] {
            without_comments(odd);
        }
    }

    #[test]
    fn a_command_can_be_typed() {
        assert_eq!(command(["sh", "-c", "a 'b'"]), r"sh -c 'a '\''b'\'''");
        assert_eq!(short(&"x".repeat(5000)).chars().count(), COMMAND + 1);
    }

    #[test]
    fn front_matter_ends() {
        assert_eq!(front_matter("---\na: b\n---\ntext"), "\na: b");
        assert_eq!(front_matter("---\nno end"), "");
        assert_eq!(yaml_value("  - path: \"x y\"", "path"), Some("x y"));
    }
}
