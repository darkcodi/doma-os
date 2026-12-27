//! Which key of the keyboard is which button. They are the ones of the original.

use crate::model::{Button, Operation};
use doma_toolkit::{Key, KeyPress};

/// The button for a key. `None` if it has none.
pub fn button_for(press: &KeyPress) -> Option<Button> {
    let button = if press.mods.ctrl && !press.mods.alt && !press.mods.logo {
        with_ctrl(press)
    } else if press.mods.is_command() {
        None
    } else {
        press
            .code
            .and_then(on_the_number_pad)
            .or_else(|| alone(press))
    }?;
    // Whoever holds a key wants more digits, or fewer. Nothing else is meant twice.
    let repeats = matches!(button, Button::Digit(_) | Button::Backspace);
    (repeats || !press.repeat).then_some(button)
}

fn with_ctrl(press: &KeyPress) -> Option<Button> {
    Some(match letter(press)? {
        'l' => Button::MemoryClear,
        'r' => Button::MemoryRecall,
        'm' => Button::MemoryStore,
        'p' => Button::MemoryAdd,
        _ => return None,
    })
}

/// The letter of a key. With another alphabet, the one that a Latin keyboard has there.
fn letter(press: &KeyPress) -> Option<char> {
    match press.key {
        Key::Char(letter) if letter.is_ascii() => Some(letter),
        Key::Char(_) => press.latin,
        _ => None,
    }
}

/// By its place, so that Num Lock doesn't matter. The numbers are those of Linux (`input-event-codes.h`).
fn on_the_number_pad(code: u32) -> Option<Button> {
    Some(match code {
        71..=73 => Button::Digit((code - 71 + 7) as u8),
        75..=77 => Button::Digit((code - 75 + 4) as u8),
        79..=81 => Button::Digit((code - 79 + 1) as u8),
        82 => Button::Digit(0),
        // It types a point or a comma, whichever the keyboard has.
        83 | 121 => Button::Point,
        55 => Button::Do(Operation::Multiply),
        74 => Button::Do(Operation::Subtract),
        78 => Button::Do(Operation::Add),
        98 => Button::Do(Operation::Divide),
        96 | 117 => Button::Equals,
        118 => Button::Sign,
        _ => return None,
    })
}

fn alone(press: &KeyPress) -> Option<Button> {
    Some(match press.key {
        Key::Char(digit @ '0'..='9') => Button::Digit(digit as u8 - b'0'),
        Key::Char('.' | ',') => Button::Point,
        Key::Char('+') => Button::Do(Operation::Add),
        Key::Char('-' | '−') => Button::Do(Operation::Subtract),
        Key::Char('*' | '×') => Button::Do(Operation::Multiply),
        Key::Char('/' | '÷') => Button::Do(Operation::Divide),
        Key::Char('=') | Key::Return => Button::Equals,
        Key::Char('%') => Button::Percent,
        Key::Char('@') => Button::Root,
        Key::Backspace => Button::Backspace,
        Key::Delete => Button::ClearEntry,
        Key::Escape => Button::Clear,
        Key::F(9) => Button::Sign,
        _ if letter(press) == Some('r') => Button::Reciprocal,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use doma_toolkit::Mods;

    fn with(keys: &str) -> Option<Button> {
        let keys: doma_toolkit::Shortcut = keys.parse().expect("a key");
        button_for(&KeyPress::new(keys.key, keys.mods))
    }

    #[test]
    fn every_key_of_the_original_has_its_button() {
        for (keys, button) in [
            ("0", Button::Digit(0)),
            ("7", Button::Digit(7)),
            (".", Button::Point),
            (",", Button::Point),
            ("Plus", Button::Do(Operation::Add)),
            ("-", Button::Do(Operation::Subtract)),
            ("*", Button::Do(Operation::Multiply)),
            ("/", Button::Do(Operation::Divide)),
            ("=", Button::Equals),
            ("Return", Button::Equals),
            ("%", Button::Percent),
            ("@", Button::Root),
            ("r", Button::Reciprocal),
            ("F9", Button::Sign),
            ("Backspace", Button::Backspace),
            ("Delete", Button::ClearEntry),
            ("Escape", Button::Clear),
            ("Ctrl+L", Button::MemoryClear),
            ("Ctrl+R", Button::MemoryRecall),
            ("Ctrl+M", Button::MemoryStore),
            ("Ctrl+P", Button::MemoryAdd),
        ] {
            assert_eq!(with(keys), Some(button), "{keys}");
        }
        for keys in ["x", "l", "Ctrl+1", "Alt+1", "Super+R", "Up", "Tab", "F8"] {
            assert_eq!(with(keys), None, "{keys}");
        }
    }

    #[test]
    fn the_number_pad_works_without_num_lock() {
        let pad = |code: u32, key: Key| {
            let press = KeyPress::new(key, Mods::NONE);
            button_for(&KeyPress {
                code: Some(code),
                ..press
            })
        };
        for (code, digit, without) in [
            (82, '0', Key::Insert),
            (79, '1', Key::End),
            (80, '2', Key::Down),
            (81, '3', Key::PageDown),
            (75, '4', Key::Left),
            (76, '5', Key::Other(0xff9d)),
            (77, '6', Key::Right),
            (71, '7', Key::Home),
            (72, '8', Key::Up),
            (73, '9', Key::PageUp),
        ] {
            let button = Some(Button::Digit(digit as u8 - b'0'));
            assert_eq!(pad(code, Key::Char(digit)), button);
            assert_eq!(pad(code, without), button, "{digit} without Num Lock");
        }
        for key in [Key::Char('.'), Key::Char(','), Key::Delete] {
            assert_eq!(pad(83, key), Some(Button::Point));
        }
        assert_eq!(pad(96, Key::Return), Some(Button::Equals));
        // The other key with that name.
        assert_eq!(pad(111, Key::Delete), Some(Button::ClearEntry));
    }

    #[test]
    fn a_key_that_is_held_types_on_and_calculates_once() {
        let held = |key| {
            button_for(&KeyPress {
                repeat: true,
                ..KeyPress::new(key, Mods::NONE)
            })
        };
        assert_eq!(held(Key::Char('7')), Some(Button::Digit(7)));
        assert_eq!(held(Key::Backspace), Some(Button::Backspace));
        assert_eq!(held(Key::Return), None);
        assert_eq!(held(Key::Char('+')), None);
    }

    #[test]
    fn letters_work_with_another_alphabet() {
        let press = |letter, latin, mods| {
            button_for(&KeyPress {
                latin: Some(latin),
                ..KeyPress::new(Key::Char(letter), mods)
            })
        };
        assert_eq!(press('к', 'r', Mods::NONE), Some(Button::Reciprocal));
        assert_eq!(press('ь', 'm', Mods::CTRL), Some(Button::MemoryStore));
        // On a French keyboard, these signs are where others have digits.
        assert_eq!(
            press('-', '6', Mods::NONE),
            Some(Button::Do(Operation::Subtract))
        );
    }
}
