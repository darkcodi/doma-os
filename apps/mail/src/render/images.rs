//! Disclose only literal, visible HTTPS img sources, in document order. The
//! caller filters these again before asking about network access. The child
//! cannot invent a URL or expand a remembered permission: it sends only pixels.

use super::Images;
use doma_toolkit::Picture;
use html5gum::{DefaultEmitter, HtmlString, StartTag, Token, Tokenizer};
use std::io::{self, ErrorKind::InvalidData, Read, Write};

const COUNT: usize = 32;
const ADDRESS: usize = 4096;
const SIDE: u32 = 1024;
const TOTAL: usize = 32 << 20;

pub(super) fn attribute<'a>(tag: &'a StartTag<()>, key: &[u8]) -> Option<&'a str> {
    std::str::from_utf8(tag.attributes.get(key)?)
        .ok()
        .map(str::trim)
}

/// No resources, custom properties, functions or external sheets. A
/// declaration only matters if a consumer recognizes both name and value.
pub(super) fn declarations(tag: &StartTag<()>) -> impl Iterator<Item = (&str, &str)> {
    attribute(tag, b"style")
        .filter(|style| style.len() <= ADDRESS)
        .unwrap_or_default()
        .split(';')
        .filter_map(|part| part.split_once(':'))
        .map(|(key, value)| (key.trim(), value.trim()))
        .filter(|(key, value)| !key.is_empty() && !value.contains(['(', ')', '\\', '@']))
}

pub(super) fn void(name: &[u8]) -> bool {
    matches!(
        name,
        b"img"
            | b"hr"
            | b"br"
            | b"area"
            | b"base"
            | b"col"
            | b"embed"
            | b"input"
            | b"link"
            | b"meta"
            | b"param"
            | b"source"
            | b"track"
            | b"wbr"
    )
}

fn hidden(tag: &StartTag<()>) -> bool {
    matches!(
        tag.name.as_ref(),
        b"head"
            | b"style"
            | b"script"
            | b"title"
            | b"template"
            | b"svg"
            | b"iframe"
            | b"object"
            | b"noscript"
            | b"canvas"
            | b"video"
            | b"audio"
            | b"math"
    ) || tag.attributes.contains_key(b"hidden".as_slice())
        || declarations(tag).any(|(key, value)| {
            let value = value.split('!').next().unwrap_or_default().trim();
            key.eq_ignore_ascii_case("display") && value.eq_ignore_ascii_case("none")
                || key.eq_ignore_ascii_case("visibility") && value.eq_ignore_ascii_case("hidden")
                || key.eq_ignore_ascii_case("opacity") && value == "0"
        })
}

/// Use the same skip rules for the caller's resource list and the isolated
/// layout pass. Retain the depth of nested hidden sections with the same tag.
pub(super) fn visible(html: &str) -> impl Iterator<Item = Token> + '_ {
    let mut emitter = DefaultEmitter::<()>::default();
    emitter.naively_switch_states(true);
    let mut skip: Option<(HtmlString, usize)> = None;
    Tokenizer::new_with_emitter(html, emitter)
        .flatten()
        .filter(move |token| {
            if let Some((name, depth)) = &mut skip {
                match token {
                    Token::StartTag(t) if t.name == *name && !t.self_closing => *depth += 1,
                    Token::EndTag(t) if t.name == *name => {
                        *depth -= 1;
                        if *depth == 0 {
                            skip = None;
                        }
                    }
                    _ => {}
                }
                return false;
            }
            if let Token::StartTag(t) = token
                && hidden(t)
            {
                if !t.self_closing && !void(&t.name) {
                    skip = Some((t.name.clone(), 1));
                }
                return false;
            }
            true
        })
}

pub(super) fn dimension<'a>(tag: &'a StartTag<()>, key: &str) -> Option<&'a str> {
    declarations(tag)
        .filter(|(k, _)| k.eq_ignore_ascii_case(key))
        .map(|(_, v)| v)
        .last()
        .or_else(|| attribute(tag, key.as_bytes()))
}

pub(super) fn source(tag: &StartTag<()>) -> Option<&str> {
    let url = attribute(tag, b"src")?;
    if url.len() > ADDRESS
        || !url.get(..8)?.eq_ignore_ascii_case("https://")
        || url.contains('\\')
        || ["width", "height"].iter().any(|key| {
            dimension(tag, key).is_some_and(|v| {
                v.trim_end_matches("px")
                    .parse::<u32>()
                    .is_ok_and(|d| d <= 1)
            })
        })
    {
        return None;
    }
    doma_mail_core::destination(url.as_bytes())?;
    Some(url)
}

pub(crate) fn sources(html: &str) -> Vec<String> {
    let mut list = Vec::new();
    for token in visible(html) {
        if let Token::StartTag(tag) = token
            && tag.name.as_ref() == b"img"
            && let Some(url) = source(&tag)
            && !list.iter().any(|old| old == url)
        {
            list.push(url.to_owned());
            if list.len() >= COUNT {
                break;
            }
        }
    }
    list
}

fn read_u32(input: &mut impl Read) -> io::Result<u32> {
    let mut buf = [0; 4];
    input.read_exact(&mut buf)?;
    Ok(u32::from_le_bytes(buf))
}

fn bytes(w: u32, h: u32, remaining: &mut usize) -> io::Result<usize> {
    if !(1..=SIDE).contains(&w) || !(1..=SIDE).contains(&h) {
        return Err(InvalidData.into());
    }
    let len = (w * h * 4) as usize;
    *remaining = remaining.checked_sub(len).ok_or(InvalidData)?;
    Ok(len)
}

/// No paths, compressed formats or codec libraries cross this boundary.
pub(super) fn send(out: &mut impl Write, html: &str, images: &Images) -> io::Result<()> {
    if images.len() > COUNT {
        return Err(InvalidData.into());
    }
    out.write_all(&(html.len() as u32).to_le_bytes())?;
    out.write_all(html.as_bytes())?;
    out.write_all(&(images.len() as u32).to_le_bytes())?;
    let mut remaining = TOTAL;
    for (url, picture) in images {
        if url.is_empty()
            || url.len() > ADDRESS
            || bytes(picture.width, picture.height, &mut remaining)? != picture.bytes().len()
        {
            return Err(InvalidData.into());
        }
        out.write_all(&(url.len() as u32).to_le_bytes())?;
        out.write_all(url.as_bytes())?;
        out.write_all(&picture.width.to_le_bytes())?;
        out.write_all(&picture.height.to_le_bytes())?;
        out.write_all(picture.bytes())?;
    }
    Ok(())
}

fn string(input: &mut impl Read, limit: usize) -> io::Result<String> {
    let len = read_u32(input)? as usize;
    if len == 0 || len > limit {
        return Err(InvalidData.into());
    }
    let mut data = vec![0; len];
    input.read_exact(&mut data)?;
    String::from_utf8(data).map_err(io::Error::other)
}

pub(super) fn receive(input: &mut impl Read) -> io::Result<(String, Images)> {
    let html = string(input, super::INPUT)?;
    let count = read_u32(input)? as usize;
    if count > COUNT {
        return Err(InvalidData.into());
    }
    let mut images = Images::new();
    let mut remaining = TOTAL;
    for _ in 0..count {
        let url = string(input, ADDRESS)?;
        let width = read_u32(input)?;
        let height = read_u32(input)?;
        let mut pixels = vec![[0u8; 4]; bytes(width, height, &mut remaining)? / 4];
        input.read_exact(pixels.as_flattened_mut())?;
        if pixels.iter().any(|&[r, g, b, a]| r.max(g).max(b) > a)
            || images
                .insert(
                    url,
                    Picture {
                        width,
                        height,
                        pixels: pixels.into(),
                    },
                )
                .is_some()
        {
            return Err(InvalidData.into());
        }
    }
    Ok((html, images))
}
