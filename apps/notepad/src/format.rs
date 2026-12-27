//! How a text is written in a file: its encoding and its line ends. What a file has stays, unless somebody wants something else.

use std::sync::Arc;

use chardetng::{EncodingDetector, Iso2022JpDetection, Utf8Detection};
use encoding_rs::{Encoding, UTF_8, UTF_16BE, UTF_16LE, WINDOWS_1252};
use serde::{Deserialize, Serialize};

/// What people can choose, in this order.
pub const ENCODINGS: [(&str, &str); 17] = [
    ("UTF-8", "Unicode (UTF-8)"),
    ("UTF-16LE", "Unicode (UTF-16)"),
    ("UTF-16BE", "Unicode (UTF-16, big end first)"),
    ("windows-1252", "Western European"),
    ("windows-1250", "Central European"),
    ("windows-1251", "Cyrillic (Windows)"),
    ("KOI8-R", "Cyrillic (KOI8-R)"),
    ("IBM866", "Cyrillic (DOS)"),
    ("windows-1253", "Greek"),
    ("windows-1254", "Turkish"),
    ("windows-1257", "Baltic"),
    ("windows-1255", "Hebrew"),
    ("windows-1256", "Arabic"),
    ("Shift_JIS", "Japanese"),
    ("EUC-KR", "Korean"),
    ("gb18030", "Chinese, simplified"),
    ("Big5", "Chinese, traditional"),
];

/// A guess needs no more than this.
const ENOUGH: usize = 1 << 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Ends {
    #[default]
    Linux,
    Windows,
    /// A Mac from before 2001.
    Mac,
    /// Some lines end in one way and some in another. They stay as they are.
    Mixed,
}

impl Ends {
    pub fn name(self) -> &'static str {
        match self {
            Ends::Linux => "Linux",
            Ends::Windows => "Windows",
            Ends::Mac => "Old Mac",
            Ends::Mixed => "Mixed",
        }
    }

    fn of(text: &str) -> Ends {
        let count = |sign| text.bytes().filter(|byte| *byte == sign).count();
        let (feeds, returns) = (count(b'\n'), count(b'\r'));
        if returns == 0 {
            return Ends::Linux;
        }
        match text.matches("\r\n").count() {
            both if both == feeds && both == returns => Ends::Windows,
            0 if feeds == 0 => Ends::Mac,
            _ => Ends::Mixed,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Format {
    /// One of [`ENCODINGS`], or another that a guess has found.
    pub encoding: String,
    /// The file begins with a mark that says which Unicode it is.
    pub mark: bool,
    pub ends: Ends,
}

impl Default for Format {
    fn default() -> Format {
        Format {
            encoding: UTF_8.name().into(),
            mark: false,
            ends: Ends::default(),
        }
    }
}

impl Format {
    fn own(&self) -> &'static Encoding {
        Encoding::for_label(self.encoding.as_bytes()).unwrap_or(UTF_8)
    }

    /// For the status bar.
    pub fn name(&self) -> String {
        let is_wide = self.encoding.starts_with("UTF-16");
        match (self.encoding.as_str(), self.mark) {
            ("UTF-8", true) => "UTF-8 with mark".into(),
            _ if is_wide => "UTF-16".into(),
            (own, _) => ENCODINGS
                .iter()
                .find(|(name, _)| *name == own && own != "UTF-8")
                .map_or(own, |(_, words)| words)
                .into(),
        }
    }
}

/// What was in a file.
#[derive(Debug, Clone, PartialEq)]
pub struct Read {
    /// With `\n` at the end of each line, unless they are mixed.
    pub text: String,
    pub format: Format,
    /// It is a text, and not a picture or a program.
    pub is_text: bool,
    /// The same bytes come out when it is written again.
    pub is_exact: bool,
}

/// Turns bytes into a text, in this encoding or in the one that they look like.
pub fn read(bytes: &[u8], wanted: Option<&str>) -> Read {
    let marked = Encoding::for_bom(bytes);
    let wanted = wanted.and_then(|name| Encoding::for_label(name.as_bytes()));
    let (encoding, is_text) = match (wanted, marked) {
        (Some(wanted), _) => (wanted, true),
        (None, Some((marked, _))) => (marked, true),
        (None, None) => guess(bytes),
    };
    let skip = marked
        .filter(|(own, _)| *own == encoding)
        .map_or(0, |(_, long)| long);
    let (text, broken) = encoding.decode_without_bom_handling(&bytes[skip..]);
    let ends = Ends::of(&text);
    let text = match ends {
        Ends::Windows => text.replace("\r\n", "\n"),
        Ends::Mac => text.replace('\r', "\n"),
        _ => text.into_owned(),
    };
    let format = Format {
        encoding: encoding.name().into(),
        mark: skip > 0,
        ends,
    };
    // Some of the old encodings have several bytes for one letter. UTF-8 without a mistake always comes out as it went in.
    let is_exact = !broken
        && is_text
        && (encoding == UTF_8 || {
            let whole: Arc<str> = text.as_str().into();
            let mut written = Vec::with_capacity(bytes.len());
            write(&[whole], &format, &mut |part| {
                written.extend_from_slice(part);
                Ok(())
            })
            .is_ok()
                && written == bytes
        });
    // Nobody has to see what a program would make of them.
    let text = if is_text {
        text
    } else {
        text.replace(
            |sign: char| sign.is_control() && !matches!(sign, '\n' | '\t'),
            "\u{fffd}",
        )
    };
    Read {
        text,
        format,
        is_text,
        is_exact,
    }
}

/// The encoding, and whether it is a text at all.
fn guess(bytes: &[u8]) -> (&'static Encoding, bool) {
    let some = &bytes[..bytes.len().min(ENOUGH)];
    if some.contains(&0) {
        // Every other byte of simple words in UTF-16 is a zero.
        let zeros = |first: usize| {
            some.iter()
                .skip(first)
                .step_by(2)
                .filter(|byte| **byte == 0)
                .count()
        };
        let (even, odd, most) = (zeros(0), zeros(1), some.len() / 2);
        return match () {
            () if bytes.len().is_multiple_of(2) && odd * 2 > most && even * 20 <= odd => {
                (UTF_16LE, true)
            }
            () if bytes.len().is_multiple_of(2) && even * 2 > most && odd * 20 <= even => {
                (UTF_16BE, true)
            }
            () => (WINDOWS_1252, false),
        };
    }
    if bytes.contains(&0) {
        return (WINDOWS_1252, false);
    }
    // `Esc` is in logs with colors, and a form feed in old texts.
    let odd =
        |byte: &&u8| **byte < b' ' && !matches!(**byte, b'\t' | b'\n' | b'\r' | 0x0c | 0x1b | 0x08);
    if some.iter().filter(odd).count() * 50 > some.len() {
        return (WINDOWS_1252, false);
    }
    if str::from_utf8(bytes).is_ok() {
        return (UTF_8, true);
    }
    let mut detector = EncodingDetector::new(Iso2022JpDetection::Deny);
    detector.feed(some, true);
    (detector.guess(None, Utf8Detection::Deny), true)
}

/// Why a text can't be written.
#[derive(Debug)]
pub enum Trouble {
    /// The encoding has no such letter.
    Letter(char),
    Disk(std::io::Error),
}

/// Writes a text as this format says.
pub fn write(
    parts: &[Arc<str>],
    format: &Format,
    to: &mut dyn FnMut(&[u8]) -> std::io::Result<()>,
) -> Result<(), Trouble> {
    let encoding = format.own();
    if format.mark {
        let mark: &[u8] = match () {
            () if encoding == UTF_16LE => &[0xff, 0xfe],
            () if encoding == UTF_16BE => &[0xfe, 0xff],
            () => &[0xef, 0xbb, 0xbf],
        };
        to(mark).map_err(Trouble::Disk)?;
    }
    let end = match format.ends {
        Ends::Windows => Some("\r\n"),
        Ends::Mac => Some("\r"),
        Ends::Linux | Ends::Mixed => None,
    };
    for part in parts {
        let ended;
        let part: &str = match end {
            Some(end) => {
                ended = part.replace('\n', end);
                &ended
            }
            None => part,
        };
        let done = if encoding == UTF_8 {
            to(part.as_bytes())
        } else if encoding == UTF_16LE || encoding == UTF_16BE {
            let bytes = if encoding == UTF_16LE {
                u16::to_le_bytes
            } else {
                u16::to_be_bytes
            };
            let wide: Vec<u8> = part.encode_utf16().flat_map(bytes).collect();
            to(&wide)
        } else {
            let (bytes, _, missing) = encoding.encode(part);
            if missing {
                let is_missing = |letter: &char| encoding.encode(letter.encode_utf8(&mut [0; 4])).2;
                return Err(Trouble::Letter(
                    part.chars().find(is_missing).unwrap_or('?'),
                ));
            }
            to(&bytes)
        };
        done.map_err(Trouble::Disk)?;
    }
    Ok(())
}

/// The same text with one kind of line ends, for one that had several.
pub fn even(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn again(read: &Read) -> Vec<u8> {
        let mut bytes = Vec::new();
        write(&[read.text.as_str().into()], &read.format, &mut |part| {
            bytes.extend_from_slice(part);
            Ok(())
        })
        .unwrap();
        bytes
    }

    #[test]
    fn what_a_file_has_stays() {
        let cases: [(&[u8], &str, &str, Ends); 11] = [
            (b"", "UTF-8", "", Ends::Linux),
            (b"eggs\nmilk", "UTF-8", "eggs\nmilk", Ends::Linux),
            (b"eggs\r\nmilk\r\n", "UTF-8", "eggs\nmilk\n", Ends::Windows),
            (b"eggs\rmilk", "UTF-8", "eggs\nmilk", Ends::Mac),
            (b"eggs\r\nmilk\nsoap\r", "UTF-8", "eggs\r\nmilk\nsoap\r", Ends::Mixed),
            (b"\xef\xbb\xbfca", "UTF-8", "ca", Ends::Linux),
            (b"\xff\xfec\0a\0\r\0\n\0", "UTF-16LE", "ca\n", Ends::Windows),
            (b"\xfe\xff\0c\0a", "UTF-16BE", "ca", Ends::Linux),
            (b"e\0g\0g\0s\0", "UTF-16LE", "eggs", Ends::Linux),
            (b"Un caf\xe9 au lait, s'il vous pla\xeet", "windows-1252", "Un café au lait, s'il vous plaît", Ends::Linux),
            (
                b"\xcf\xf0\xe8\xe2\xe5\xf2, \xea\xe0\xea \xe4\xe5\xeb\xe0? \xd1\xef\xe0\xf1\xe8\xe1\xee \xe1\xee\xeb\xfc\xf8\xee\xe5",
                "windows-1251",
                "Привет, как дела? Спасибо большое",
                Ends::Linux,
            ),
        ];
        for (bytes, encoding, text, ends) in cases {
            let read = read(bytes, None);
            assert_eq!(
                (
                    read.format.encoding.as_str(),
                    read.text.as_str(),
                    read.format.ends
                ),
                (encoding, text, ends)
            );
            assert!(read.is_text && read.is_exact, "{read:?}");
            assert_eq!(again(&read), bytes);
        }
    }

    #[test]
    fn a_wrong_guess_can_be_corrected() {
        let bytes = b"\xf0\xd2\xc9\xd7\xc5\xd4";
        assert_eq!(read(bytes, Some("KOI8-R")).text, "Привет");
        assert!(ENCODINGS.iter().all(|(name, _)| {
            Encoding::for_label(name.as_bytes()).is_some_and(|own| own.name() == *name)
        }));
        // Nothing that is read in a wrong encoding is written back broken.
        let wrong = read(b"\xffab\xe9", Some("UTF-8"));
        assert!(!wrong.is_exact);
    }

    #[test]
    fn a_picture_is_no_text() {
        assert!(!read(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\x01\0", None).is_text);
        assert!(!read(&[1, 2, 3, 4, 200, 201], None).is_text);
        assert!(read(b"\x1b[31mred\x1b[0m in a log\n", None).is_text);
    }

    #[test]
    fn letters_that_an_encoding_lacks_are_named() {
        let format = Format {
            encoding: "windows-1252".into(),
            ..Format::default()
        };
        let trouble = write(&["né ы".into()], &format, &mut |_| Ok(()));
        assert!(matches!(trouble, Err(Trouble::Letter('ы'))), "{trouble:?}");
    }
}
