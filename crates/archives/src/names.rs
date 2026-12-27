//! Names in archives: which letters they are, and which of them can be the name of a file.

use encoding_rs::Encoding;
use std::borrow::Cow;

/// Longer paths can't be opened by most programs, and the folder around them needs some room, too.
const LONGEST: usize = 3000;
const DEEPEST: usize = 200;

/// The parts of a path, or why it can't be one.
pub fn parts(raw: &[u8]) -> Result<Vec<Vec<u8>>, &'static str> {
    let mut parts = Vec::new();
    let mut length = 0;
    for part in raw.split(|byte| *byte == b'/') {
        match part {
            b"" | b"." => continue,
            b".." => return Err("its name leads out of the folder"),
            part if part.len() > 255 => return Err("its name is too long"),
            part => {
                length += part.len() + 1;
                parts.push(clean(part));
            }
        }
    }
    if length > LONGEST || parts.len() > DEEPEST {
        return Err("it lies too deep in other folders");
    }
    Ok(parts)
}

/// Without letters that nobody sees, or that turn others around: they are for lying about what a file is.
fn clean(part: &[u8]) -> Vec<u8> {
    match std::str::from_utf8(part) {
        Ok(text) if text.contains(is_odd) => text.replace(is_odd, "_").into_bytes(),
        Ok(_) => part.to_vec(),
        // Linux takes any bytes. They stay as they are, but for the ones that move a cursor.
        Err(_) => {
            let odd = |byte: &u8| *byte < 0x20 || *byte == 0x7f;
            let clean = part.iter().map(|byte| if odd(byte) { b'_' } else { *byte });
            clean.collect()
        }
    }
}

fn is_odd(c: char) -> bool {
    let turns =
        matches!(u32::from(c), 0x200b..=0x200f | 0x2028..=0x202e | 0x2060..=0x206f | 0xfeff);
    c.is_control() || turns
}

/// For a message: short, and on one line.
pub fn shown(raw: &[u8]) -> String {
    let text = String::from_utf8_lossy(raw).replace(is_odd, "_");
    let letters: Vec<char> = text.chars().collect();
    if letters.len() <= 80 {
        return text;
    }
    let start: String = letters[..40].iter().collect();
    let end: String = letters[letters.len() - 36..].iter().collect();
    format!("{start}…{end}")
}

/// The name of a file in a ZIP that doesn't say which letters it has: those of the Windows that made it. Nobody knows which
/// one that was, so the language of the person decides.
pub fn from_old_windows<'a>(raw: &'a [u8], language: &str) -> Cow<'a, str> {
    if let Ok(text) = std::str::from_utf8(raw) {
        return text.into();
    }
    let encoding: Option<&'static Encoding> = match language.get(..2).unwrap_or_default() {
        "ru" | "uk" | "be" | "bg" | "sr" => Some(encoding_rs::IBM866),
        "ja" => Some(encoding_rs::SHIFT_JIS),
        "ko" => Some(encoding_rs::EUC_KR),
        "zh" if language.starts_with("zh_TW") || language.starts_with("zh_HK") => {
            Some(encoding_rs::BIG5)
        }
        "zh" => Some(encoding_rs::GBK),
        _ => None,
    };
    let known = encoding
        .and_then(|encoding| encoding.decode_without_bom_handling_and_without_replacement(raw));
    known.unwrap_or_else(|| {
        raw.iter()
            .map(|byte| western(*byte))
            .collect::<String>()
            .into()
    })
}

/// Code page 850, for Western Europe. The one of the United States, 437, has the same letters where it has any.
fn western(byte: u8) -> char {
    const UPPER: &str = "ÇüéâäàåçêëèïîìÄÅÉæÆôöòûùÿÖÜø£Ø×ƒáíóúñÑªº¿®¬½¼¡«»░▒▓│┤ÁÂÀ©╣║╗╝¢¥┐└┴┬├─┼ãÃ╚╔╩╦╠═╬¤ðÐÊËÈıÍÎÏ┘┌█▄¦Ì▀ÓßÔÒõÕµþÞÚÛÙýÝ¯´\u{ad}±‗¾¶§÷¸°¨·¹³²■\u{a0}";
    match byte {
        0..=0x7f => char::from(byte),
        _ => UPPER.chars().nth(usize::from(byte) - 0x80).unwrap_or('_'),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_stays_inside_and_can_be_read() {
        let of = |raw: &str| {
            parts(raw.as_bytes()).map(|parts| {
                let parts = parts
                    .into_iter()
                    .map(|part| String::from_utf8(part).unwrap());
                parts.collect::<Vec<_>>().join("|")
            })
        };
        assert_eq!(of("a/b.txt").unwrap(), "a|b.txt");
        assert_eq!(of("/etc/./passwd/").unwrap(), "etc|passwd");
        assert_eq!(of("a\nb/\u{202e}gpj.exe").unwrap(), "a_b|_gpj.exe");
        assert_eq!(of("..").unwrap_err(), "its name leads out of the folder");
        assert_eq!(
            of("a/../../b").unwrap_err(),
            "its name leads out of the folder"
        );
        assert_eq!(of("...").unwrap(), "...");
        assert!(of(&"a".repeat(4000)).is_err());
        assert!(of(&"abcdefghi/".repeat(400)).is_err());
        assert!(of(&"a/".repeat(300)).is_err());
        assert_eq!(parts(b"\xfc\x1b[2J").unwrap(), [b"\xfc_[2J".to_vec()]);
    }

    #[test]
    fn old_names_have_the_letters_of_their_language() {
        assert_eq!(
            from_old_windows(b"Gr\x81\xe1e.txt", "de_AT.UTF-8"),
            "Grüße.txt"
        );
        assert_eq!(from_old_windows("Grüße".as_bytes(), "ru_RU"), "Grüße");
        assert_eq!(from_old_windows(b"\x84\xae\xac\xa0", "ru_RU.UTF-8"), "Дома");
        assert_eq!(from_old_windows(b"\x93\xfa\x96\x7b", "ja_JP.UTF-8"), "日本");
        assert_eq!(
            (0x80..=0xffu8).map(western).filter(|c| *c == '_').count(),
            0
        );
    }
}
