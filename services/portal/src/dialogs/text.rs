//! Text from other programs, made fit to be shown.

/// One line of at most `longest` letters. Without line breaks, invisible letters, or marks that turn the direction of the
/// text around, which could make one name look like another.
pub fn line(text: &str, longest: usize) -> String {
    // A hostile app can send megabytes. Nobody reads more than the beginning.
    let mut out = String::new();
    let mut letters = 0;
    let mut gap = false;
    for letter in text.chars().take(longest * 8 + 64) {
        if letter.is_whitespace() || letter.is_control() {
            gap = !out.is_empty();
            continue;
        }
        if is_hidden(letter) {
            continue;
        }
        if letters + usize::from(gap) >= longest {
            out.push('…');
            return out;
        }
        if std::mem::take(&mut gap) {
            out.push(' ');
            letters += 1;
        }
        out.push(letter);
        letters += 1;
    }
    out
}

/// Several lines, each cleaned, at most `lines` of them.
pub fn paragraph(text: &str, longest: usize, lines: usize) -> String {
    let start: String = text.chars().take(longest * 8 + 64).collect();
    let lines: Vec<String> = start
        .lines()
        .map(|l| line(l, longest))
        .filter(|l| !l.is_empty())
        .take(lines)
        .collect();
    lines.join("\n")
}

/// The label of a button or tick box. An underscore marks the access key, and two of them are one underscore.
pub fn label(text: &str, longest: usize) -> String {
    let mut out = String::with_capacity(text.len().min(longest * 8));
    let mut letters = text.chars().take(longest * 8 + 64).peekable();
    while let Some(letter) = letters.next() {
        if letter != '_' {
            out.push(letter);
        } else if letters.next_if_eq(&'_').is_some() {
            out.push('_');
        }
    }
    line(&out, longest)
}

pub fn is_hidden(letter: char) -> bool {
    matches!(u32::from(letter),
        0xad | 0x34f | 0x61c | 0x115f..=0x1160 | 0x17b4..=0x17b5 | 0x180b..=0x180f | 0x200b..=0x200f | 0x2028..=0x202e
        | 0x2060..=0x206f | 0x3164 | 0xfeff | 0xffa0 | 0xfff0..=0xfffb | 0xe0000..=0xe0fff)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn titles_can_not_break_out_of_their_line() {
        assert_eq!(line("  Open\n\n a \t file ", 40), "Open a file");
        assert_eq!(line("invoice\u{202e}fdp.exe", 40), "invoicefdp.exe");
        assert_eq!(line("\u{200b}\u{7}", 40), "");
        assert_eq!(line("abcdef", 6), "abcdef");
        assert_eq!(line("abcdefg", 6), "abcdef…");
        assert_eq!(line(&"x".repeat(50_000_000), 10), "xxxxxxxxxx…");
        assert_eq!(
            paragraph("One\n\n  two \nthree\nfour", 20, 3),
            "One\ntwo\nthree"
        );
    }

    #[test]
    fn access_keys_are_taken_out_of_labels() {
        assert_eq!(label("_Open", 20), "Open");
        assert_eq!(label("Save __init__", 20), "Save _init_");
        assert_eq!(label("snake_", 20), "snake");
    }
}
