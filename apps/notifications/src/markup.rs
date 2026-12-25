//! The text of a notification can be bold, slanted or underlined, in a small part of HTML. Many apps send text that was never
//! meant to be HTML, so whatever doesn't look like a tag stays as it is.

/// A piece of text that looks the same from beginning to end.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Span {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    pub underlined: bool,
}

/// Nobody reads more than this in a notification. Text that is longer ends in an ellipsis.
const MOST: usize = 4000;

/// Reads the text. Lines stay lines, and everything else that isn't text goes.
pub fn read(text: &str) -> Vec<Span> {
    let mut spans: Vec<Span> = Vec::new();
    let (mut bold, mut italic, mut underlined) = (0u32, 0u32, 0u32);
    let mut count = 0;
    let mut rest = text;
    let mut push = |mut c: char, style: (bool, bool, bool), spans: &mut Vec<Span>| {
        if count > MOST || (c.is_control() && c != '\n') || is_mark(c) {
            return;
        }
        if count == MOST {
            // Only words are worth saying that there are more.
            if c.is_whitespace() {
                return;
            }
            c = '…';
        }
        // At most one empty line.
        if c == '\n' {
            let end: String = spans
                .iter()
                .flat_map(|s| s.text.chars())
                .rev()
                .take(2)
                .collect();
            if end.is_empty() || end == "\n\n" {
                return;
            }
        }
        count += 1;
        match spans.last_mut() {
            Some(last) if (last.bold, last.italic, last.underlined) == style => last.text.push(c),
            _ => spans.push(Span {
                text: c.into(),
                bold: style.0,
                italic: style.1,
                underlined: style.2,
            }),
        }
    };
    while let Some(c) = rest.chars().next() {
        let style = (bold > 0, italic > 0, underlined > 0);
        if c == '<'
            && let Some((tag, after)) = tag(rest)
        {
            let change = |depth: &mut u32| {
                *depth = match tag.closes {
                    true => depth.saturating_sub(1),
                    false => *depth + 1,
                }
            };
            match tag.name.as_str() {
                "b" | "strong" => change(&mut bold),
                "i" | "em" => change(&mut italic),
                "u" => change(&mut underlined),
                "br" => push('\n', style, &mut spans),
                "p" if tag.closes => push('\n', style, &mut spans),
                "img" => tag.alt.chars().for_each(|c| push(c, style, &mut spans)),
                // The words inside of any other tag still count.
                _ => {}
            }
            rest = after;
            continue;
        }
        if c == '&'
            && let Some((letter, after)) = entity(rest)
        {
            push(letter, style, &mut spans);
            rest = after;
            continue;
        }
        push(if c == '\t' { ' ' } else { c }, style, &mut spans);
        rest = &rest[c.len_utf8()..];
    }
    // Lines at the end that nobody needs.
    while let Some(last) = spans.last_mut() {
        let kept = last.text.trim_end().len();
        last.text.truncate(kept);
        if !last.text.is_empty() {
            break;
        }
        spans.pop();
    }
    spans
}

/// The words alone.
pub fn plain(spans: &[Span]) -> String {
    spans.iter().map(|span| span.text.as_str()).collect()
}

/// Changes the direction of the text around it.
fn is_mark(c: char) -> bool {
    matches!(c, '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

struct Tag {
    name: String,
    closes: bool,
    alt: String,
}

/// The tag at the beginning of the text, and what comes after it.
fn tag(text: &str) -> Option<(Tag, &str)> {
    let inside = text.strip_prefix('<')?;
    let end = inside.char_indices().take(1000).find(|(_, c)| *c == '>')?.0;
    let (inside, after) = (&inside[..end], &inside[end + 1..]);
    let closes = inside.starts_with('/');
    let inside = inside.trim_start_matches('/');
    let name: String = inside
        .chars()
        .take_while(char::is_ascii_alphanumeric)
        .collect::<String>()
        .to_ascii_lowercase();
    let known = matches!(
        name.as_str(),
        "b" | "strong"
            | "i"
            | "em"
            | "u"
            | "a"
            | "img"
            | "br"
            | "p"
            | "span"
            | "font"
            | "tt"
            | "big"
            | "small"
            | "s"
    );
    // `<ada@example.org>` isn't a tag, and neither is `<3`.
    let next = inside[name.len()..].chars().next();
    if !known || !next.is_none_or(|c| c.is_whitespace() || c == '/') {
        return None;
    }
    let alt = inside
        .split_once("alt=")
        .and_then(|(_, value)| {
            let quote = value.chars().next().filter(|c| matches!(c, '"' | '\''))?;
            value[1..].split_once(quote).map(|(alt, _)| alt.to_owned())
        })
        .unwrap_or_default();
    Some((Tag { name, closes, alt }, after))
}

/// The letter that `&amp;` and the like stand for.
fn entity(text: &str) -> Option<(char, &str)> {
    let inside = text.strip_prefix('&')?;
    let end = inside.char_indices().take(10).find(|(_, c)| *c == ';')?.0;
    let (name, after) = (&inside[..end], &inside[end + 1..]);
    let letter = match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => ' ',
        _ => {
            let number = name.strip_prefix('#')?;
            let number = match number.strip_prefix(['x', 'X']) {
                Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                None => number.parse().ok()?,
            };
            char::from_u32(number)?
        }
    };
    Some((letter, after))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(text: &str) -> String {
        plain(&read(text))
    }

    #[test]
    fn tags_change_the_look_and_not_the_words() {
        let spans = read("Mail from <b>Ben <i>B.</i></b><br/>See <u>you</u>");
        let say: Vec<_> = spans
            .iter()
            .map(|s| (s.text.as_str(), s.bold, s.italic, s.underlined))
            .collect();
        assert_eq!(
            say,
            [
                ("Mail from ", false, false, false),
                ("Ben ", true, false, false),
                ("B.", true, true, false),
                ("\nSee ", false, false, false),
                ("you", false, false, true),
            ]
        );
    }

    #[test]
    fn text_that_was_never_meant_to_be_html_stays_as_it_is() {
        for text in [
            "1 < 2 && 3 > 2",
            "I <3 you",
            "Ada <ada@example.org>",
            "a<bold>",
            "AT&T; R&D",
            "Vec<String>",
            "<",
            "&",
        ] {
            assert_eq!(words(text), text);
        }
    }

    #[test]
    fn letters_can_be_written_out() {
        assert_eq!(
            words("a &lt;b&gt; &amp;amp; &#65;&#x42;&quot;"),
            "a <b> &amp; AB\""
        );
        assert_eq!(words("&#xD800; &#; &#x110000;"), "&#xD800; &#; &#x110000;");
    }

    #[test]
    fn unknown_and_broken_tags_leave_their_words() {
        assert_eq!(
            words("<a href=\"https://x\">link</a> <img src='x' alt=\"a cat\"/>"),
            "link a cat"
        );
        assert_eq!(words("</b></b>x<b>y"), "xy");
        assert_eq!(words("<p>one</p><p>two</p>"), "one\ntwo");
        assert_eq!(words("<script>x</script>"), "<script>x</script>");
    }

    #[test]
    fn there_is_an_end_to_everything() {
        let long = words(&"x".repeat(10_000));
        assert_eq!(long.chars().count(), MOST + 1);
        assert!(long.ends_with("x…"), "it says that there is more");
        assert_eq!(words(&"x".repeat(MOST)).chars().count(), MOST);
        assert_eq!(words("\n\na\n\n\n\n\nb\n\n"), "a\n\nb");
        assert_eq!(words("a\u{7}\u{202e}b\tc"), "ab c");
        // Would take forever if every `<` looked for its end in all of the text.
        assert_eq!(words(&"<".repeat(5000)).chars().count(), MOST + 1);
    }
}
