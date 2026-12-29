//! A deliberately small vocabulary of HTML. No browser, stylesheet,
//! subresource loader or scripting runtime. All drawing happens in the child.

use doma_look::LookPlace;
use doma_toolkit::{
    Canvas, Drawn, Look, Op, Paint, Painter, Point, Rect, Region, Size, Span, TextEngine, TextSpec,
    Type,
};
use html5gum::{DefaultEmitter, Token, Tokenizer};

#[derive(Default)]
struct Body {
    words: String,
    spans: Vec<Span>,
    space: bool,
    heading: bool,
    strong: bool,
    code: bool,
    pre: bool,
    quote: bool,
    link: Option<String>,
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
            if c.is_whitespace() && !self.pre {
                self.space = true;
                continue;
            }
            if (c.is_control() && c != '\n' && c != '\t')
                || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
            {
                continue;
            }
            if self.space && !self.words.is_empty() && !self.words.ends_with('\n') {
                self.words.push(' ');
            }
            self.space = false;
            self.words.push(c);
        }
        let style = if self.heading {
            Some(Type::Title)
        } else if self.code || self.pre {
            Some(Type::Mono)
        } else if self.strong {
            Some(Type::Strong)
        } else {
            None
        };
        let ink = if self.link.is_some() {
            Some(Paint::Link)
        } else if self.quote {
            Some(Paint::InkSoft)
        } else {
            None
        };
        if self.words.len() > start && (style.is_some() || ink.is_some()) {
            self.spans.push(Span {
                range: start..self.words.len(),
                style,
                ink,
                underline: self.link.is_some(),
            });
        }
    }
}

fn layout(html: &str, width: i32) -> Option<TextSpec> {
    let mut emitter = DefaultEmitter::<()>::default();
    emitter.naively_switch_states(true);
    let mut body = Body::default();
    let mut skip = None;
    for item in Tokenizer::new_with_emitter(html, emitter) {
        match item.ok()? {
            Token::StartTag(tag) if skip.is_none() => match tag.name.as_ref() {
                b"head" | b"style" | b"script" | b"title" | b"template" | b"svg" | b"iframe"
                | b"object" => {
                    if !tag.self_closing {
                        skip = Some(tag.name);
                    }
                }
                b"h1" | b"h2" | b"h3" | b"h4" | b"h5" | b"h6" => {
                    body.line(true);
                    body.heading = true;
                }
                b"p" => body.line(true),
                b"div" | b"tr" | b"br" | b"hr" => body.line(false),
                b"td" => body.space = true,
                b"strong" | b"b" | b"em" | b"th" => body.strong = true,
                b"pre" => {
                    body.line(true);
                    body.pre = true;
                }
                b"code" => body.code = true,
                b"blockquote" => {
                    body.line(true);
                    body.quote = true;
                    body.add("› ");
                }
                b"li" => {
                    body.line(false);
                    body.add("• ");
                }
                b"a" => {
                    body.link = tag
                        .attributes
                        .get(b"href".as_slice())
                        .and_then(|href| doma_mail_core::destination(href))
                }
                b"img" => {
                    if let Some(alt) = tag.attributes.get(b"alt".as_slice()) {
                        body.add(&String::from_utf8_lossy(alt));
                    }
                }
                _ => {}
            },
            Token::EndTag(tag) if skip.is_some() => {
                if skip.as_ref() == Some(&tag.name) {
                    skip = None;
                }
            }
            Token::EndTag(tag) => match tag.name.as_ref() {
                b"h1" | b"h2" | b"h3" | b"h4" | b"h5" | b"h6" => {
                    body.heading = false;
                    body.line(false);
                }
                b"p" => body.line(true),
                b"div" | b"tr" | b"li" => body.line(false),
                b"strong" | b"b" | b"em" | b"th" => body.strong = false,
                b"pre" => {
                    body.pre = false;
                    body.line(true);
                }
                b"code" => body.code = false,
                b"blockquote" => {
                    body.quote = false;
                    body.line(true);
                }
                b"a" => {
                    if let Some(url) = body.link.take()
                        && !body.words.ends_with(&url)
                    {
                        body.add(&format!(" <{url}>"));
                    }
                }
                _ => {}
            },
            Token::String(data) if skip.is_none() => body.add(&String::from_utf8_lossy(&data)),
            _ => {}
        }
        if body.spans.len() > 4096 || body.words.len() > 256 * 1024 {
            return None;
        }
    }
    if body.words.trim().is_empty() {
        return None;
    }
    let mut spec = TextSpec::new(body.words, Type::Body).wrapped(width);
    spec.spans = body.spans;
    Some(spec)
}

pub(super) fn draw(html: &str, width: u32) -> Option<Vec<u8>> {
    let look = Look::built_in();
    let spec = layout(html, width as i32)?;
    let mut engine = TextEngine::new(&LookPlace::built_in(), look).ok()?;
    let text = engine.layout(&spec, look, 1.0);
    let height = u32::try_from(text.size().height).ok()?;
    let count = width as usize * height as usize * 4;
    if height == 0 || height > super::HEIGHT || count > super::OUTPUT {
        return None;
    }
    let size = Size::new(width as i32, height as i32);
    let whole = Rect::from_size(size);
    let mut pixels = vec![0; count];
    let ops = vec![
        Op::Fill {
            rect: whole,
            color: look.color(Paint::Doc),
        },
        Op::Text {
            text,
            at: Point::new(0, 0),
            ink: look.color(Paint::Ink),
            tones: [Paint::Link, Paint::InkSoft]
                .map(|paint| (paint, look.color(paint)))
                .to_vec(),
        },
    ];
    let list = [Drawn {
        key: 1,
        clip: whole,
        ops,
    }];
    let mut canvas = Canvas {
        pixels: &mut pixels,
        size,
    };
    let mut painter = Painter::repeatable();
    // Keep each region below the toolkit's parallel-paint threshold. This
    // process has no right to create threads, even for very tall mail.
    let lines = 512_000 / size.width;
    for top in (0..size.height).step_by(lines as usize) {
        let strip = Rect::new(0, top, size.width, lines.min(size.height - top));
        painter.paint(&list, &Region::of(strip), &mut canvas, true);
    }
    Some(pixels)
}
