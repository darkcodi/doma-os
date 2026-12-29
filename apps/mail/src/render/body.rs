//! Turn a small set of tags and inline styles into Doma text runs and image
//! slots. No selector engine, URL expansion, CSS functions or active elements.

use super::images::{attribute, declarations, dimension, source, visible, void};
use doma_toolkit::{Look, Paint, Span, TextAlign, TextSpec, Type};
use html5gum::{HtmlString, StartTag, Token};

#[derive(Clone, Copy, Default)]
struct Style {
    face: Option<Type>,
    ink: Option<Paint>,
    underline: bool,
    pre: bool,
    align: TextAlign,
    row: Option<usize>,
}

impl Style {
    fn size(value: &str) -> Option<Type> {
        let look = Look::built_in();
        let pixels = match value {
            "large" | "larger" => return Some(Type::Title),
            "x-large" | "xx-large" => return Some(Type::Heading),
            _ => value.strip_suffix("px")?.parse::<u16>().ok()? as f32,
        };
        [Type::Heading, Type::Title]
            .into_iter()
            .find(|t| pixels >= look.text(*t).size)
    }

    fn apply(&mut self, tag: &StartTag<()>) {
        if let Some(value) = attribute(tag, b"align") {
            self.align(value);
        }
        for (key, value) in declarations(tag) {
            let value = value.to_ascii_lowercase();
            let value = value.as_str();
            match key.to_ascii_lowercase().as_str() {
                "font-weight"
                    if matches!(value, "bolder" | "bold" | "600" | "700" | "800" | "900") =>
                {
                    self.face.get_or_insert(Type::Strong);
                }
                "font-family" if value.split(',').any(|s| s.trim() == "monospace") => {
                    self.face = Some(Type::Mono)
                }
                "font-size" => self.face = Self::size(value).or(self.face),
                "text-decoration" | "text-decoration-line" if value == "underline" => {
                    self.underline = true
                }
                "color" if matches!(value, "gray" | "grey" | "dimgray" | "dimgrey") => {
                    self.ink = Some(Paint::InkSoft)
                }
                "white-space" if matches!(value, "pre" | "pre-wrap") => self.pre = true,
                "text-align" => self.align(value),
                _ => {}
            }
        }
    }

    fn align(&mut self, value: &str) {
        self.align = match value.to_ascii_lowercase().as_str() {
            "center" => TextAlign::Center,
            "right" | "end" => TextAlign::End,
            "left" | "start" => TextAlign::Start,
            _ => self.align,
        };
    }
}

pub(super) struct Slot {
    pub url: String,
    pub alt: String,
    pub width: Option<i32>,
    pub align: TextAlign,
    pub row: Option<usize>,
}

pub(super) enum Block {
    Words(TextSpec),
    Image(Slot),
}

#[derive(Default)]
struct Body {
    blocks: Vec<Block>,
    words: String,
    spans: Vec<Span>,
    space: bool,
    style: Style,
    link: Option<String>,
    text_bytes: usize,
    pictures: usize,
}

fn printable(c: char) -> bool {
    !c.is_control() && !matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

impl Body {
    fn line(&mut self, paragraph: bool) {
        self.space = false;
        if self.words.is_empty() {
            return;
        }
        if !self.words.ends_with('\n') {
            self.words.push('\n');
        }
        if paragraph && !self.words.ends_with("\n\n") {
            self.words.push('\n');
        }
    }

    fn add(&mut self, part: &str) {
        let start = self.words.len();
        for c in part.chars() {
            if c.is_whitespace() && !self.style.pre {
                self.space = true;
                continue;
            }
            if !printable(c) && !matches!(c, '\n' | '\t') {
                continue;
            }
            if self.space && !self.words.is_empty() && !self.words.ends_with('\n') {
                self.words.push(' ');
            }
            self.space = false;
            self.words.push(c);
        }
        self.text_bytes += self.words.len() - start;
        let Style {
            face,
            ink,
            underline,
            ..
        } = self.style;
        if self.words.len() > start && (face.is_some() || ink.is_some() || underline) {
            self.spans.push(Span {
                range: start..self.words.len(),
                style: face,
                ink,
                underline,
            });
        }
    }

    fn flush(&mut self) {
        self.space = false;
        if self.words.is_empty() {
            return;
        }
        let mut text = std::mem::take(&mut self.words);
        text.truncate(text.trim_end_matches('\n').len());
        let mut spec = TextSpec::new(text, Type::Body);
        spec.spans = std::mem::take(&mut self.spans);
        spec.spans.retain_mut(|span| {
            span.range.end = span.range.end.min(spec.text.len());
            !span.range.is_empty()
        });
        spec.align = self.style.align;
        if !spec.text.is_empty() {
            self.blocks.push(Block::Words(spec));
        }
    }

    fn image(&mut self, tag: &StartTag<()>, width: i32) {
        let alt = attribute(tag, b"alt").unwrap_or_default();
        let Some(url) = source(tag) else {
            self.add(alt);
            return;
        };
        self.flush();
        let width = dimension(tag, "width").and_then(|d| {
            if let Some(percent) = d.strip_suffix('%') {
                Some(width * percent.parse::<i32>().ok()?.clamp(1, 100) / 100)
            } else {
                Some(
                    d.trim_end_matches("px")
                        .parse::<i32>()
                        .ok()?
                        .clamp(1, width),
                )
            }
        });
        self.blocks.push(Block::Image(Slot {
            url: url.to_owned(),
            alt: alt.chars().filter(|&c| printable(c)).take(512).collect(),
            width,
            align: self.style.align,
            row: self.style.row,
        }));
        self.pictures += 1;
    }

    fn start(&mut self, tag: &StartTag<()>, row: usize, width: i32) {
        let mut style = self.style;
        match tag.name.as_ref() {
            b"h1" | b"h2" | b"h3" | b"h4" | b"h5" | b"h6" => {
                self.line(true);
                style.face = Some(if tag.name.as_ref() == b"h1" {
                    Type::Heading
                } else {
                    Type::Title
                });
            }
            b"p" => self.line(true),
            b"div" | b"br" | b"hr" => self.line(false),
            b"tr" => {
                self.line(false);
                style.row = Some(row);
            }
            b"td" => self.space = true,
            b"b" | b"strong" | b"em" | b"i" | b"th" => style.face = Some(Type::Strong),
            b"u" => style.underline = true,
            b"pre" => {
                self.line(true);
                style.pre = true;
                style.face = Some(Type::Mono);
            }
            b"code" => style.face = Some(Type::Mono),
            b"center" => style.align = TextAlign::Center,
            b"blockquote" => {
                self.line(true);
                style.ink = Some(Paint::InkSoft);
                self.add("› ");
            }
            b"li" => {
                self.line(false);
                self.add("• ");
            }
            b"a" => {
                self.link = tag
                    .attributes
                    .get(b"href".as_slice())
                    .and_then(|href| doma_mail_core::destination(href));
                if self.link.is_some() {
                    style.ink = Some(Paint::Link);
                    style.underline = true;
                }
            }
            b"img" => {
                self.image(tag, width);
                return;
            }
            _ => {}
        }
        if !void(&tag.name) && !tag.self_closing {
            style.apply(tag);
            if style.align != self.style.align {
                self.flush();
            }
            self.style = style;
        }
    }

    fn end(&mut self, name: &[u8], previous: Style) {
        if self.style.align != previous.align {
            self.flush();
        }
        self.style = previous;
        match name {
            b"p" | b"pre" => self.line(true),
            b"h1" | b"h2" | b"h3" | b"h4" | b"h5" | b"h6" | b"div" | b"tr" | b"li"
            | b"blockquote" => self.line(false),
            b"a" => {
                if let Some(url) = self.link.take()
                    && !self.words.ends_with(&url)
                {
                    self.add(&format!(" <{url}>"));
                }
            }
            _ => {}
        }
    }
}

pub(super) fn blocks(html: &str, width: i32) -> Option<Vec<Block>> {
    let mut body = Body::default();
    let mut stack: Vec<(HtmlString, Style)> = Vec::new();
    for (index, token) in visible(html).enumerate() {
        match token {
            Token::StartTag(tag) => {
                let previous = body.style;
                body.start(&tag, index, width);
                if !void(&tag.name) && !tag.self_closing {
                    stack.push((tag.name, previous));
                }
            }
            Token::EndTag(tag) => {
                if let Some(i) = stack.iter().rposition(|(name, _)| *name == tag.name) {
                    body.end(&tag.name, stack[i].1);
                    stack.truncate(i);
                }
            }
            Token::String(data) => body.add(&String::from_utf8_lossy(&data)),
            _ => {}
        }
        if body.spans.len() > 4096
            || body.text_bytes > 256 * 1024
            || body.words.len() > 256 * 1024
            || body.blocks.len() > 2048
            || body.pictures > 256
            || stack.len() > 256
        {
            return None;
        }
    }
    body.flush();
    (!body.blocks.is_empty()).then_some(body.blocks)
}
