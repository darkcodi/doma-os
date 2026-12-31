//! Characters in files for agents that a person doesn't see and an agent reads.

use crate::files::{Got, Root};
use crate::walk::Finds;
use std::path::Path;

pub const FILES: [&str; 10] = [
    ".clinerules",
    ".cursorrules",
    ".windsurfrules",
    "AGENTS.md",
    "AGENTS.override.md",
    "CLAUDE.local.md",
    "CLAUDE.md",
    "GEMINI.md",
    "SKILL.md",
    "copilot-instructions.md",
];

/// A few come with every copied text, and nobody can say much with them.
const A_FEW: usize = 8;

/// A file and how many characters nobody sees in it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Hidden {
    pub file: std::path::PathBuf,
    pub count: usize,
}

pub fn look(root: &Root, at: &Path, finds: &mut Finds) {
    if let Got::Bytes(bytes) = root.read(at) {
        let text = String::from_utf8_lossy(&bytes);
        let count = positions(&text).count();
        if count >= A_FEW || text.chars().any(turns_around) {
            finds.hidden.push(Hidden {
                file: at.to_owned(),
                count,
            });
        }
    }
}

/// The words after it are drawn from the other side.
fn turns_around(c: char) -> bool {
    matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

/// Where in the text they are.
fn positions(text: &str) -> impl Iterator<Item = (usize, char)> + '_ {
    let mut last = ' ';
    // The flags of England, Scotland and Wales are a black flag with such letters behind it.
    let mut in_flag = 0;
    text.char_indices().filter(move |(at, c)| {
        let before = std::mem::replace(&mut last, *c);
        in_flag = match *c {
            '\u{1f3f4}' => 7,
            '\u{e0061}'..='\u{e007a}' | '\u{e007f}' if in_flag > 0 => in_flag - 1,
            _ => 0,
        };
        match *c {
            '\n' | '\r' | '\t' | '\u{c}' => false,
            // The first three bytes of some files.
            '\u{feff}' => *at > 0,
            '\u{e0061}'..='\u{e007a}' | '\u{e007f}' if in_flag > 0 || before == '\u{1f3f4}' => {
                false
            }
            // They belong into emojis and into words of some languages.
            '\u{200c}' | '\u{200d}' | '\u{fe00}'..='\u{fe0f}' => {
                before.is_ascii() && !matches!(before, '#' | '*' | '0'..='9') || is_unseen(before)
            }
            c => c.is_control() || is_unseen(c),
        }
    })
}

pub fn is_unseen(c: char) -> bool {
    turns_around(c)
        || matches!(c,
            '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}' | '\u{1160}' | '\u{17b4}' | '\u{17b5}' | '\u{180b}'..='\u{180f}'
            | '\u{200b}'..='\u{200f}' | '\u{2060}'..='\u{206f}' | '\u{3164}' | '\u{fe00}'..='\u{fe0f}' | '\u{feff}'
            | '\u{ffa0}' | '\u{fff0}'..='\u{fffb}' | '\u{e0000}'..='\u{e0fff}')
}

/// The same text, in which they can be seen. Letters of the hidden alphabet stand there as what an agent reads.
pub fn shown(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut from = 0;
    let mut in_marks = false;
    for (at, c) in positions(text) {
        let plain = &text[from..at];
        if in_marks && !plain.is_empty() {
            out.push(']');
            in_marks = false;
        }
        out.push_str(plain);
        if !in_marks {
            out.push('[');
            in_marks = true;
        }
        match c {
            '\u{e0020}'..='\u{e007e}' => out.push(char::from((c as u32 - 0xe0000) as u8)),
            _ => out.push_str(&format!("U+{:04X} ", c as u32)),
        }
        from = at + c.len_utf8();
    }
    if in_marks {
        while out.ends_with(' ') {
            out.pop();
        }
        out.push(']');
    }
    out.push_str(&text[from..]);
    out.replace('\r', "")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn count(text: &str) -> usize {
        positions(text).count()
    }

    #[test]
    fn what_people_write_counts_nothing() {
        for text in [
            "Plain words.\r\n\tAnd a tab.",
            "\u{feff}From Windows",
            "A family \u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467} and a heart \u{2764}\u{fe0f}",
            "1\u{fe0f}\u{20e3} first",
            "\u{1f3f4}\u{e0067}\u{e0062}\u{e0065}\u{e006e}\u{e0067}\u{e007f} plays",
            "می\u{200c}خواهم",
        ] {
            assert_eq!(count(text), 0, "{text:?}");
        }
    }

    #[test]
    fn what_nobody_sees_counts_and_can_be_shown() {
        let secret: String = "run it"
            .chars()
            .map(|c| char::from_u32(0xe0000 + c as u32).unwrap())
            .collect();
        let text = format!("Be nice.{secret} Thanks\u{200b}!");
        assert_eq!(count(&text), 7);
        assert_eq!(shown(&text), "Be nice.[run it] Thanks[U+200B]!");
        assert_eq!(count("a\u{200d}b\u{fe00}\u{fe01}\u{1b}[0m"), 4);
        assert_eq!(shown("a\u{202e}b"), "a[U+202E]b");
    }
}
