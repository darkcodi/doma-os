//! What people see of a key.

use crate::shapes::SHAPES;
use crate::{Hit, names};

/// So much of a key at most, and never more than a fifth of it.
const LETTERS: usize = 4;
/// Names of values are longer sometimes.
const NAME: usize = 40;

/// `AWS_SECRET = "wJal..."`, `ghp_wJal...` or `-----BEGIN OPENSSH PRIVATE KEY-----`. Only what the name and the start of a
/// token can have gets in, so nothing invisible does.
pub fn shown(bytes: &[u8], line: usize, hit: &Hit) -> String {
    let value = &bytes[hit.range.clone()];
    let text = if value.starts_with(crate::blocks::BEGIN.as_bytes()) {
        let head: Vec<u8> = value[5..]
            .iter()
            .take(60)
            .take_while(|b| **b != b'-')
            .copied()
            .collect();
        format!("-----{}-----", printable(&head))
    } else if value.starts_with(crate::blocks::PUTTY.as_bytes()) {
        "PuTTY-User-Key-File".into()
    } else {
        // `ghp_` is the same for everybody.
        let known = SHAPES
            .iter()
            .map(|shape| shape.start)
            .filter(|start| value.starts_with(start.as_bytes()));
        let known = known.map(str::len).max().unwrap_or(0);
        let more = LETTERS.min((value.len() - known) / 5);
        format!("{}...", printable(&value[..known + more]))
    };
    // A line can be very long, and only its end matters.
    let start = line.max(hit.range.start.saturating_sub(200));
    match names::before(&bytes[start..hit.range.start]) {
        Some((name, sign)) => {
            let name = printable(name);
            let name = if name.len() > NAME {
                format!("{}...", &name[..NAME])
            } else {
                name
            };
            format!(
                "{name}{sign}{text}{}",
                if sign.ends_with('"') { "\"" } else { "" }
            )
        }
        None => text,
    }
}

fn printable(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|b| {
            if b.is_ascii_graphic() || *b == b' ' {
                char::from(*b)
            } else {
                '?'
            }
        })
        .collect()
}
