//! HTML-only messages are read as text. Keep the real destinations of
//! ordinary web links visible, even for a button labelled simply "Open".
//! Nothing here can open a URL, download an image or interpret a style.

use html5gum::{DefaultEmitter, Token, Tokenizer};
use url::Url;

pub fn destination(href: &[u8]) -> Option<String> {
    let text = std::str::from_utf8(href).ok()?.trim();
    if text.len() > 8192 || text.chars().any(char::is_control) {
        return None;
    }
    let url = Url::parse(text).ok()?;
    if !matches!(url.scheme(), "https" | "http")
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return None;
    }
    Some(url.to_string())
}

#[derive(Default)]
struct Reader {
    text: String,
    space: bool,
    pre: bool,
}

impl Reader {
    fn newline(&mut self) {
        self.space = false;
        if !self.text.is_empty() && !self.text.ends_with('\n') {
            self.text.push('\n');
        }
    }

    fn words(&mut self, text: &str) {
        if self.pre {
            self.text.push_str(text);
            return;
        }
        for c in text.chars() {
            if c.is_whitespace() {
                self.space = true;
            } else {
                if self.space && !self.text.is_empty() && !self.text.ends_with('\n') {
                    self.text.push(' ');
                }
                self.text.push(c);
                self.space = false;
            }
        }
    }
}

pub(crate) fn text(html: &str) -> String {
    read(html, true)
}

/// A local search should only find words the reader sees. In particular,
/// never put the tracking identifiers from a link destination in the index.
pub(crate) fn visible(html: &str) -> String {
    read(html, false)
}

fn read(html: &str, links: bool) -> String {
    let mut emitter = DefaultEmitter::<()>::default();
    emitter.naively_switch_states(true);
    let mut reader = Reader::default();
    let mut skip = None;
    let mut nested = 0;
    let mut link = None;
    for token in Tokenizer::new_with_emitter(html, emitter).flatten() {
        match token {
            Token::StartTag(tag) if skip.is_some() => {
                if !tag.self_closing && skip.as_ref() == Some(&tag.name) {
                    nested += 1;
                }
            }
            Token::StartTag(tag)
                if !links
                    && (tag.attributes.contains_key(b"hidden".as_slice())
                        || tag
                            .attributes
                            .get(b"style".as_slice())
                            .is_some_and(|style| {
                                let style: String = String::from_utf8_lossy(style)
                                    .chars()
                                    .filter(|c| !c.is_whitespace())
                                    .map(|c| c.to_ascii_lowercase())
                                    .collect();
                                style.contains("display:none")
                                    || style.contains("visibility:hidden")
                            })) =>
            {
                if !tag.self_closing
                    && !matches!(
                        tag.name.as_ref(),
                        b"area"
                            | b"base"
                            | b"br"
                            | b"col"
                            | b"embed"
                            | b"hr"
                            | b"img"
                            | b"input"
                            | b"link"
                            | b"meta"
                            | b"param"
                            | b"source"
                            | b"track"
                            | b"wbr"
                    )
                {
                    skip = Some(tag.name);
                }
            }
            Token::StartTag(tag) => match tag.name.as_ref() {
                b"head" | b"style" | b"script" | b"title" | b"template" | b"svg" => {
                    if !tag.self_closing {
                        skip = Some(tag.name);
                    }
                }
                b"pre" => {
                    reader.newline();
                    reader.pre = true;
                }
                b"p" | b"div" | b"h1" | b"h2" | b"h3" | b"tr" | b"br" | b"blockquote" => {
                    reader.newline()
                }
                b"td" | b"th" => reader.space = true,
                b"li" => {
                    reader.newline();
                    reader.words("• ");
                }
                b"img" => {
                    if let Some(alt) = tag.attributes.get(b"alt".as_slice()) {
                        reader.words(&String::from_utf8_lossy(alt));
                    }
                }
                b"a" if links => {
                    link = tag
                        .attributes
                        .get(b"href".as_slice())
                        .and_then(|v| destination(v));
                }
                _ => {}
            },
            Token::EndTag(tag) if skip.is_some() => {
                if skip.as_ref() == Some(&tag.name) {
                    if nested > 0 {
                        nested -= 1;
                    } else {
                        skip = None;
                    }
                }
            }
            Token::EndTag(tag) => match tag.name.as_ref() {
                b"pre" => {
                    reader.pre = false;
                    reader.newline();
                }
                b"p" | b"div" | b"h1" | b"h2" | b"h3" | b"tr" | b"blockquote" | b"li" => {
                    reader.newline()
                }
                b"a" if links => {
                    if let Some(url) = link.take()
                        && !reader.text.ends_with(&url)
                    {
                        reader.words(&format!(" <{url}>"));
                    }
                }
                _ => {}
            },
            Token::String(data) if skip.is_none() => reader.words(&String::from_utf8_lossy(&data)),
            _ => {}
        }
    }
    reader.text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn block_boundaries_and_destinations_survive_without_tracking_or_local_links() {
        let input = concat!(
            "<head><style>hidden</style></head><div>Hello&nbsp;Ana.</div>",
            "<p><a href='https://example.org/file?a=1&amp;b=2'>Open</a></p>",
            "<ul><li>One</li><li>Two</li></ul>",
            "<img src='https://example.org/track' alt='Map'> ",
            "<a href='file:///private'>local</a> ",
            "<a href='https://example.org@elsewhere.invalid/'>hidden host</a>"
        );
        assert_eq!(
            text(input),
            "Hello Ana.\nOpen <https://example.org/file?a=1&b=2>\n• One\n• Two\nMap local hidden host"
        );
    }
}
