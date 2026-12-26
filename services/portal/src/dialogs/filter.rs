//! Which files an app can open: by pattern, such as `*.png`, or by type, such as `image/*`.

use super::text;
use doma_explorer::kinds;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Filter {
    pub name: String,
    pub patterns: Vec<Pattern>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Pattern {
    Glob(String),
    Mime(String),
}

impl Filter {
    /// For the menu, such as `Pictures`.
    pub fn title(&self) -> String {
        let name = text::line(&self.name, 60);
        if !name.is_empty() {
            return name;
        }
        let globs: Vec<&str> = self
            .patterns
            .iter()
            .map(|pattern| match pattern {
                Pattern::Glob(text) | Pattern::Mime(text) => text.as_str(),
            })
            .take(4)
            .collect();
        text::line(&globs.join(", "), 60)
    }

    pub fn fits(&self, name: &str) -> bool {
        self.patterns.iter().any(|pattern| match pattern {
            Pattern::Glob(glob) => matches(glob, name),
            Pattern::Mime(wanted) => is_of_type(kinds::mime_of(name, &[]), wanted),
        })
    }
}

/// `image/png` is an `image/*`. Text is what every plain kind of source and settings is made of.
fn is_of_type(mime: &str, wanted: &str) -> bool {
    let wanted = wanted.trim().to_ascii_lowercase();
    if wanted == "*/*" || wanted == "application/octet-stream" || wanted == mime {
        return true;
    }
    if let Some(group) = wanted.strip_suffix("/*") {
        return mime
            .strip_prefix(group)
            .is_some_and(|rest| rest.starts_with('/'));
    }
    if wanted == "text/plain" {
        return mime.starts_with("text/")
            || matches!(
                mime,
                "application/json" | "application/toml" | "application/yaml" | "application/xml"
            );
    }
    // Two names for one type.
    ALIASES.iter().any(|(one, other)| {
        (*one == wanted && *other == mime) || (*other == wanted && *one == mime)
    })
}

const ALIASES: &[(&str, &str)] = &[
    ("audio/wav", "audio/vnd.wave"),
    ("audio/x-wav", "audio/vnd.wave"),
    ("audio/x-flac", "audio/flac"),
    ("audio/mp3", "audio/mpeg"),
    ("image/jpg", "image/jpeg"),
    ("image/heic", "image/heif"),
    ("image/x-icon", "image/vnd.microsoft.icon"),
    ("text/xml", "application/xml"),
    ("text/x-markdown", "text/markdown"),
    ("application/x-yaml", "application/yaml"),
    ("application/javascript", "text/javascript"),
    ("application/x-gzip", "application/gzip"),
    ("application/x-zip-compressed", "application/zip"),
    ("video/x-msvideo", "video/vnd.avi"),
    ("application/x-rar", "application/vnd.rar"),
];

/// A shell pattern with `*`, `?`, `[abc]`, `[a-z]` and `[!a]`. Capitals don't matter, because nobody means only `.PNG`.
///
/// Works in steps that grow with name times pattern at worst, whatever an app sends.
fn matches(glob: &str, name: &str) -> bool {
    let glob: Vec<char> = glob
        .chars()
        .flat_map(char::to_lowercase)
        .take(1024)
        .collect();
    let name: Vec<char> = name.chars().flat_map(char::to_lowercase).collect();
    let (mut g, mut n) = (0, 0);
    // Where to go on if the present try fails: after the last star, one letter further.
    let mut star: Option<(usize, usize)> = None;
    while n < name.len() {
        let step = match glob.get(g) {
            Some('*') => {
                star = Some((g + 1, n));
                g += 1;
                continue;
            }
            Some('?') => Some(g + 1),
            Some('[') => match class(&glob[g..], name[n]) {
                Some((true, length)) => Some(g + length),
                Some((false, _)) => None,
                // Without an end it is an ordinary bracket.
                None => (name[n] == '[').then_some(g + 1),
            },
            Some('\\') if g + 1 < glob.len() => (glob[g + 1] == name[n]).then_some(g + 2),
            Some(letter) => (*letter == name[n]).then_some(g + 1),
            None => None,
        };
        match (step, star) {
            (Some(next), _) => (g, n) = (next, n + 1),
            (None, Some((after, from))) => {
                star = Some((after, from + 1));
                (g, n) = (after, from + 1);
            }
            (None, None) => return false,
        }
    }
    glob[g..].iter().all(|letter| *letter == '*')
}

/// Whether a letter is in the class at the start of `glob`, and how long the class is.
fn class(glob: &[char], letter: char) -> Option<(bool, usize)> {
    let mut at = 1;
    let not = matches!(glob.get(at), Some('!' | '^'));
    at += usize::from(not);
    let first = at;
    let mut found = false;
    loop {
        let from = *glob.get(at)?;
        if from == ']' && at > first {
            return Some((found != not, at + 1));
        }
        if glob.get(at + 1) == Some(&'-') && glob.get(at + 2).is_some_and(|to| *to != ']') {
            found |= (from..=glob[at + 2]).contains(&letter);
            at += 3;
        } else {
            found |= from == letter;
            at += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patterns_as_apps_send_them() {
        for (glob, name, fits) in [
            ("*.png", "logo.png", true),
            ("*.png", "LOGO.PNG", true),
            ("*.[pP][nN][gG]", "logo.png", true),
            ("*.png", "logo.png.txt", false),
            ("*", "anything", true),
            ("*.*", "Makefile", false),
            ("photo-??.jpg", "photo-07.jpg", true),
            ("photo-??.jpg", "photo-7.jpg", false),
            ("[!.]*", ".env", false),
            ("[a-c]x", "bx", true),
            ("[]]x", "]x", true),
            ("a[b", "a[b", true),
            ("*.tar.*", "a.tar.b.tar.gz", true),
            ("", "a", false),
            ("", "", true),
            ("*.été", "Vacances.ÉTÉ", true),
        ] {
            assert_eq!(matches(glob, name), fits, "{glob} on {name}");
        }
    }

    #[test]
    fn a_nasty_pattern_ends_quickly() {
        let glob = "*a".repeat(400);
        let name = format!("{}b", "a".repeat(255));
        assert!(!matches(&glob, &name));
    }

    #[test]
    fn types_with_their_other_names() {
        let fits = |mime: &str, name: &str| {
            Filter {
                name: String::new(),
                patterns: vec![Pattern::Mime(mime.into())],
            }
            .fits(name)
        };
        assert!(
            fits("image/*", "logo.png")
                && fits("image/png", "logo.png")
                && fits("image/jpg", "a.jpeg")
        );
        assert!(!fits("image/*", "notes.txt") && !fits("imag/*", "logo.png"));
        assert!(fits("text/plain", "shots.toml") && fits("text/plain", "main.rs"));
        assert!(fits("audio/x-wav", "voice.wav") && fits("application/octet-stream", "whatever"));
    }

    #[test]
    fn a_filter_without_a_name_shows_its_patterns() {
        let filter = Filter {
            name: " \n".into(),
            patterns: vec![Pattern::Glob("*.a".into()), Pattern::Mime("b/c".into())],
        };
        assert_eq!(filter.title(), "*.a, b/c");
    }
}
