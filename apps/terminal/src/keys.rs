//! What a program gets for a key.
//!
//! Programs that ask for nothing get what xterm has always sent. Those that ask for the
//! [keyboard protocol of kitty](https://sw.kovidgoyal.net/kitty/keyboard-protocol/) can tell every key from every other
//! one, and hear when one is let go.

use alacritty_terminal::term::TermMode;
use doma_toolkit::{Key, KeyPress, Mods};

/// What happened to the key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Did {
    Press,
    Repeat,
    LetGo,
}

/// `None` if the program doesn't hear of it.
pub fn bytes(press: &KeyPress, did: Did, mode: TermMode) -> Option<Vec<u8>> {
    let asked = TermMode::DISAMBIGUATE_ESC_CODES
        | TermMode::REPORT_ALL_KEYS_AS_ESC
        | TermMode::REPORT_EVENT_TYPES;
    let text = match mode.intersects(asked) {
        true => precise(press, did, mode)?,
        false if did == Did::LetGo => return None,
        false => usual(press, mode)?,
    };
    Some(text.into_bytes())
}

/// The letter with everything that is held, such as `A` for `Alt+Shift+A`.
fn sign(press: &KeyPress) -> Option<char> {
    let Key::Char(letter) = press.key else {
        return None;
    };
    let shifted = || {
        if press.mods.shift {
            letter.to_uppercase().next()
        } else {
            None
        }
    };
    let real = press.real.and_then(|real| real.sign);
    real.or_else(shifted).or(Some(letter))
}

/// The keys of the number pad have symbols of their own.
fn pad(press: &KeyPress) -> Option<u32> {
    let symbol = press.real?.symbol;
    (0xff80..=0xffbd).contains(&symbol).then_some(symbol)
}

/// As xterm counts what is held, from 1 on.
fn held(mods: Mods) -> u8 {
    1 + u8::from(mods.shift)
        + 2 * u8::from(mods.alt)
        + 4 * u8::from(mods.ctrl)
        + 8 * u8::from(mods.logo)
}

/// What comes after `Esc [` for keys that move or do something: a number and how it ends.
fn function(key: Key) -> Option<(u8, char)> {
    Some(match key {
        Key::Up => (1, 'A'),
        Key::Down => (1, 'B'),
        Key::Right => (1, 'C'),
        Key::Left => (1, 'D'),
        Key::Home => (1, 'H'),
        Key::End => (1, 'F'),
        Key::Insert => (2, '~'),
        Key::Delete => (3, '~'),
        Key::PageUp => (5, '~'),
        Key::PageDown => (6, '~'),
        Key::F(at @ 1..=4) => (1, char::from(b'P' + at - 1)),
        Key::F(at @ 5..=20) => (
            ([
                15, 17, 18, 19, 20, 21, 23, 24, 25, 26, 28, 29, 31, 32, 33, 34,
            ][usize::from(at) - 5]),
            '~',
        ),
        Key::Menu => (29, '~'),
        _ => return None,
    })
}

fn usual(press: &KeyPress, mode: TermMode) -> Option<String> {
    let mods = press.mods;
    let meta = |text: String| {
        if mods.alt {
            format!("\x1b{text}")
        } else {
            text
        }
    };
    if let Some(symbol) = pad(press) {
        // With Num Lock, the pad writes numbers even if a program wants to know its keys, as in xterm. Or nobody could
        // write a number in vim.
        let num_lock = press.real.is_some_and(|real| real.num_lock);
        if mode.contains(TermMode::APP_KEYPAD) && !num_lock && mods.is_none() {
            let own = match symbol {
                0xff8d => Some('M'),
                0xffaa..=0xffaf => char::from_u32(u32::from('j') + symbol - 0xffaa),
                0xffbd => Some('X'),
                _ => None,
            };
            if let Some(own) = own {
                return Some(format!("\x1bO{own}"));
            }
        }
    }
    let arrows = mode.contains(TermMode::APP_CURSOR);
    Some(match press.key {
        Key::Return => meta("\r".into()),
        Key::Escape => meta("\x1b".into()),
        Key::Tab if mods.shift => meta("\x1b[Z".into()),
        Key::Tab => meta("\t".into()),
        Key::Backspace if mods.ctrl => meta("\x08".into()),
        Key::Backspace => meta("\x7f".into()),
        Key::Char(_) if mods.ctrl => meta(control(press)?.to_string()),
        Key::Char(_) if mods.alt => meta(sign(press)?.to_string()),
        Key::Char(_) if mods.logo => return None,
        Key::Char(letter) => press.text.clone().unwrap_or_else(|| letter.to_string()),
        Key::Menu => return None,
        key => {
            let (number, end) = function(key)?;
            match (held(mods), end) {
                (1, 'P'..='S') => format!("\x1bO{end}"),
                (1, '~') => format!("\x1b[{number}~"),
                (1, _) if arrows => format!("\x1bO{end}"),
                (1, _) => format!("\x1b[{end}"),
                (held, _) => format!("\x1b[{number};{held}{end}"),
            }
        }
    })
}

/// `Ctrl` with a letter is one of the first 32 signs. What the other keys send is as old as the terminals that did it.
fn control(press: &KeyPress) -> Option<char> {
    // With a layout without Latin letters, the key counts.
    let own = sign(press)?;
    let own = if own.is_ascii() { own } else { press.latin? };
    let code = match own.to_ascii_lowercase() {
        letter @ 'a'..='z' => letter as u8 & 0x1f,
        ' ' | '@' | '2' => 0,
        '[' | '{' | '3' => 27,
        '\\' | '|' | '4' => 28,
        ']' | '}' | '5' => 29,
        '^' | '~' | '6' => 30,
        '_' | '/' | '-' | '7' => 31,
        '?' | '8' => 127,
        other if other.is_ascii() => other as u8,
        _ => return None,
    };
    Some(char::from(code))
}

/// The number of a key in the protocol: the letter it has with nothing held, or a number for the others.
fn number(press: &KeyPress) -> Option<u32> {
    if let Some(symbol) = pad(press) {
        let own = match symbol {
            0xffb0..=0xffb9 => 57399 + symbol - 0xffb0,
            0xffae => 57409,
            0xffaf => 57410,
            0xffaa => 57411,
            0xffad => 57412,
            0xffab => 57413,
            0xff8d => 57414,
            0xffbd => 57415,
            0xffac => 57416,
            0xff96 => 57417,
            0xff98 => 57418,
            0xff97 => 57419,
            0xff99 => 57420,
            0xff9a => 57421,
            0xff9b => 57422,
            0xff95 => 57423,
            0xff9c => 57424,
            0xff9e => 57425,
            0xff9f => 57426,
            0xff9d => 57427,
            _ => 0,
        };
        if own > 0 {
            return Some(own);
        }
    }
    Some(match press.key {
        Key::Escape => 27,
        Key::Return => 13,
        Key::Tab => 9,
        Key::Backspace => 127,
        Key::Char(letter) => {
            let plain = press.real.and_then(|real| real.plain);
            // `!` is on the same key as `1`, and the key is what counts.
            plain
                .or(press.latin.filter(|_| press.mods.shift))
                .unwrap_or(letter)
                .into()
        }
        Key::Menu => 57363,
        Key::F(at @ 13..=35) => 57376 + u32::from(at) - 13,
        Key::Modifier => match press.real?.symbol {
            0xffe5 => 57358,
            0xff7f => 57360,
            0xffe1 => 57441,
            0xffe3 => 57442,
            0xffe9 | 0xffe7 => 57443,
            0xffeb => 57444,
            0xffe2 => 57447,
            0xffe4 => 57448,
            0xffea | 0xffe8 => 57449,
            0xffec => 57450,
            0xfe03 => 57453,
            _ => return None,
        },
        Key::Other(symbol) => match symbol {
            0xff14 => 57359,
            0xff61 => 57361,
            0xff13 => 57362,
            _ => return None,
        },
        _ => return None,
    })
}

fn precise(press: &KeyPress, did: Did, mode: TermMode) -> Option<String> {
    let everything = mode.contains(TermMode::REPORT_ALL_KEYS_AS_ESC);
    let events = mode.contains(TermMode::REPORT_EVENT_TYPES);
    if did == Did::LetGo && !events || press.key == Key::Modifier && !everything {
        return None;
    }
    let mods = press.mods;
    let text = press
        .text
        .as_deref()
        .filter(|text| !text.starts_with(char::is_control));
    if !everything {
        // Whatever a program did to the keyboard, a person can still type `reset` and Return.
        let plain =
            matches!(press.key, Key::Return | Key::Tab | Key::Backspace) && pad(press).is_none();
        if plain && did == Did::LetGo {
            return None;
        }
        if plain && mods.is_none() {
            return usual(press, TermMode::empty());
        }
        let is_text = matches!(press.key, Key::Char(_)) && !mods.is_command();
        if is_text
            && did != Did::LetGo
            && let Some(text) = text
        {
            return Some(text.to_string());
        }
    }
    let real = press.real.unwrap_or_default();
    let mut held = held(mods);
    // Whoever types text knows the case of its letters already.
    if everything || !matches!(press.key, Key::Char(_)) {
        held = held.wrapping_add(64 * u8::from(real.caps_lock));
        if real.num_lock {
            held = held.saturating_add(128);
        }
    }
    let event = match did {
        Did::Press => "",
        Did::Repeat if events => ":2",
        Did::Repeat => "",
        Did::LetGo => ":3",
    };
    let has_more = held > 1 || !event.is_empty();
    // Those of the number pad and from F13 on have only a number.
    let own = matches!(press.key, Key::F(13..) | Key::Menu) || pad(press).is_some();
    if let Some((first, end)) = function(press.key).filter(|_| !own) {
        // In this form, F3 would look like the answer to where the cursor is.
        let (first, end) = if press.key == Key::F(3) {
            (13, '~')
        } else {
            (first, end)
        };
        return Some(match (has_more, end) {
            (true, _) => format!("\x1b[{first};{held}{event}{end}"),
            (false, '~') => format!("\x1b[{first}~"),
            (false, _) => format!("\x1b[{end}"),
        });
    }
    let number = number(press)?;
    let mut keys = number.to_string();
    if mode.contains(TermMode::REPORT_ALTERNATE_KEYS)
        && matches!(press.key, Key::Char(_))
        && pad(press).is_none()
    {
        let shifted = sign(press)
            .map(u32::from)
            .filter(|own| mods.shift && *own != number);
        let latin = press.latin.map(u32::from).filter(|own| *own != number);
        match (shifted, latin) {
            (Some(shifted), Some(latin)) => keys += &format!(":{shifted}:{latin}"),
            (Some(shifted), None) => keys += &format!(":{shifted}"),
            (None, Some(latin)) => keys += &format!("::{latin}"),
            (None, None) => {}
        }
    }
    let reports_text =
        everything && mode.contains(TermMode::REPORT_ASSOCIATED_TEXT) && did != Did::LetGo;
    let text = text.filter(|_| reports_text).map(|text| {
        let letters: Vec<_> = text
            .chars()
            .map(|letter| u32::from(letter).to_string())
            .collect();
        letters.join(":")
    });
    Some(match (has_more, text) {
        (true, Some(text)) => format!("\x1b[{keys};{held}{event};{text}u"),
        (false, Some(text)) => format!("\x1b[{keys};;{text}u"),
        (true, None) => format!("\x1b[{keys};{held}{event}u"),
        (false, None) => format!("\x1b[{keys}u"),
    })
}

#[cfg(test)]
mod tests {
    use doma_toolkit::RealKey;

    use super::*;

    const CTRL_SHIFT: Mods = Mods {
        ctrl: true,
        shift: true,
        alt: false,
        logo: false,
    };

    fn sent(key: Key, mods: Mods, mode: TermMode) -> String {
        sent_by(&KeyPress::new(key, mods), mode)
    }

    fn sent_by(press: &KeyPress, mode: TermMode) -> String {
        String::from_utf8(bytes(press, Did::Press, mode).unwrap_or_default()).unwrap()
    }

    fn real(
        key: Key,
        mods: Mods,
        symbol: u32,
        sign: Option<char>,
        plain: Option<char>,
    ) -> KeyPress {
        KeyPress {
            real: Some(RealKey {
                symbol,
                sign,
                plain,
                ..RealKey::default()
            }),
            ..KeyPress::new(key, mods)
        }
    }

    #[test]
    fn letters_and_controls_are_as_always() {
        let none = TermMode::empty();
        for (key, mods, expected) in [
            (Key::Char('a'), Mods::NONE, "a"),
            (Key::Char('a'), Mods::SHIFT, "A"),
            (Key::Char('ж'), Mods::NONE, "ж"),
            (Key::Char('c'), Mods::CTRL, "\x03"),
            (Key::Char(' '), Mods::CTRL, "\0"),
            (Key::Char('['), Mods::CTRL, "\x1b"),
            (Key::Char('/'), Mods::CTRL, "\x1f"),
            (Key::Char('b'), Mods::ALT, "\x1bb"),
            (Key::Char('.'), Mods::ALT, "\x1b."),
            (Key::Return, Mods::NONE, "\r"),
            (Key::Return, Mods::ALT, "\x1b\r"),
            (Key::Backspace, Mods::NONE, "\x7f"),
            (Key::Backspace, Mods::CTRL, "\x08"),
            (Key::Backspace, Mods::ALT, "\x1b\x7f"),
            (Key::Tab, Mods::SHIFT, "\x1b[Z"),
            (Key::Up, Mods::NONE, "\x1b[A"),
            (Key::Right, Mods::CTRL, "\x1b[1;5C"),
            (Key::Home, Mods::NONE, "\x1b[H"),
            (Key::Delete, Mods::NONE, "\x1b[3~"),
            (Key::PageUp, CTRL_SHIFT, "\x1b[5;6~"),
            (Key::F(1), Mods::NONE, "\x1bOP"),
            (Key::F(1), Mods::SHIFT, "\x1b[1;2P"),
            (Key::F(5), Mods::NONE, "\x1b[15~"),
            (Key::F(12), Mods::NONE, "\x1b[24~"),
            (Key::Modifier, Mods::CTRL, ""),
        ] {
            assert_eq!(sent(key, mods, none), expected, "{key:?} with {mods:?}");
        }
        assert_eq!(sent(Key::Up, Mods::NONE, TermMode::APP_CURSOR), "\x1bOA");
        assert_eq!(sent(Key::Up, Mods::CTRL, TermMode::APP_CURSOR), "\x1b[1;5A");
    }

    #[test]
    fn alt_and_shift_keep_the_case_and_ctrl_works_on_every_layout() {
        let press = real(
            Key::Char('a'),
            Mods {
                shift: true,
                ..Mods::ALT
            },
            0x41,
            Some('A'),
            Some('a'),
        );
        assert_eq!(sent_by(&press, TermMode::empty()), "\x1bA");
        let russian = KeyPress {
            latin: Some('c'),
            ..KeyPress::new(Key::Char('с'), Mods::CTRL)
        };
        assert_eq!(sent_by(&russian, TermMode::empty()), "\x03");
    }

    #[test]
    fn the_number_pad_writes_numbers_and_can_be_told_from_other_keys() {
        let app = TermMode::APP_KEYPAD;
        let enter = real(Key::Return, Mods::NONE, 0xff8d, None, None);
        assert_eq!(sent_by(&enter, TermMode::empty()), "\r");
        assert_eq!(sent_by(&enter, app), "\x1bOM");
        let plus = real(Key::Char('+'), Mods::NONE, 0xffab, Some('+'), Some('+'));
        assert_eq!(sent_by(&plus, TermMode::empty()), "+");
        assert_eq!(sent_by(&plus, app), "\x1bOk");
        let mut seven = real(Key::Char('7'), Mods::NONE, 0xffb7, Some('7'), None);
        seven.real.as_mut().unwrap().num_lock = true;
        assert_eq!(sent_by(&seven, app), "7");
        assert_eq!(
            sent_by(&enter, TermMode::DISAMBIGUATE_ESC_CODES),
            "\x1b[57414u"
        );
    }

    /// The examples are from the description of the protocol, and from what kitty itself sends.
    #[test]
    fn programs_that_ask_can_tell_every_key_from_every_other_one() {
        let first = TermMode::DISAMBIGUATE_ESC_CODES;
        for (key, mods, expected) in [
            (Key::Char('a'), Mods::NONE, "a"),
            (Key::Char('a'), Mods::SHIFT, "A"),
            (Key::Char('i'), Mods::CTRL, "\x1b[105;5u"),
            (Key::Char('a'), CTRL_SHIFT, "\x1b[97;6u"),
            (Key::Char('a'), Mods::ALT, "\x1b[97;3u"),
            (Key::Escape, Mods::NONE, "\x1b[27u"),
            (Key::Return, Mods::NONE, "\r"),
            (Key::Return, Mods::SHIFT, "\x1b[13;2u"),
            (Key::Tab, Mods::NONE, "\t"),
            (Key::Tab, Mods::SHIFT, "\x1b[9;2u"),
            (Key::Backspace, Mods::CTRL, "\x1b[127;5u"),
            (Key::Up, Mods::NONE, "\x1b[A"),
            (Key::Up, Mods::SHIFT, "\x1b[1;2A"),
            (Key::F(1), Mods::NONE, "\x1b[P"),
            (Key::F(3), Mods::NONE, "\x1b[13~"),
            (Key::F(5), Mods::CTRL, "\x1b[15;5~"),
            (Key::F(13), Mods::NONE, "\x1b[57376u"),
        ] {
            assert_eq!(sent(key, mods, first), expected, "{key:?} with {mods:?}");
        }
    }

    #[test]
    fn programs_can_hear_everything_about_a_key() {
        let all = TermMode::KITTY_KEYBOARD_PROTOCOL;
        assert_eq!(sent(Key::Char('a'), Mods::NONE, all), "\x1b[97;;97u");
        assert_eq!(sent(Key::Return, Mods::NONE, all), "\x1b[13u");
        let big = real(Key::Char('a'), Mods::SHIFT, 0x41, Some('A'), Some('a'));
        assert_eq!(sent_by(&big, all), "\x1b[97:65;2;65u");
        let russian = KeyPress {
            latin: Some('f'),
            ..real(Key::Char('а'), Mods::NONE, 0x6c1, Some('а'), Some('а'))
        };
        assert_eq!(sent_by(&russian, all), "\x1b[1072::102;;1072u");
        let shift = real(Key::Modifier, Mods::SHIFT, 0xffe1, None, None);
        assert_eq!(sent_by(&shift, all), "\x1b[57441;2u");

        let events = TermMode::DISAMBIGUATE_ESC_CODES | TermMode::REPORT_EVENT_TYPES;
        let press = KeyPress::new(Key::Char('a'), Mods::NONE);
        let up = |key: Key| bytes(&KeyPress::new(key, Mods::NONE), Did::LetGo, events);
        assert_eq!(bytes(&press, Did::Repeat, events).unwrap(), b"a");
        assert_eq!(up(Key::Char('a')).unwrap(), b"\x1b[97;1:3u");
        assert_eq!(up(Key::Up).unwrap(), b"\x1b[1;1:3A");
        assert_eq!(up(Key::Return), None);
        let held = bytes(&KeyPress::new(Key::Left, Mods::NONE), Did::Repeat, events);
        assert_eq!(held.unwrap(), b"\x1b[1;1:2D");
    }

    #[test]
    fn nobody_hears_of_keys_that_are_let_go_unless_asked() {
        let press = KeyPress::new(Key::Char('a'), Mods::NONE);
        for mode in [TermMode::empty(), TermMode::DISAMBIGUATE_ESC_CODES] {
            assert_eq!(bytes(&press, Did::LetGo, mode), None);
        }
    }
}
