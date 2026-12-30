//! Fetch just the numbered text sections that make up a message. Never
//! request a file, an attached message or a whole multipart container.

use crate::{Id, SearchRecord, SearchState, html, message};
use imap_proto::{BodyContentCommon, BodyStructure, ContentEncoding};
use mail_parser::{
    HeaderName, MessageParser,
    decoders::{
        base64::base64_decode,
        charsets::{DecoderFnc, map::charset_decoder},
        quoted_printable::quoted_printable_decode,
    },
};

type Decode = fn(&[u8]) -> Option<Vec<u8>>;

pub(super) struct Part {
    pub path: Vec<u32>,
    pub size: usize,
    html: bool,
    decode: Option<Decode>,
    charset: Option<DecoderFnc>,
}

fn attached(common: &BodyContentCommon<'_>) -> bool {
    common.disposition.as_ref().is_some_and(|d| {
        d.ty.eq_ignore_ascii_case("attachment")
            || d.params
                .iter()
                .flatten()
                .any(|(k, _)| k.to_ascii_lowercase().starts_with("filename"))
    }) || common
        .ty
        .params
        .iter()
        .flatten()
        .any(|(k, _)| k.eq_ignore_ascii_case("name"))
}

pub(super) fn sections(root: &BodyStructure<'_>) -> Vec<Part> {
    fn visit(node: &BodyStructure<'_>, path: &mut Vec<u32>, parts: &mut Vec<Part>) {
        match node {
            BodyStructure::Multipart { common, bodies, .. } if !attached(common) => {
                for (i, child) in bodies.iter().enumerate() {
                    path.push(i as u32 + 1);
                    visit(child, path, parts);
                    path.pop();
                }
            }
            BodyStructure::Text { common, other, .. } if !attached(common) && other.octets > 0 => {
                let charset = common
                    .ty
                    .params
                    .iter()
                    .flatten()
                    .find(|(k, _)| k.eq_ignore_ascii_case("charset"))
                    .and_then(|(_, v)| charset_decoder(v.as_bytes()));
                let subtype = &common.ty.subtype;
                parts.push(Part {
                    path: if path.is_empty() {
                        vec![1]
                    } else {
                        path.clone()
                    },
                    size: other.octets as usize,
                    html: subtype.eq_ignore_ascii_case("html"),
                    decode: match other.transfer_encoding {
                        ContentEncoding::Base64 => Some(base64_decode),
                        ContentEncoding::QuotedPrintable => Some(quoted_printable_decode),
                        _ => None,
                    },
                    charset,
                });
            }
            _ => {}
        }
    }
    let mut parts = Vec::new();
    visit(root, &mut Vec::new(), &mut parts);
    parts
}

impl Part {
    pub(super) fn text(&self, raw: &[u8]) -> String {
        let bytes = self.decode.and_then(|decode| decode(raw));
        let bytes = bytes.as_deref().unwrap_or(raw);
        let mut text = self.charset.map_or_else(
            || String::from_utf8_lossy(bytes).into_owned(),
            |decode| decode(bytes),
        );
        if self.html {
            text = html::visible(&text);
        }
        text.retain(|c| c == '\t' || c == '\n' || message::printable(c));
        text
    }
}

pub(super) fn record(raw: &[u8], id: Id, state: SearchState, date: i64) -> SearchRecord {
    let mut record = SearchRecord {
        number: state.number,
        inbox: state.inbox,
        ..SearchRecord::default()
    };
    let Some(mail) = MessageParser::default().parse_headers(raw) else {
        record.message.header = message::header(raw, id, state.unread, date);
        return record;
    };
    record.message = message::envelope(&mail, id, state.unread, date);
    // Keep display names, group members and repeated address fields even
    // if the more restrictive rules for replying rejected an address.
    for entry in mail.headers() {
        let field = match entry.name {
            HeaderName::From => &mut record.from,
            HeaderName::To => &mut record.to,
            HeaderName::Cc => &mut record.cc,
            HeaderName::Subject => continue,
            _ => &mut record.other,
        };
        let mut add = |value: &str| {
            field.extend(value.chars().filter(|&c| message::printable(c)));
            field.push('\n');
        };
        if let Some(addresses) = entry.value().as_address() {
            for address in addresses.iter() {
                if let Some(name) = address.name() {
                    add(name);
                }
                if let Some(email) = address.address() {
                    add(email);
                }
            }
        } else if let Some(values) = entry.value().as_text_list() {
            for value in values {
                add(value);
            }
        }
    }
    record
}
