//! HTML-only messages are read as text. Keep the real destinations of
//! ordinary web links visible, even for a button labelled simply "Open".
//! Nothing here can open a URL or download an image.

use html5gum::{DefaultEmitter, StartTag, Token, Tokenizer};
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

// Keep search in step with render/images.rs. Only the renderer’s bounded
// set of literal inline declarations can hide otherwise readable words.
fn hidden_in_reader(tag: &StartTag<()>) -> bool {
    matches!(
        tag.name.as_ref(),
        b"iframe" | b"object" | b"noscript" | b"canvas" | b"video" | b"audio" | b"math"
    ) || tag.attributes.contains_key(b"hidden".as_slice())
        || tag
            .attributes
            .get(b"style".as_slice())
            .and_then(|s| std::str::from_utf8(s).ok())
            .map(str::trim)
            .filter(|s| s.len() <= 4096)
            .is_some_and(|style| {
                style
                    .split(';')
                    .filter_map(|part| part.split_once(':'))
                    .filter(|(_, value)| !value.contains(['(', ')', '\\', '@']))
                    .any(|(key, value)| {
                        let key = key.trim();
                        let value = value.split('!').next().unwrap_or_default().trim();
                        key.eq_ignore_ascii_case("display") && value.eq_ignore_ascii_case("none")
                            || key.eq_ignore_ascii_case("visibility")
                                && value.eq_ignore_ascii_case("hidden")
                            || key.eq_ignore_ascii_case("opacity") && value == "0"
                    })
            })
}

fn block(name: &[u8]) -> bool {
    matches!(
        name,
        b"p" | b"div" | b"h1" | b"h2" | b"h3" | b"h4" | b"h5" | b"h6" | b"tr" | b"blockquote"
    )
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
            Token::StartTag(tag) if !links && hidden_in_reader(&tag) => {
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
                b"br" | b"hr" => reader.newline(),
                name if block(name) => reader.newline(),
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
                b"li" => reader.newline(),
                name if block(name) => reader.newline(),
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
    fn search_separates_headings_and_rules_but_keeps_inline_words_whole() {
        let input = concat!(
            "<h4>Invoice</h4>Balance<h5>Due</h5>Today<hr>Next",
            "<h6>Pay<b>ment</b></h6><a href='https://example.org/secret'>Details</a>"
        );
        assert_eq!(
            visible(input),
            "Invoice\nBalance\nDue\nToday\nNext\nPayment\nDetails"
        );
        assert!(text(input).ends_with("Details <https://example.org/secret>"));
    }

    #[test]
    fn search_skips_only_sections_hidden_by_the_reader() {
        let input = concat!(
            "Before<span style='color: red; Opacity: 0 !important'>",
            "<span>nested</span>hidden</span><br hidden>",
            "<span style='display: NONE'>hidden</span>",
            "<span style='visibility : Hidden !important'>hidden</span>",
            "<img hidden alt='hidden'>",
            "<span style='opacity:0.5'> still</span>",
            "<span style='--display:none'> visible</span>"
        );
        assert_eq!(visible(input), "Before still visible");
        for tag in [
            "iframe", "object", "noscript", "canvas", "video", "audio", "math",
        ] {
            assert_eq!(visible(&format!("A<{tag}>hidden</{tag}>B")), "AB", "{tag}");
        }
    }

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
