//! The part of PulseAudio's protocol that Doma needs.
//!
//! PipeWire speaks it, and has to, because nearly every app does. It says all that Doma wants to know in a few messages, and
//! announces changes. PipeWire's own protocol would need its C library and a loop of its own in every program.
//!
//! A message is 20 bytes with its length, then values that each begin with a letter for their type. This reads all types, so
//! that a value that Doma doesn't know is skipped and not a problem.

/// The version of the protocol. The other side adapts to it, so nothing newer ever arrives.
pub const VERSION: u32 = 35;
/// Since this one, every field that is read here exists.
pub const OLDEST: u32 = 34;

/// What comes before the values of a message.
pub const HEAD: usize = 20;
/// Longer messages are nonsense.
pub const LONGEST: usize = 16 << 20;

/// Stands for "no number" and "not an answer".
pub const NONE: u32 = u32::MAX;

/// As loud as it gets without distortion.
pub const NORMAL: u32 = 0x10000;

pub mod command {
    pub const ERROR: u32 = 0;
    pub const REPLY: u32 = 2;
    pub const CREATE_PLAYBACK_STREAM: u32 = 3;
    pub const CREATE_RECORD_STREAM: u32 = 5;
    pub const AUTH: u32 = 8;
    pub const SET_CLIENT_NAME: u32 = 9;
    pub const DRAIN_PLAYBACK_STREAM: u32 = 12;
    pub const GET_SERVER_INFO: u32 = 20;
    pub const GET_SINKS: u32 = 22;
    pub const GET_SOURCES: u32 = 24;
    pub const GET_SINK_INPUTS: u32 = 30;
    pub const SUBSCRIBE: u32 = 35;
    pub const SET_SINK_VOLUME: u32 = 36;
    pub const SET_SINK_INPUT_VOLUME: u32 = 37;
    pub const SET_SOURCE_VOLUME: u32 = 38;
    pub const SET_SINK_MUTE: u32 = 39;
    pub const SET_SOURCE_MUTE: u32 = 40;
    pub const SET_DEFAULT_SINK: u32 = 44;
    pub const SET_DEFAULT_SOURCE: u32 = 45;
    pub const PLAYBACK_STREAM_KILLED: u32 = 64;
    pub const RECORD_STREAM_KILLED: u32 = 65;
    pub const EVENT: u32 = 66;
    pub const SET_SINK_INPUT_MUTE: u32 = 69;
}

/// Changes to sinks, sources and the server, which knows the defaults.
pub const EVENTS: u32 = 0x1 | 0x2 | 0x80;
/// Of the apps that play.
pub const PLAYING: u32 = 0x4;

/// How the samples of a stream are written.
#[derive(Debug, Clone, Copy)]
pub enum Samples {
    /// Whole numbers of 16 bits.
    Whole = 3,
    /// Numbers from -1 to 1, with 32 bits.
    Float = 5,
}

/// Where the channels of a stream belong.
pub const ONE: &[u8] = &[0];
pub const LEFT_AND_RIGHT: &[u8] = &[1, 2];

/// Writes the values of a message.
#[derive(Debug, Default, Clone)]
pub struct Writer(Vec<u8>);

impl Writer {
    pub fn number(mut self, number: u32) -> Self {
        self.0.push(b'L');
        self.0.extend(number.to_be_bytes());
        self
    }

    /// The text ends at its first zero, like every text here.
    pub fn text(mut self, text: &str) -> Self {
        self.0.push(b't');
        self.0.extend(text.bytes().take_while(|byte| *byte != 0));
        self.0.push(0);
        self
    }

    /// No text at all, which isn't the same as an empty one.
    pub fn no_text(mut self) -> Self {
        self.0.push(b'N');
        self
    }

    pub fn flag(mut self, flag: bool) -> Self {
        self.0.push(if flag { b'1' } else { b'0' });
        self
    }

    pub fn bytes(mut self, bytes: &[u8]) -> Self {
        self.0.push(b'x');
        self.0.extend((bytes.len() as u32).to_be_bytes());
        self.0.extend(bytes);
        self
    }

    /// A number below 256.
    pub fn small(mut self, number: u8) -> Self {
        self.0.extend([b'B', number]);
        self
    }

    /// What the samples of a stream are, and where its channels belong.
    pub fn samples(mut self, samples: Samples, rate: u32, channels: &[u8]) -> Self {
        let count = channels.len() as u8;
        self.0.extend([b'a', samples as u8, count]);
        self.0.extend(rate.to_be_bytes());
        self.0.extend([b'm', count]);
        self.0.extend(channels);
        self
    }

    pub fn volumes(mut self, volumes: &[u32]) -> Self {
        self.0.push(b'v');
        self.0.push(volumes.len() as u8);
        for volume in volumes {
            self.0.extend(volume.to_be_bytes());
        }
        self
    }

    /// Names and values, each with a zero at its end.
    pub fn properties(mut self, properties: &[(&str, &str)]) -> Self {
        self.0.push(b'P');
        for (name, value) in properties {
            let value = [value.as_bytes(), &[0]].concat();
            self = self.text(name).number(value.len() as u32).bytes(&value);
        }
        self.0.push(b'N');
        self
    }

    /// The whole message. The answer to it carries the same tag.
    pub fn message(self, command: u32, tag: u32) -> Vec<u8> {
        let values = Writer::default().number(command).number(tag).0;
        let length = (values.len() + self.0.len()) as u32;
        let mut message = Vec::with_capacity(HEAD + length as usize);
        message.extend(length.to_be_bytes());
        // The channel for commands, then an offset and flags, which only sound itself has.
        message.extend(NONE.to_be_bytes());
        message.extend([0; 12]);
        message.extend(values);
        message.extend(self.0);
        message
    }
}

/// A piece of sound for a stream, which the other side knows by the number of its channel.
pub fn sound(channel: u32, samples: &[u8]) -> Vec<u8> {
    let mut message = Vec::with_capacity(HEAD + samples.len());
    message.extend((samples.len() as u32).to_be_bytes());
    message.extend(channel.to_be_bytes());
    // Right after the last piece
    message.extend([0; 12]);
    message.extend(samples);
    message
}

/// Reads the values of a message. Everything gives `None` where the message ends or has something else.
#[derive(Debug, Clone, Copy)]
pub struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    pub fn new(values: &'a [u8]) -> Self {
        Reader(values)
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// What hasn't been read yet.
    pub fn rest(&self) -> &'a [u8] {
        self.0
    }

    fn take(&mut self, count: usize) -> Option<&'a [u8]> {
        let (taken, rest) = self.0.split_at_checked(count)?;
        self.0 = rest;
        Some(taken)
    }

    fn byte(&mut self) -> Option<u8> {
        self.take(1).map(|bytes| bytes[0])
    }

    fn word(&mut self) -> Option<u32> {
        let bytes = self.take(4)?;
        Some(u32::from_be_bytes(bytes.try_into().ok()?))
    }

    fn string(&mut self) -> Option<&'a [u8]> {
        let end = self.0.iter().position(|byte| *byte == 0)?;
        let text = self.take(end)?;
        self.take(1)?;
        Some(text)
    }

    pub fn number(&mut self) -> Option<u32> {
        match self.byte()? {
            b'L' => self.word(),
            _ => None,
        }
    }

    /// A number below 256.
    pub fn small(&mut self) -> Option<u8> {
        match self.byte()? {
            b'B' => self.byte(),
            _ => None,
        }
    }

    /// `Some(None)` if there is a place for a text and none in it.
    pub fn text(&mut self) -> Option<Option<&'a [u8]>> {
        match self.byte()? {
            b't' => self.string().map(Some),
            b'N' => Some(None),
            _ => None,
        }
    }

    pub fn flag(&mut self) -> Option<bool> {
        match self.byte()? {
            b'1' => Some(true),
            b'0' => Some(false),
            _ => None,
        }
    }

    /// One for each channel.
    pub fn volumes(&mut self) -> Option<Vec<u32>> {
        if self.byte()? != b'v' {
            return None;
        }
        let count = self.byte()?;
        (0..count).map(|_| self.word()).collect()
    }

    /// The values of the properties with these names.
    pub fn properties<const N: usize>(
        &mut self,
        names: [&str; N],
    ) -> Option<[Option<&'a [u8]>; N]> {
        match self.byte()? {
            b'P' => self.property_list(names),
            _ => None,
        }
    }

    fn property_list<const N: usize>(&mut self, names: [&str; N]) -> Option<[Option<&'a [u8]>; N]> {
        let mut found = [None; N];
        while let Some(name) = self.text()? {
            self.number()?;
            if self.byte()? != b'x' {
                return None;
            }
            let length = self.word()?;
            let value = self.take(length as usize)?;
            if let Some(place) = names.iter().position(|wanted| wanted.as_bytes() == name) {
                found[place] = Some(value.strip_suffix(&[0]).unwrap_or(value));
            }
        }
        Some(found)
    }

    /// Passes over some values, whatever they are.
    pub fn skip(&mut self, count: u32) -> Option<()> {
        for _ in 0..count {
            match self.byte()? {
                b't' => drop(self.string()?),
                b'N' | b'1' | b'0' => {}
                b'L' | b'V' => drop(self.take(4)?),
                b'B' => drop(self.take(1)?),
                b'R' | b'r' | b'U' | b'T' => drop(self.take(8)?),
                // Format, channels and rate of the samples
                b'a' => drop(self.take(6)?),
                b'x' => {
                    let length = self.word()?;
                    self.take(length as usize)?;
                }
                b'm' => {
                    let count = self.byte()?;
                    self.take(count.into())?;
                }
                b'v' => {
                    let count = self.byte()?;
                    self.take(usize::from(count) * 4)?;
                }
                b'P' => drop(self.property_list([])?),
                // A format has a number and properties of its own.
                b'f' => self.skip(2)?,
                _ => return None,
            }
        }
        Some(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_it_writes() {
        let message = Writer::default()
            .number(7)
            .text("name\0hidden")
            .flag(true)
            .volumes(&[1, NORMAL])
            .bytes(&[9; 3])
            .properties(&[("a", "one"), ("b", "two")])
            .number(8)
            .message(command::EVENT, 3);
        let length = u32::from_be_bytes(message[..4].try_into().unwrap());
        assert_eq!(length as usize, message.len() - HEAD);
        let mut reader = Reader::new(&message[HEAD..]);
        assert_eq!(reader.number(), Some(command::EVENT));
        assert_eq!(reader.number(), Some(3));
        assert_eq!(reader.number(), Some(7));
        assert_eq!(reader.text(), Some(Some(&b"name"[..])));
        assert_eq!(reader.flag(), Some(true));
        assert_eq!(reader.volumes(), Some(vec![1, NORMAL]));
        assert_eq!(reader.skip(1), Some(()));
        let found = reader.properties(["b", "missing"]);
        assert_eq!(found, Some([Some(&b"two"[..]), None]));
        assert_eq!(reader.number(), Some(8));
        assert!(reader.is_empty());
    }

    #[test]
    fn nonsense_reads_as_nothing() {
        for odd in [
            &b""[..],
            b"L\0\0",
            b"tno end",
            b"v\xff\0",
            b"x\xff\xff\xff\xffabc",
            b"Pt",
            b"Ptname\0L\0\0\0\x01x\0\0\0\x09a",
            b"fB\x01",
            b"?",
        ] {
            assert_eq!(Reader::new(odd).skip(1), None, "{odd:?}");
            assert_eq!(Reader::new(odd).number(), None);
            assert_eq!(Reader::new(odd).text(), None);
            assert_eq!(Reader::new(odd).volumes(), None);
            assert_eq!(Reader::new(odd).properties(["name"]), None);
        }
    }

    #[test]
    fn a_cut_off_message_never_panics() {
        let whole = Writer::default()
            .volumes(&[1, 2])
            .properties(&[("a", "one")])
            .bytes(b"abc")
            .0;
        for end in 0..whole.len() {
            assert_eq!(Reader::new(&whole[..end]).skip(3), None);
        }
        assert_eq!(Reader::new(&whole).skip(3), Some(()));
    }
}
