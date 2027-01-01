//! What the JSON files of Firefox have in common. How deep they can go is a limit of `serde_json`, and how large one of [`File`](crate::File).

use crate::Trouble;
use serde_json::{Map, Value as Json};

/// All of these files are one object.
pub(crate) fn read(file: &[u8]) -> Result<Json, Trouble> {
    let json = any(file)?;
    json.is_object().then_some(json).ok_or(Trouble::UnknownForm)
}

/// JSON as Firefox has it. A text there can have half a letter in it: an emoji is two pieces in JavaScript, and whatever is cut to a length can
/// end between them. An extension or a website can bring one along, and Firefox keeps it. Here it is `�`, which is also what people see.
pub(crate) fn any(text: &[u8]) -> Result<Json, Trouble> {
    let json = serde_json::from_slice(text);
    let json = json.or_else(|_| serde_json::from_slice(&without_halves(text)));
    json.map_err(|_| Trouble::Damaged)
}

fn without_halves(text: &[u8]) -> Vec<u8> {
    let piece = |at: usize| {
        let digits = text.get(at..at + 6)?.strip_prefix(b"\\u")?;
        let digits = std::str::from_utf8(digits).ok()?;
        u16::from_str_radix(digits, 16).ok()
    };
    let mut whole = Vec::with_capacity(text.len());
    let mut at = 0;
    while let Some(c) = text.get(at) {
        let long = match piece(at) {
            Some(0xd800..=0xdbff) if matches!(piece(at + 6), Some(0xdc00..=0xdfff)) => 12,
            Some(0xd800..=0xdfff) => {
                whole.extend_from_slice("\u{fffd}".as_bytes());
                at += 6;
                continue;
            }
            // Together with what comes behind it, because `\\` begins nothing.
            _ if *c == b'\\' => 2,
            _ => 1,
        };
        let end = text.len().min(at + long);
        whole.extend_from_slice(&text[at..end]);
        at = end;
    }
    whole
}

pub(crate) fn write(json: &Json) -> Vec<u8> {
    json.to_string().into_bytes()
}

pub(crate) fn text<'a>(json: &'a Json, name: &str) -> Option<&'a str> {
    json.get(name)?.as_str()
}

/// Whether it says `true` there. JavaScript takes other things for true as well, and Firefox writes none of them.
pub(crate) fn is(json: &Json, name: &str) -> bool {
    json.get(name) == Some(&Json::Bool(true))
}

/// The object with this name. A missing one is made, and one of another kind is a form that nobody knows.
pub(crate) fn inside<'a>(
    json: &'a mut Json,
    name: &str,
) -> Result<&'a mut Map<String, Json>, Trouble> {
    let inner = object(json)?
        .entry(name)
        .or_insert_with(|| Json::Object(Map::new()));
    object(inner)
}

/// Every text in a list, or `None` if something in it is none.
pub(crate) fn texts(json: &Json) -> Option<Vec<String>> {
    let list = json.as_array()?.iter();
    list.map(|one| one.as_str().map(String::from)).collect()
}

pub(crate) fn object(json: &mut Json) -> Result<&mut Map<String, Json>, Trouble> {
    json.as_object_mut().ok_or(Trouble::UnknownForm)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn half_a_letter_damages_nothing() {
        // The two pieces of U+1F600.
        let [first, second] = ["d83d", "de00"].map(|piece| format!("\\u{piece}"));
        let large = first.to_uppercase().replace('U', "u");
        for (text, is) in [
            (format!("nice {first}"), "nice \u{fffd}"),
            (format!("{second}{first}x"), "\u{fffd}\u{fffd}x"),
            (
                format!("{first}{first}{second} {large}{second}"),
                "\u{fffd}\u{1f600} \u{1f600}",
            ),
            // Only a text about it, beside a real one.
            (
                format!("\\{first} \\\\{first} \\n"),
                "\\ud83d \\\u{fffd} \n",
            ),
        ] {
            let json = format!("{{\"a\":\"{text}\"}}");
            assert_eq!(read(json.as_bytes()).unwrap()["a"], is, "{json}");
        }
        for damaged in [r#"{"a":"\ud83d"#, r#"{"a":"\ud83"}"#, r#"{"a":"\"#, "\\"] {
            assert_eq!(read(damaged.as_bytes()), Err(Trouble::Damaged), "{damaged}");
        }
    }
}
