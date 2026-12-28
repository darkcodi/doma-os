//! Where no window of Doma can open: on a desktop with X11. This says so with what is there.

use std::process::{Command, ExitCode, Stdio};

/// How to use a USB drive instead.
pub const USB_PAGE: &str = concat!(
    "https://github.com/darkcodi/doma-os/blob/v",
    env!("CARGO_PKG_VERSION"),
    "/docs/INSTALLER.md"
);

pub fn words() -> String {
    format!(
        "Try Doma needs Wayland, and this desktop runs without it.\n\nSign out. Where you type your password, look for a menu with other sessions, choose one with Wayland in its name, and open Try Doma again.\n\nIf there is none, Doma can start from a USB drive: {USB_PAGE}"
    )
}

/// Whether there is a desktop to open a window on.
pub fn is_wayland(set: impl Fn(&str) -> bool) -> bool {
    set("WAYLAND_DISPLAY") || set("WAYLAND_SOCKET")
}

/// The first of these that is there shows the words.
fn dialogs(words: &str) -> [Vec<String>; 4] {
    let words = words.to_owned();
    let line = |parts: &[&str]| {
        parts
            .iter()
            .map(|part| part.to_string())
            .collect::<Vec<_>>()
    };
    let with = |mut all: Vec<String>, last: String| {
        all.push(last);
        all
    };
    [
        with(
            line(&[
                "zenity",
                "--info",
                "--no-markup",
                "--width=420",
                "--title=Try Doma",
            ]),
            format!("--text={words}"),
        ),
        with(
            line(&["kdialog", "--title", "Try Doma", "--msgbox"]),
            words.clone(),
        ),
        with(
            line(&["notify-send", "--expire-time=0", "Try Doma"]),
            words.clone(),
        ),
        with(line(&["xmessage", "-center"]), words),
    ]
}

pub fn say() -> ExitCode {
    let words = words();
    eprintln!("{words}");
    for dialog in dialogs(&words) {
        let mut program = Command::new(&dialog[0]);
        program
            .args(&dialog[1..])
            .stdin(Stdio::null())
            .stderr(Stdio::null());
        if program.status().is_ok() {
            break;
        }
    }
    ExitCode::from(9)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_desktop_without_wayland_gets_words() {
        assert!(!is_wayland(|name| name == "DISPLAY"));
        assert!(is_wayland(|name| name == "WAYLAND_DISPLAY"));
        let words = words();
        assert!(words.contains("choose one with Wayland") && words.contains("USB drive"));
        for dialog in dialogs(&words) {
            assert!(dialog.last().is_some_and(|last| last.ends_with(&words)));
        }
    }
}
