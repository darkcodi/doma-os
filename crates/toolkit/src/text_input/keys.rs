//! Recording a key combination.

use crate::{
    control::{Input, InputCx},
    event::{Key, KeyPress, What},
};

/// Takes a combination and tells the app. False for everything that is typed as usual.
pub(super) fn input(input: &Input, cx: &mut InputCx) -> bool {
    match input {
        // The desktop gives up its own shortcuts, or `Super+E` would open Files instead of being recorded.
        Input::Focus => cx.all_keys(true),
        Input::Blur => cx.all_keys(false),
        Input::Key(press) => {
            let alone = matches!(press.key, Key::F(_) | Key::Other(_));
            if !press.mods.is_command() && !alone {
                return false;
            }
            if let Some(keys) = written(press).filter(|_| !press.repeat) {
                cx.tell(What::Custom(keys.into()));
            }
            // Nothing else may happen, whether it can be recorded or not.
            return press.key != Key::Modifier;
        }
        _ => {}
    }
    false
}

/// The combination as the profile writes it, `doma_profile::canonical_keys`: modifiers in their order, and the key with
/// its xkb name.
fn written(press: &KeyPress) -> Option<String> {
    let key = match press.key {
        Key::Modifier => return None,
        // With another alphabet, the key is called after its letter on a Latin keyboard, as shortcuts find it.
        Key::Char(letter) if letter.is_alphanumeric() => press
            .latin
            .filter(|_| !letter.is_ascii())
            .unwrap_or(letter)
            .to_uppercase()
            .collect(),
        // `Shift+1` is `!` on many keyboards, but the key is still the one with the 1.
        Key::Char(sign) => match press.latin.filter(|_| press.mods.shift) {
            Some(digit) => digit.to_uppercase().collect(),
            None => sign_name(sign)?.to_string(),
        },
        Key::Return => "Return".into(),
        Key::Escape => "Escape".into(),
        Key::Tab => "Tab".into(),
        Key::Backspace => "BackSpace".into(),
        Key::Delete => "Delete".into(),
        Key::Insert => "Insert".into(),
        Key::Up => "Up".into(),
        Key::Down => "Down".into(),
        Key::Left => "Left".into(),
        Key::Right => "Right".into(),
        Key::Home => "Home".into(),
        Key::End => "End".into(),
        Key::PageUp => "Page_Up".into(),
        Key::PageDown => "Page_Down".into(),
        Key::Menu => "Menu".into(),
        Key::F(number) => format!("F{number}"),
        Key::Other(symbol) => symbol_name(symbol)?.to_string(),
    };
    let mods = press.mods;
    let held = [
        (mods.ctrl, "Ctrl+"),
        (mods.alt, "Alt+"),
        (mods.shift, "Shift+"),
        (mods.logo, "Super+"),
    ];
    let mut keys: String = held
        .into_iter()
        .filter_map(|(held, name)| held.then_some(name))
        .collect();
    keys.push_str(&key);
    Some(keys)
}

fn sign_name(sign: char) -> Option<&'static str> {
    Some(match sign {
        ' ' => "space",
        '-' => "minus",
        '=' => "equal",
        ',' => "comma",
        '.' => "period",
        '/' => "slash",
        '\\' => "backslash",
        ';' => "semicolon",
        '\'' => "apostrophe",
        '`' => "grave",
        '[' => "bracketleft",
        ']' => "bracketright",
        '+' => "plus",
        '<' => "less",
        '>' => "greater",
        '#' => "numbersign",
        '*' => "asterisk",
        '!' => "exclam",
        '"' => "quotedbl",
        '$' => "dollar",
        '%' => "percent",
        '&' => "ampersand",
        '(' => "parenleft",
        ')' => "parenright",
        ':' => "colon",
        '?' => "question",
        '@' => "at",
        '^' => "asciicircum",
        '_' => "underscore",
        '{' => "braceleft",
        '|' => "bar",
        '}' => "braceright",
        '~' => "asciitilde",
        _ => return None,
    })
}

/// Keys without a letter, by their X symbol: those that Doma has something on, and some that only their owner knows a use for.
fn symbol_name(symbol: u32) -> Option<&'static str> {
    Some(match symbol {
        0xff13 => "Pause",
        0xff14 => "Scroll_Lock",
        0xff61 => "Print",
        0x1008_ff02 => "XF86MonBrightnessUp",
        0x1008_ff03 => "XF86MonBrightnessDown",
        0x1008_ff04 => "XF86KbdLightOnOff",
        0x1008_ff05 => "XF86KbdBrightnessUp",
        0x1008_ff06 => "XF86KbdBrightnessDown",
        0x1008_ff11 => "XF86AudioLowerVolume",
        0x1008_ff12 => "XF86AudioMute",
        0x1008_ff13 => "XF86AudioRaiseVolume",
        0x1008_ff14 => "XF86AudioPlay",
        0x1008_ff15 => "XF86AudioStop",
        0x1008_ff16 => "XF86AudioPrev",
        0x1008_ff17 => "XF86AudioNext",
        0x1008_ff18 => "XF86HomePage",
        0x1008_ff19 => "XF86Mail",
        0x1008_ff1b => "XF86Search",
        0x1008_ff1d => "XF86Calculator",
        0x1008_ff20 => "XF86Calendar",
        0x1008_ff2a => "XF86PowerOff",
        0x1008_ff2c => "XF86Eject",
        0x1008_ff2d => "XF86ScreenSaver",
        0x1008_ff2e => "XF86WWW",
        0x1008_ff2f => "XF86Sleep",
        0x1008_ff30 => "XF86Favorites",
        0x1008_ff31 => "XF86AudioPause",
        0x1008_ff32 => "XF86AudioMedia",
        0x1008_ff33 => "XF86MyComputer",
        0x1008_ff3e => "XF86AudioRewind",
        0x1008_ff41 => "XF86Launch1",
        0x1008_ff42 => "XF86Launch2",
        0x1008_ff43 => "XF86Launch3",
        0x1008_ff44 => "XF86Launch4",
        0x1008_ff45 => "XF86Launch5",
        0x1008_ff46 => "XF86Launch6",
        0x1008_ff47 => "XF86Launch7",
        0x1008_ff48 => "XF86Launch8",
        0x1008_ff49 => "XF86Launch9",
        0x1008_ff4a => "XF86LaunchA",
        0x1008_ff4b => "XF86LaunchB",
        0x1008_ff56 => "XF86Close",
        0x1008_ff59 => "XF86Display",
        0x1008_ff5b => "XF86Documents",
        0x1008_ff5d => "XF86Explorer",
        0x1008_ff7f => "XF86TaskPane",
        0x1008_ff81 => "XF86Tools",
        0x1008_ff8f => "XF86WebCam",
        0x1008_ff93 => "XF86Battery",
        0x1008_ff94 => "XF86Bluetooth",
        0x1008_ff95 => "XF86WLAN",
        0x1008_ff97 => "XF86AudioForward",
        0x1008_ffa9 => "XF86TouchpadToggle",
        0x1008_ffb0 => "XF86TouchpadOn",
        0x1008_ffb1 => "XF86TouchpadOff",
        0x1008_ffb2 => "XF86AudioMicMute",
        0x1008_ffb3 => "XF86Keyboard",
        0x1008_ffb5 => "XF86RFKill",
        0x1008_11af => "XF86DisplayToggle",
        0x1008_11bc => "XF86NotificationCenter",
        0x1008_1243 => "XF86ControlPanel",
        0x1008_1244 => "XF86AppSelect",
        0x1008_1245 => "XF86Screensaver",
        0x1008_1247 => "XF86Assistant",
        0x1008_1249 => "XF86EmojiPicker",
        0x1008_1250 => "XF86BrightnessMin",
        0x1008_1251 => "XF86BrightnessMax",
        0x1008_127a => "XF86SelectiveScreenshot",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::{Mods, Shortcut};

    #[test]
    fn combinations_are_written_as_in_the_profile() {
        for (pressed, written) in [
            ("Super+E", "Super+E"),
            ("Super+Shift+Alt+Ctrl+x", "Ctrl+Alt+Shift+Super+X"),
            ("Ctrl+Page Up", "Ctrl+Page_Up"),
            ("Super+Space", "Super+space"),
            ("Ctrl+Plus", "Ctrl+plus"),
            ("Super+Return", "Super+Return"),
            ("F5", "F5"),
        ] {
            let keys: Shortcut = pressed.parse().unwrap();
            let press = KeyPress::new(keys.key, keys.mods);
            assert_eq!(super::written(&press).as_deref(), Some(written));
        }
        let shifted = KeyPress {
            key: Key::Char('!'),
            mods: Mods {
                shift: true,
                logo: true,
                ..Mods::NONE
            },
            text: None,
            latin: Some('1'),
            repeat: false,
            code: None,
            real: None,
        };
        assert_eq!(super::written(&shifted).as_deref(), Some("Shift+Super+1"));
        let of_layout = |letter: char, latin: Option<char>| {
            super::written(&KeyPress {
                key: Key::Char(letter),
                mods: Mods::CTRL,
                text: None,
                latin,
                repeat: false,
                code: None,
                real: None,
            })
        };
        assert_eq!(of_layout('щ', Some('o')).as_deref(), Some("Ctrl+O"));
        assert_eq!(of_layout('ö', None).as_deref(), Some("Ctrl+Ö"));
        assert_eq!(
            of_layout('a', Some('q')).as_deref(),
            Some("Ctrl+A"),
            "a French keyboard"
        );
    }
}
