//! Keys as people write them: `Super+B`, `Ctrl+Shift+Left`, or `Super` alone for a tap.

use crate::error::did_you_mean;
use serde::{Deserialize, Serialize};
use std::fmt;
use std::str::FromStr;

/// A key that changes what others do while it is held.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Modifier {
    Ctrl,
    Alt,
    Shift,
    Super,
}

impl Modifier {
    /// In the order they are written in.
    pub const ALL: [Modifier; 4] = [
        Modifier::Ctrl,
        Modifier::Alt,
        Modifier::Shift,
        Modifier::Super,
    ];

    /// As it is written in a profile.
    pub fn as_str(self) -> &'static str {
        match self {
            Modifier::Ctrl => "Ctrl",
            Modifier::Alt => "Alt",
            Modifier::Shift => "Shift",
            Modifier::Super => "Super",
        }
    }

    /// The name of its left key in XKB.
    pub fn keysym(self) -> &'static str {
        match self {
            Modifier::Ctrl => "Control_L",
            Modifier::Alt => "Alt_L",
            Modifier::Shift => "Shift_L",
            Modifier::Super => "Super_L",
        }
    }

    /// Reads a list such as the `held` of a click.
    pub fn list(names: &[String]) -> Result<Vec<Modifier>, String> {
        let mut found = Vec::new();
        for name in names {
            let modifier = modifier(name).ok_or_else(|| {
                format!("\"{name}\" can't be held during this step. Use Ctrl, Alt, Shift or Super.")
            })?;
            if found.contains(&modifier) {
                return Err(format!("{} is in the list twice.", modifier.as_str()));
            }
            found.push(modifier);
        }
        found.sort();
        Ok(found)
    }
}

fn modifier(name: &str) -> Option<Modifier> {
    if name.eq_ignore_ascii_case("control") {
        return Some(Modifier::Ctrl);
    }
    Modifier::ALL
        .into_iter()
        .find(|m| m.as_str().eq_ignore_ascii_case(name))
}

/// Keys pressed together. Without a `key`, the modifiers are tapped.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(into = "String", try_from = "String")]
pub struct Chord {
    /// Always in the order Ctrl, Alt, Shift, Super.
    pub held: Vec<Modifier>,
    /// The key's name in XKB. Letters are capitals: `B`, `Return`, `Page_Up`, `plus`.
    pub key: Option<String>,
}

/// Every key with a name of its own, as XKB spells it, and what else people call it.
pub const KEYS: &[(&str, &[&str])] = &[
    ("Return", &["Enter"]),
    ("Escape", &["Esc"]),
    ("Tab", &[]),
    ("space", &[]),
    ("BackSpace", &[]),
    ("Delete", &["Del"]),
    ("Insert", &["Ins"]),
    ("Home", &[]),
    ("End", &[]),
    ("Page_Up", &["PageUp", "Prior"]),
    ("Page_Down", &["PageDown", "Next"]),
    ("Left", &[]),
    ("Right", &[]),
    ("Up", &[]),
    ("Down", &[]),
    ("Menu", &[]),
    ("Print", &[]),
    ("Pause", &[]),
    ("Caps_Lock", &["CapsLock"]),
    ("Num_Lock", &["NumLock"]),
    ("F1", &[]),
    ("F2", &[]),
    ("F3", &[]),
    ("F4", &[]),
    ("F5", &[]),
    ("F6", &[]),
    ("F7", &[]),
    ("F8", &[]),
    ("F9", &[]),
    ("F10", &[]),
    ("F11", &[]),
    ("F12", &[]),
    ("XF86AudioRaiseVolume", &["VolumeUp"]),
    ("XF86AudioLowerVolume", &["VolumeDown"]),
    ("XF86AudioMute", &["Mute"]),
    ("XF86AudioMicMute", &["MicMute"]),
    ("XF86AudioPlay", &["Play"]),
    ("XF86AudioNext", &[]),
    ("XF86AudioPrev", &[]),
    ("XF86MonBrightnessUp", &["BrightnessUp"]),
    ("XF86MonBrightnessDown", &["BrightnessDown"]),
    ("XF86KbdLightOnOff", &["KeyboardLight"]),
    ("XF86WLAN", &[]),
    ("XF86PowerOff", &["PowerButton"]),
    ("XF86Sleep", &["MoonKey"]),
    ("XF86Bluetooth", &[]),
    ("XF86RFKill", &[]),
    ("XF86Display", &[]),
    // The gear, the magnifier, the row of windows, the tiles and the folder.
    ("XF86Tools", &[]),
    ("XF86Search", &[]),
    ("XF86LaunchA", &["AllWindows"]),
    ("XF86LaunchB", &["AllApps"]),
    ("XF86Explorer", &[]),
    ("XF86Calculator", &[]),
    ("XF86WWW", &[]),
    ("XF86Mail", &[]),
    ("XF86Back", &[]),
    ("XF86Forward", &[]),
    ("XF86Reload", &[]),
    ("XF86Copy", &[]),
    ("XF86Paste", &[]),
];

/// Signs and what XKB calls them.
const SIGNS: &[(char, &str)] = &[
    ('+', "plus"),
    ('-', "minus"),
    ('=', "equal"),
    (',', "comma"),
    ('.', "period"),
    ('/', "slash"),
    ('\\', "backslash"),
    (';', "semicolon"),
    ('\'', "apostrophe"),
    ('`', "grave"),
    ('[', "bracketleft"),
    (']', "bracketright"),
    ('!', "exclam"),
    ('?', "question"),
    (':', "colon"),
    ('"', "quotedbl"),
    ('#', "numbersign"),
    ('$', "dollar"),
    ('%', "percent"),
    ('&', "ampersand"),
    ('*', "asterisk"),
    ('(', "parenleft"),
    (')', "parenright"),
    ('_', "underscore"),
    ('<', "less"),
    ('>', "greater"),
    ('@', "at"),
    ('~', "asciitilde"),
    ('^', "asciicircum"),
    ('|', "bar"),
    ('{', "braceleft"),
    ('}', "braceright"),
];

impl Chord {
    /// The key's name for `keysym_from_name`. `None` for a tap of modifiers alone.
    pub fn keysym(&self) -> Option<String> {
        let key = self.key.as_deref()?;
        let mut chars = key.chars();
        match (chars.next(), chars.next()) {
            (Some(letter), None) if letter.is_ascii() => {
                Some(letter.to_ascii_lowercase().to_string())
            }
            // Every other character has a keysym made of its number.
            (Some(letter), None) => {
                let lower = letter.to_lowercase().next().unwrap_or(letter);
                Some(format!("U{:04X}", u32::from(lower)))
            }
            _ => Some(key.to_owned()),
        }
    }
}

impl FromStr for Chord {
    type Err = String;

    fn from_str(text: &str) -> Result<Chord, String> {
        let text = text.trim();
        if text.is_empty() {
            return Err("Name the keys to press, such as \"Super+B\".".into());
        }
        // The plus sign is a key too: `Ctrl++`.
        let (names, plus) = match text {
            "+" => ("", true),
            _ => match text.strip_suffix("++") {
                Some(rest) => (rest, true),
                None => (text, false),
            },
        };
        let mut held = Vec::new();
        let mut key = plus.then(|| "plus".to_owned());
        for name in names.split('+').map(str::trim) {
            if name.is_empty() {
                if names.is_empty() {
                    continue;
                }
                return Err(format!("\"{text}\" has a + without a key next to it."));
            }
            if let Some(modifier) = modifier(name) {
                if key.is_some() && !plus {
                    return Err(format!(
                        "In \"{text}\", {} has to come before the key.",
                        modifier.as_str()
                    ));
                }
                if held.contains(&modifier) {
                    return Err(format!("\"{text}\" names {} twice.", modifier.as_str()));
                }
                held.push(modifier);
                continue;
            }
            if key.is_some() {
                return Err(format!(
                    "\"{text}\" names two keys. Press them in two steps."
                ));
            }
            key = Some(key_name(name)?);
        }
        held.sort();
        Ok(Chord { held, key })
    }
}

fn key_name(name: &str) -> Result<String, String> {
    let mut chars = name.chars();
    if let (Some(only), None) = (chars.next(), chars.next())
        && !only.is_control()
    {
        if let Some((_, sign)) = SIGNS.iter().find(|(c, _)| *c == only) {
            return Ok((*sign).to_owned());
        }
        // "ß" has no capital of one letter and stays as it is.
        let mut capital = only.to_uppercase();
        return Ok(match (capital.next(), capital.next()) {
            (Some(c), None) => c,
            _ => only,
        }
        .into());
    }
    let same = |known: &str| known.eq_ignore_ascii_case(name);
    KEYS.iter()
        .find(|(known, others)| same(known) || others.iter().any(|other| same(other)))
        .map(|(known, _)| *known)
        .or_else(|| SIGNS.iter().map(|(_, sign)| *sign).find(|sign| same(sign)))
        .map(str::to_owned)
        .ok_or_else(|| {
            let known = KEYS
                .iter()
                .map(|(known, _)| *known)
                .chain(Modifier::ALL.map(Modifier::as_str));
            format!("There is no key \"{name}\".{}", did_you_mean(name, known))
        })
}

impl fmt::Display for Chord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let names = self
            .held
            .iter()
            .map(|m| m.as_str())
            .chain(self.key.as_deref());
        for (i, name) in names.enumerate() {
            if i > 0 {
                f.write_str("+")?;
            }
            f.write_str(name)?;
        }
        Ok(())
    }
}

impl From<Chord> for String {
    fn from(chord: Chord) -> String {
        chord.to_string()
    }
}

impl TryFrom<String> for Chord {
    type Error = String;

    fn try_from(text: String) -> Result<Chord, String> {
        text.parse()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chord(text: &str) -> Chord {
        text.parse().unwrap_or_else(|e| panic!("{text}: {e}"))
    }

    #[test]
    fn one_way_to_write_every_chord() {
        for (given, canonical) in [
            ("Super+B", "Super+B"),
            ("super+b", "Super+B"),
            ("Shift+Ctrl+left", "Ctrl+Shift+Left"),
            ("Super", "Super"),
            ("Control+Alt+Enter", "Ctrl+Alt+Return"),
            ("esc", "Escape"),
            ("PageUp", "Page_Up"),
            ("capslock", "Caps_Lock"),
            ("Ctrl++", "Ctrl+plus"),
            ("+", "plus"),
            ("Ctrl + -", "Ctrl+minus"),
            ("Ctrl+Comma", "Ctrl+comma"),
            ("Alt+F4", "Alt+F4"),
            ("Super+ß", "Super+ß"),
        ] {
            assert_eq!(chord(given).to_string(), canonical, "{given}");
        }
        assert_eq!(chord("Super").key, None);
    }

    #[test]
    fn a_chord_survives_being_written_down() {
        for text in ["Ctrl++", "Super", "Ctrl+Alt+Shift+Super+Esc", "ä", "+"] {
            let once = chord(text);
            assert_eq!(chord(&once.to_string()), once, "{text}");
        }
    }

    #[test]
    fn keysyms_have_xkb_names() {
        for (given, keysym) in [
            ("Super+B", "b"),
            ("Esc", "Escape"),
            ("Ctrl++", "plus"),
            ("PageDown", "Page_Down"),
            ("7", "7"),
            ("я", "U044F"),
        ] {
            assert_eq!(chord(given).keysym().as_deref(), Some(keysym), "{given}");
        }
        assert_eq!(chord("Super").keysym(), None);
    }

    #[test]
    fn mistakes_are_explained() {
        for (given, says) in [
            ("", "Name the keys"),
            ("Super+Retrun", "Did you mean \"Return\"?"),
            ("Ctrl+Ctrl+B", "names Ctrl twice"),
            ("A+B", "two keys"),
            ("B+Ctrl", "has to come before the key"),
            ("Ctrl+", "a + without a key"),
            ("+B", "a + without a key"),
            ("\u{7}", "There is no key"),
        ] {
            let error = given.parse::<Chord>().expect_err(given);
            assert!(error.contains(says), "{given}: {error}");
        }
    }

    #[test]
    fn held_keys_are_modifiers() {
        let list = |names: &[&str]| {
            Modifier::list(&names.iter().map(|n| (*n).to_owned()).collect::<Vec<_>>())
        };
        assert_eq!(
            list(&["Shift", "Ctrl"]),
            Ok(vec![Modifier::Ctrl, Modifier::Shift])
        );
        assert!(list(&["B"]).is_err());
        assert!(list(&["Ctrl", "Control"]).is_err());
    }
}
