//! What a program gets for the mouse, if it asked for it.

use alacritty_terminal::term::TermMode;
use doma_toolkit::{Mods, MouseButton};

/// Something the pointer did over a cell. Both are counted from 0.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Did {
    Press(MouseButton),
    LetGo(MouseButton),
    /// With this button held.
    Move(Option<MouseButton>),
    /// One step: up, down, left or right.
    Wheel(Way),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Way {
    Up,
    Down,
    Left,
    Right,
}

/// Whether the program wants to hear of it at all.
pub fn is_wanted(did: Did, mode: TermMode) -> bool {
    match did {
        Did::Move(None) => mode.contains(TermMode::MOUSE_MOTION),
        Did::Move(Some(_)) => mode.intersects(TermMode::MOUSE_MOTION | TermMode::MOUSE_DRAG),
        _ => mode.intersects(TermMode::MOUSE_MODE),
    }
}

pub fn bytes(
    did: Did,
    (column, row): (usize, usize),
    mods: Mods,
    mode: TermMode,
) -> Option<Vec<u8>> {
    if !is_wanted(did, mode) {
        return None;
    }
    let button = |button: MouseButton| match button {
        MouseButton::Left => 0,
        MouseButton::Middle => 1,
        MouseButton::Right => 2,
        // As xterm says it.
        MouseButton::Back => 128,
        MouseButton::Forward => 129,
    };
    let own = match did {
        Did::Press(own) | Did::LetGo(own) => button(own),
        Did::Move(held) => 32 + held.map_or(3, button),
        Did::Wheel(way) => 64 + way as u32,
    };
    let own = own + 4 * u32::from(mods.shift) + 8 * u32::from(mods.alt) + 16 * u32::from(mods.ctrl);
    let gone = matches!(did, Did::LetGo(_));
    if mode.contains(TermMode::SGR_MOUSE) {
        let end = if gone { 'm' } else { 'M' };
        return Some(format!("\x1b[<{own};{};{}{end}", column + 1, row + 1).into_bytes());
    }
    // The old way doesn't say which button was let go, and has no numbers for places far away.
    let own = if gone { own | 3 } else { own };
    let mut bytes = b"\x1b[M".to_vec();
    bytes.push(32 + own as u8);
    for place in [column, row] {
        let place = u32::try_from(place).ok()? + 33;
        if mode.contains(TermMode::UTF8_MOUSE) {
            let place = char::from_u32(place).filter(|place| *place < '\u{800}')?;
            bytes.extend(place.to_string().bytes());
        } else {
            bytes.push(u8::try_from(place).ok()?);
        }
    }
    Some(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    const CLICKS: TermMode = TermMode::MOUSE_REPORT_CLICK;

    fn sent(did: Did, at: (usize, usize), mode: TermMode) -> Option<String> {
        bytes(did, at, Mods::NONE, mode).map(|bytes| bytes.escape_ascii().to_string())
    }

    #[test]
    fn clicks_and_the_wheel_have_their_numbers() {
        let mode = CLICKS | TermMode::SGR_MOUSE;
        let left = MouseButton::Left;
        assert_eq!(
            sent(Did::Press(left), (0, 0), mode).unwrap(),
            "\\x1b[<0;1;1M"
        );
        assert_eq!(
            sent(Did::LetGo(left), (299, 9), mode).unwrap(),
            "\\x1b[<0;300;10m"
        );
        assert_eq!(
            sent(Did::Press(MouseButton::Right), (1, 2), mode).unwrap(),
            "\\x1b[<2;2;3M"
        );
        assert_eq!(
            sent(Did::Wheel(Way::Up), (4, 4), mode).unwrap(),
            "\\x1b[<64;5;5M"
        );
        assert_eq!(
            sent(Did::Wheel(Way::Right), (4, 4), mode).unwrap(),
            "\\x1b[<67;5;5M"
        );
        let held = bytes(Did::Press(left), (0, 0), Mods::CTRL, mode).unwrap();
        assert_eq!(held, b"\x1b[<16;1;1M");
    }

    #[test]
    fn moves_are_only_for_those_who_asked() {
        let (alone, held) = (Did::Move(None), Did::Move(Some(MouseButton::Left)));
        let sgr = TermMode::SGR_MOUSE;
        assert_eq!(sent(held, (0, 0), CLICKS | sgr), None);
        assert_eq!(sent(alone, (0, 0), TermMode::MOUSE_DRAG | sgr), None);
        assert_eq!(
            sent(held, (0, 0), TermMode::MOUSE_DRAG | sgr).unwrap(),
            "\\x1b[<32;1;1M"
        );
        assert_eq!(
            sent(alone, (0, 0), TermMode::MOUSE_MOTION | sgr).unwrap(),
            "\\x1b[<35;1;1M"
        );
        assert_eq!(sent(Did::Press(MouseButton::Left), (0, 0), sgr), None);
    }

    #[test]
    fn the_old_way_ends_where_its_numbers_do() {
        let press = Did::Press(MouseButton::Left);
        assert_eq!(sent(press, (0, 0), CLICKS).unwrap(), "\\x1b[M !!");
        assert_eq!(
            sent(Did::LetGo(MouseButton::Left), (0, 0), CLICKS).unwrap(),
            "\\x1b[M#!!"
        );
        assert_eq!(sent(press, (223, 0), CLICKS), None);
        assert_eq!(
            sent(press, (223, 0), CLICKS | TermMode::UTF8_MOUSE).unwrap(),
            "\\x1b[M \\xc4\\x80!"
        );
    }
}
