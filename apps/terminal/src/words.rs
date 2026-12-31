//! Words that come from programs. Nobody knows what is in them.

/// Without anything that isn't seen or that turns the rest around, and not longer than this many letters.
pub fn plain(text: &str, most: usize) -> String {
    let mut plain = String::new();
    for sign in text.chars().filter(|sign| is_plain(*sign)).take(most + 1) {
        plain.push(sign);
    }
    if plain.chars().count() > most {
        plain.pop();
        plain.pop();
        plain.push('…');
    }
    plain.trim().to_string()
}

/// Whether a sign shows, and shows where it is. Some change the direction of the words around them, so that an address
/// looks like another one.
pub fn is_plain(sign: char) -> bool {
    !sign.is_control()
        && !matches!(sign, '\u{ad}' | '\u{61c}' | '\u{180e}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
            | '\u{2060}'..='\u{206f}' | '\u{feff}' | '\u{fff9}'..='\u{fffb}' | '\u{e0000}'..='\u{e0fff}')
}

/// In one line, and not longer than this many letters. What is too long loses its middle, because what runs is often at the end.
pub fn short(text: &str, most: usize) -> String {
    let lines: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    let text = plain(&lines.join(" ¶ "), usize::MAX - 1);
    let count = text.chars().count();
    if count <= most {
        return text;
    }
    let half = most / 2;
    let front: String = text.chars().take(half).collect();
    let end: String = text.chars().skip(count - half).collect();
    format!("{front} … {end}")
}

/// Lets a line break inside of long words. Text only breaks between words, and what doesn't fit would be cut off.
pub fn breakable(text: &str) -> String {
    /// Of the widest letter, so many fit into the narrowest place.
    const PIECE: usize = 12;
    let mut out = String::with_capacity(text.len());
    let mut since = 0;
    for sign in text.chars() {
        if since >= PIECE && sign.is_ascii() && sign != ' ' {
            out.push('\u{200b}');
            since = 0;
        }
        since = if sign == ' ' { 0 } else { since + 1 };
        out.push(sign);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_nobody_sees_is_left_out() {
        assert_eq!(plain("  vim\u{7}\n notes ", 40), "vim notes");
        assert_eq!(plain("abc\u{202e}gpj.exe", 40), "abcgpj.exe");
        assert_eq!(plain("Größe 日本", 40), "Größe 日本");
        assert_eq!(plain(&"x".repeat(100), 5), "xxxx…");
    }
}
