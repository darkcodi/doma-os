//! Keys with a picture on them, such as the magnifier. The profile has their names in xkb, which say little to a person.

/// What the profile calls a key, what is on it, and what it does if nobody has changed that, for the middle of a sentence. The
/// session manager and the compositor do it (`setup.rs` and `seat/shortcuts.rs`). Keys that only apps know have no words.
const PICTURES: &[(&str, &str, &str)] = &[
    ("XF86AudioRaiseVolume", "Louder", "makes the sound louder"),
    ("XF86AudioLowerVolume", "Quieter", "makes the sound quieter"),
    ("XF86AudioMute", "Mute", "turns the sound off and on"),
    (
        "XF86AudioMicMute",
        "Microphone",
        "turns the microphone off and on",
    ),
    ("XF86AudioPlay", "Play", "starts and stops what plays"),
    ("XF86AudioPause", "Pause", "stops what plays for a while"),
    ("XF86AudioStop", "Stop", "stops what plays"),
    ("XF86AudioNext", "Next", "goes to the next title"),
    ("XF86AudioPrev", "Previous", "goes to the title before"),
    ("XF86AudioForward", "Fast forward", "goes on a few seconds"),
    ("XF86AudioRewind", "Rewind", "goes back a few seconds"),
    ("XF86AudioMedia", "Music", "opens the music player"),
    (
        "XF86MonBrightnessUp",
        "Brighter",
        "makes the screen brighter",
    ),
    ("XF86MonBrightnessDown", "Darker", "makes the screen darker"),
    (
        "XF86BrightnessMax",
        "Brightest",
        "makes the screen as bright as it gets",
    ),
    (
        "XF86BrightnessMin",
        "Darkest",
        "makes the screen as dark as it gets",
    ),
    (
        "XF86KbdBrightnessUp",
        "Keyboard brighter",
        "makes the keyboard brighter",
    ),
    (
        "XF86KbdBrightnessDown",
        "Keyboard darker",
        "makes the keyboard darker",
    ),
    (
        "XF86KbdLightOnOff",
        "Keyboard light",
        "changes the light of the keyboard",
    ),
    (
        "XF86TouchpadToggle",
        "Touchpad",
        "turns the touchpad off and on",
    ),
    ("XF86TouchpadOn", "Touchpad on", "turns the touchpad on"),
    ("XF86TouchpadOff", "Touchpad off", "turns the touchpad off"),
    ("XF86WLAN", "Wi-Fi", "turns Wi-Fi off and on"),
    ("XF86Bluetooth", "Bluetooth", "turns Bluetooth off and on"),
    (
        "XF86RFKill",
        "Airplane",
        "turns Wi-Fi and Bluetooth off and on",
    ),
    (
        "XF86Display",
        "Display",
        "changes what a second display shows",
    ),
    ("XF86DisplayToggle", "Display", "opens Display Properties"),
    ("XF86Keyboard", "Keyboard", "opens the page Shortcuts"),
    ("XF86Search", "Search", "opens Search"),
    ("XF86Assistant", "Assistant", "opens Search"),
    ("XF86Tools", "Settings", "opens Control Panel"),
    ("XF86ControlPanel", "Control panel", "opens Control Panel"),
    ("XF86Explorer", "Folder", "opens Explorer"),
    ("XF86MyComputer", "Computer", "opens Explorer"),
    ("XF86Documents", "Documents", "opens Explorer"),
    ("XF86Calculator", "Calculator", "opens the calculator"),
    ("XF86WWW", "Web", "opens the browser"),
    ("XF86Mail", "Mail", "opens the mail app"),
    ("XF86Calendar", "Calendar", "opens the calendar"),
    ("XF86LaunchA", "All windows", "shows all windows"),
    ("XF86AppSelect", "All windows", "shows all windows"),
    ("XF86TaskPane", "Next window", "goes to the next window"),
    ("XF86LaunchB", "All apps", "opens the Start menu"),
    (
        "XF86NotificationCenter",
        "Notifications",
        "opens the notifications that you missed",
    ),
    (
        "XF86SelectiveScreenshot",
        "Picture of the screen",
        "takes a picture of the screen",
    ),
    ("XF86ScreenSaver", "Lock", "locks the screen"),
    ("XF86Screensaver", "Lock", "locks the screen"),
    ("XF86Close", "Close", "closes the window"),
    ("XF86Eject", "Eject", "takes the disc out"),
    ("XF86PowerOff", "Power", "asks what the computer should do"),
    ("XF86Sleep", "Sleep", "puts the computer to sleep"),
    ("XF86HomePage", "Home", ""),
    ("XF86Favorites", "Star", ""),
    ("XF86WebCam", "Camera", ""),
    ("XF86EmojiPicker", "Emoji", ""),
];

/// `Super+XF86Search` as `Super+Search key`. Keys that say themselves what they are called stay as they are.
pub fn written(keys: &str) -> String {
    let (held, key) = match keys.rsplit_once('+') {
        Some((held, key)) => (format!("{held}+"), key),
        None => (String::new(), keys),
    };
    let known = PICTURES.iter().find(|(name, ..)| *name == key);
    match (known, key.strip_prefix("XF86")) {
        (Some((_, name, _)), _) => format!("{held}{name} key"),
        (None, Some(name)) => format!("{held}{} key", apart(name)),
        (None, None) => keys.into(),
    }
}

/// What the key does as long as nobody has changed that.
pub fn does(keys: &str) -> Option<&'static str> {
    let known = PICTURES.iter().find(|(name, ..)| *name == keys);
    known
        .map(|(.., does)| *does)
        .filter(|does| !does.is_empty())
}

/// `Launch1` as `Launch 1`.
fn apart(name: &str) -> String {
    let mut words = String::new();
    let mut before = ' ';
    for letter in name.chars() {
        let begins = letter.is_uppercase() && before.is_lowercase()
            || letter.is_ascii_digit() && !before.is_ascii_digit();
        if begins && !words.is_empty() {
            words.push(' ');
        }
        words.push(if words.is_empty() {
            letter
        } else {
            letter.to_ascii_lowercase()
        });
        before = letter;
    }
    words
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn people_read_what_is_on_a_key() {
        for (keys, name) in [
            ("XF86Search", "Search key"),
            ("Super+XF86AudioMute", "Super+Mute key"),
            ("XF86Launch1", "Launch 1 key"),
            ("XF86GraphicsEditor", "Graphics editor key"),
            ("Super+B", "Super+B"),
            ("Print", "Print"),
        ] {
            assert_eq!(written(keys), name);
        }
        assert_eq!(does("XF86Search"), Some("opens Search"));
        assert_eq!(does("XF86HomePage"), None);
    }

    /// Whatever does something has a name for people, and says so before somebody replaces it.
    #[test]
    fn every_key_that_does_something_is_known_here() {
        for table in [
            include_str!("../../../../../services/session-manager/src/setup.rs"),
            include_str!("../../../../../compositor/src/seat/shortcuts.rs"),
        ] {
            let table = table.split("#[cfg(test)]").next().unwrap_or_default();
            let quoted = table.split('"').filter(|part| part.starts_with("XF86"));
            let named = table.split("plain(KEY_").skip(1);
            let named = named.filter_map(|part| part.split(')').next());
            for key in quoted.chain(named) {
                assert!(does(key).is_some(), "{key}");
            }
        }
    }
}
