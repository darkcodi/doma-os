//! The messages of the Internet Printing Protocol (RFC 8010), as far as Doma needs them: groups of attributes with values.
//!
//! What comes back has names of printers and titles of documents in it, and those come from strangers. So nothing in here trusts
//! a length, and [`clean`] is the only way to a text that may be shown.

/// Requests that the print service understands (RFC 8011, and those of CUPS from 0x4000 on).
pub mod op {
    pub const PRINT_JOB: u16 = 0x0002;
    pub const CANCEL_JOB: u16 = 0x0008;
    pub const GET_JOB_ATTRIBUTES: u16 = 0x0009;
    pub const GET_JOBS: u16 = 0x000A;
    pub const GET_PRINTER_ATTRIBUTES: u16 = 0x000B;
    pub const HOLD_JOB: u16 = 0x000C;
    pub const RELEASE_JOB: u16 = 0x000D;
    pub const PAUSE_PRINTER: u16 = 0x0010;
    pub const RESUME_PRINTER: u16 = 0x0011;
    pub const CREATE_PRINTER_SUBSCRIPTIONS: u16 = 0x0016;
    pub const GET_SUBSCRIPTIONS: u16 = 0x0019;
    pub const CANCEL_JOBS: u16 = 0x0038;
    pub const GET_PRINTERS: u16 = 0x4002;
    pub const ADD_PRINTER: u16 = 0x4003;
    pub const DELETE_PRINTER: u16 = 0x4004;
    pub const SET_DEFAULT: u16 = 0x400A;
    pub const GET_DEVICES: u16 = 0x400B;
}

/// What a group of attributes is about, and which sort of value one has.
pub mod tag {
    pub const OPERATION: u8 = 0x01;
    pub const JOB: u8 = 0x02;
    pub const END: u8 = 0x03;
    pub const PRINTER: u8 = 0x04;
    pub const SUBSCRIPTION: u8 = 0x06;

    pub const INTEGER: u8 = 0x21;
    pub const BOOLEAN: u8 = 0x22;
    pub const ENUM: u8 = 0x23;
    pub const OCTETS: u8 = 0x30;
    pub const BEGIN_COLLECTION: u8 = 0x34;
    pub const TEXT_WITH_LANGUAGE: u8 = 0x35;
    pub const NAME_WITH_LANGUAGE: u8 = 0x36;
    pub const END_COLLECTION: u8 = 0x37;
    pub const TEXT: u8 = 0x41;
    pub const NAME: u8 = 0x42;
    pub const KEYWORD: u8 = 0x44;
    pub const URI: u8 = 0x45;
    pub const CHARSET: u8 = 0x47;
    pub const LANGUAGE: u8 = 0x48;
    pub const MIME: u8 = 0x49;
}

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    /// Also an enum.
    Number(i32),
    Bool(bool),
    /// Every sort of text, as it came. Not for people, see [`clean`].
    Text(String),
    /// Something that Doma doesn't read, such as a size of paper in numbers.
    Other,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Attribute {
    pub name: String,
    /// The tag of its values.
    pub tag: u8,
    pub values: Vec<Value>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Group {
    pub tag: u8,
    pub attributes: Vec<Attribute>,
}

/// A request or an answer.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Message {
    /// What is asked for, or how it went.
    pub code: u16,
    pub id: i32,
    pub groups: Vec<Group>,
}

impl Attribute {
    pub fn new(tag: u8, name: &str, values: impl IntoIterator<Item = Value>) -> Attribute {
        Attribute {
            name: name.into(),
            tag,
            values: values.into_iter().collect(),
        }
    }

    pub fn text(tag: u8, name: &str, value: impl Into<String>) -> Attribute {
        Attribute::new(tag, name, [Value::Text(value.into())])
    }

    pub fn texts<'a>(tag: u8, name: &str, values: impl IntoIterator<Item = &'a str>) -> Attribute {
        let values = values.into_iter().map(|value| Value::Text(value.into()));
        Attribute::new(tag, name, values)
    }

    pub fn number(tag: u8, name: &str, value: i32) -> Attribute {
        Attribute::new(tag, name, [Value::Number(value)])
    }

    pub fn flag(name: &str, value: bool) -> Attribute {
        Attribute::new(tag::BOOLEAN, name, [Value::Bool(value)])
    }
}

impl Group {
    pub fn new(tag: u8, attributes: impl IntoIterator<Item = Attribute>) -> Group {
        Group {
            tag,
            attributes: attributes.into_iter().collect(),
        }
    }

    pub fn get(&self, name: &str) -> Option<&Attribute> {
        self.attributes
            .iter()
            .find(|attribute| attribute.name == name)
    }

    pub fn number(&self, name: &str) -> Option<i32> {
        match self.get(name)?.values.first()? {
            Value::Number(number) => Some(*number),
            _ => None,
        }
    }

    pub fn numbers(&self, name: &str) -> Vec<i32> {
        let values = self.get(name).into_iter().flat_map(|found| &found.values);
        let numbers = values.filter_map(|value| match value {
            Value::Number(number) => Some(*number),
            _ => None,
        });
        numbers.collect()
    }

    pub fn flag(&self, name: &str) -> Option<bool> {
        match self.get(name)?.values.first()? {
            Value::Bool(value) => Some(*value),
            _ => None,
        }
    }

    pub fn text(&self, name: &str) -> Option<&str> {
        self.texts(name).next()
    }

    pub fn texts(&self, name: &str) -> impl Iterator<Item = &str> {
        let values = self.get(name).into_iter().flat_map(|found| &found.values);
        values.filter_map(|value| match value {
            Value::Text(text) => Some(text.as_str()),
            _ => None,
        })
    }
}

impl Message {
    /// A request, with what every one begins with.
    pub fn request(code: u16) -> Message {
        let begin = Group::new(
            tag::OPERATION,
            [
                Attribute::text(tag::CHARSET, "attributes-charset", "utf-8"),
                Attribute::text(tag::LANGUAGE, "attributes-natural-language", "en"),
            ],
        );
        Message {
            code,
            id: 1,
            groups: vec![begin],
        }
    }

    /// With this in the first group.
    pub fn with(mut self, attribute: Attribute) -> Message {
        if let Some(group) = self.groups.first_mut() {
            group.attributes.push(attribute);
        }
        self
    }

    pub fn group(mut self, group: Group) -> Message {
        self.groups.push(group);
        self
    }

    pub fn of(&self, tag: u8) -> impl Iterator<Item = &Group> {
        self.groups.iter().filter(move |group| group.tag == tag)
    }

    /// What the print service says about how it went, for the journal.
    pub fn status_message(&self) -> &str {
        let mut said = self.of(tag::OPERATION);
        said.find_map(|group| group.text("status-message"))
            .unwrap_or_default()
    }

    pub fn write(&self) -> Vec<u8> {
        let mut out = vec![2, 0];
        out.extend(self.code.to_be_bytes());
        out.extend(self.id.to_be_bytes());
        for group in &self.groups {
            out.push(group.tag);
            for attribute in &group.attributes {
                for (at, value) in attribute.values.iter().enumerate() {
                    let bytes = match value {
                        Value::Number(number) => number.to_be_bytes().to_vec(),
                        Value::Bool(value) => vec![u8::from(*value)],
                        Value::Text(text) => text.as_bytes().to_vec(),
                        Value::Other => continue,
                    };
                    // Only the first value has a name.
                    let name = if at == 0 { attribute.name.as_str() } else { "" };
                    out.push(attribute.tag);
                    put(&mut out, name.as_bytes());
                    put(&mut out, &bytes);
                }
            }
        }
        out.push(tag::END);
        out
    }
}

fn put(out: &mut Vec<u8>, bytes: &[u8]) {
    // Nobody makes one that long, and one byte more would shift everything behind it.
    let bytes = &bytes[..bytes.len().min(i16::MAX as usize)];
    out.extend((bytes.len() as u16).to_be_bytes());
    out.extend(bytes);
}

/// It isn't an IPP message, or not a whole one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Unreadable;

/// Reads an answer bit by bit, because the list of devices comes one after the other, over many seconds.
#[derive(Debug, Default)]
pub struct Reader {
    bytes: Vec<u8>,
    at: usize,
    message: Option<Message>,
    /// How deep it is in values that have values.
    depth: usize,
    done: bool,
}

impl Reader {
    /// Takes what has arrived. Groups that are whole can be taken with [`Reader::groups`].
    pub fn read(&mut self, bytes: &[u8]) -> Result<(), Unreadable> {
        self.bytes.extend(bytes);
        if self.message.is_none() {
            let Some(head) = self.bytes.get(..8) else {
                return Ok(());
            };
            if !(1..=2).contains(&head[0]) {
                return Err(Unreadable);
            }
            self.message = Some(Message {
                code: u16::from_be_bytes([head[2], head[3]]),
                id: i32::from_be_bytes([head[4], head[5], head[6], head[7]]),
                groups: Vec::new(),
            });
            self.at = 8;
        }
        while !self.done && self.step()? {}
        self.bytes.drain(..std::mem::take(&mut self.at));
        Ok(())
    }

    /// Reads one more value, or the head of a group. `false` if it isn't all there yet.
    fn step(&mut self) -> Result<bool, Unreadable> {
        let rest = &self.bytes[self.at..];
        let Some(&tag) = rest.first() else {
            return Ok(false);
        };
        let message = self.message.as_mut().ok_or(Unreadable)?;
        if tag < 0x10 {
            self.at += 1;
            self.depth = 0;
            match tag {
                tag::END => self.done = true,
                _ => message.groups.push(Group::new(tag, [])),
            }
            return Ok(true);
        }
        let Some((name, rest)) = take(&rest[1..])? else {
            return Ok(false);
        };
        let Some((value, rest)) = take(rest)? else {
            return Ok(false);
        };
        let group = message.groups.last_mut().ok_or(Unreadable)?;
        if self.depth == 0 {
            let read = read_value(tag, value)?;
            match (name.is_empty(), group.attributes.last_mut()) {
                (true, Some(last)) => last.values.push(read),
                (true, None) => return Err(Unreadable),
                (false, _) => group.attributes.push(Attribute {
                    name: String::from_utf8_lossy(name).into_owned(),
                    tag,
                    values: vec![read],
                }),
            }
        }
        match tag {
            tag::BEGIN_COLLECTION => self.depth += 1,
            tag::END_COLLECTION => self.depth = self.depth.checked_sub(1).ok_or(Unreadable)?,
            _ => {}
        }
        self.at = self.bytes.len() - rest.len();
        Ok(true)
    }

    /// What is known already. The last group may still grow.
    pub fn so_far(&self) -> Option<&Message> {
        self.message.as_ref()
    }

    pub fn finish(self) -> Result<Message, Unreadable> {
        self.message.filter(|_| self.done).ok_or(Unreadable)
    }
}

/// What was wanted, and the rest.
type Taken<'a> = (&'a [u8], &'a [u8]);

/// A length and as many bytes. `None` if they aren't all there yet.
fn take(from: &[u8]) -> Result<Option<Taken<'_>>, Unreadable> {
    let Some((length, rest)) = from.split_first_chunk::<2>() else {
        return Ok(None);
    };
    let length = usize::from(u16::from_be_bytes(*length));
    if length > i16::MAX as usize {
        return Err(Unreadable);
    }
    Ok(rest.split_at_checked(length))
}

fn read_value(tag: u8, value: &[u8]) -> Result<Value, Unreadable> {
    let text = |bytes: &[u8]| Value::Text(String::from_utf8_lossy(bytes).into_owned());
    Ok(match tag {
        tag::INTEGER | tag::ENUM => Value::Number(i32::from_be_bytes(
            value.try_into().map_err(|_| Unreadable)?,
        )),
        tag::BOOLEAN => Value::Bool(value != [0]),
        // The language comes first, and nobody needs it.
        tag::TEXT_WITH_LANGUAGE | tag::NAME_WITH_LANGUAGE => {
            let (_, rest) = take(value)?.ok_or(Unreadable)?;
            text(take(rest)?.ok_or(Unreadable)?.0)
        }
        tag::OCTETS | 0x40..=0x4F => text(value),
        _ => Value::Other,
    })
}

/// How long a name or a title may be on screen.
const LONGEST: usize = 120;

/// A text of a stranger as one line for people: no control characters, nothing that turns the direction of what follows, and
/// not longer than a line can take.
pub fn clean(text: &str) -> String {
    let turns = |c: char| matches!(c, '\u{200B}'..='\u{200F}' | '\u{2028}'..='\u{202E}' | '\u{2060}'..='\u{206F}' | '\u{FEFF}');
    let mut out = String::new();
    let mut letters = 0;
    for c in text.chars() {
        if turns(c) {
            continue;
        }
        let c = if c.is_control() || c.is_whitespace() {
            ' '
        } else {
            c
        };
        if c == ' ' && (out.is_empty() || out.ends_with(' ')) {
            continue;
        }
        if letters == LONGEST {
            out.push('…');
            break;
        }
        out.push(c);
        letters += 1;
    }
    out.truncate(out.trim_end().len());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message() -> Message {
        Message::request(op::GET_JOBS)
            .with(Attribute::texts(
                tag::KEYWORD,
                "requested-attributes",
                ["job-id", "job-name"],
            ))
            .group(Group::new(
                tag::JOB,
                [
                    Attribute::number(tag::INTEGER, "job-id", 7),
                    Attribute::flag("last", true),
                ],
            ))
    }

    #[test]
    fn what_is_written_can_be_read_in_pieces_of_any_size() {
        let bytes = message().write();
        for size in [1, 2, 3, 7, bytes.len()] {
            let mut reader = Reader::default();
            for piece in bytes.chunks(size) {
                reader.read(piece).unwrap();
            }
            assert_eq!(reader.finish(), Ok(message()));
        }
    }

    #[test]
    fn values_with_values_in_them_are_one_that_nobody_reads() {
        let mut bytes = message().write();
        bytes.pop();
        for (tag, name, value) in [
            (tag::BEGIN_COLLECTION, "media-col", ""),
            (0x4A, "", "media-size"),
            (tag::BEGIN_COLLECTION, "", ""),
            (0x4A, "", "x-dimension"),
            (tag::INTEGER, "", "abcd"),
            (tag::END_COLLECTION, "", ""),
            (tag::END_COLLECTION, "", ""),
            (tag::TEXT, "after", "yes"),
        ] {
            bytes.push(tag);
            put(&mut bytes, name.as_bytes());
            put(&mut bytes, value.as_bytes());
        }
        bytes.push(tag::END);
        let mut reader = Reader::default();
        reader.read(&bytes).unwrap();
        let read = reader.finish().unwrap();
        let group = read.of(tag::JOB).next().unwrap();
        assert_eq!(group.get("media-col").unwrap().values, [Value::Other]);
        assert_eq!(group.text("after"), Some("yes"));
        assert_eq!(group.attributes.len(), 4);
    }

    /// Whatever one byte becomes, there is an answer or a refusal, and neither a panic nor a huge list.
    #[test]
    fn a_broken_answer_never_does_harm() {
        let bytes = message().write();
        for at in 0..bytes.len() {
            for other in 0..=255 {
                let mut broken = bytes.clone();
                broken[at] = other;
                let mut reader = Reader::default();
                if reader.read(&broken).is_ok() {
                    let _ = reader.finish();
                }
            }
            let mut reader = Reader::default();
            reader.read(&bytes[..at]).unwrap();
            assert_eq!(reader.finish(), Err(Unreadable));
        }
    }

    #[test]
    fn a_title_of_a_stranger_is_one_short_line() {
        assert_eq!(clean("  a\n\tb\u{202E}c\u{0}  "), "a bc");
        assert_eq!(clean("\u{202E}\n"), "");
        let long = clean(&"x".repeat(10_000));
        assert_eq!(long.chars().count(), LONGEST + 1);
        assert!(long.ends_with('…'));
    }
}
