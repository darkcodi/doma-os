//! The services of systemd, for Services (`apps/services`) and for the helper that starts and stops them.
//!
//! | File | What it does |
//! | --- | --- |
//! | [`table`] | Plain names and sentences for what a Doma computer usually has, from `services.toml` |
//! | [`systemd`] | What is there right now, over the D-Bus interface of systemd. It follows its signals and never looks by itself |
//! | [`act`] | Starts, stops or restarts one service, and says how that ended |
//! | [`memory`] | How much a service has, from its group in `/sys/fs/cgroup` |
//! | [`fake`] | A made-up systemd, with the feature `fake` |

pub mod act;
#[cfg(feature = "fake")]
pub mod fake;
pub mod memory;
pub mod systemd;
pub mod table;

/// Whether this can be the name of a service, without `.service`: only what systemd allows, and nothing that names another
/// kind of unit, two of them, an option or a path.
pub fn is_name(name: &str) -> bool {
    let allowed = |byte: u8| byte.is_ascii_alphanumeric() || b":-_.\\@".contains(&byte);
    !name.is_empty()
        && name.len() <= 200
        && !name.starts_with(['-', '.', '@'])
        // A template is no service. One made from it is.
        && !name.ends_with('@')
        && !KINDS.iter().any(|kind| name.ends_with(kind))
        && name.bytes().all(allowed)
}

/// The kinds of units that systemd has.
const KINDS: [&str; 11] = [
    ".service",
    ".socket",
    ".target",
    ".mount",
    ".automount",
    ".timer",
    ".path",
    ".slice",
    ".scope",
    ".device",
    ".swap",
];

/// Text from a unit file, for one line on the screen: without what could change the line or lie about its direction.
pub fn plain(text: &str) -> String {
    let is_odd = |c: char| {
        c.is_control()
            || matches!(c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}')
    };
    let clean: String = text
        .chars()
        .map(|c| if is_odd(c) { ' ' } else { c })
        .take(400)
        .collect();
    let words: Vec<&str> = clean.split_whitespace().collect();
    let words = words.join(" ");
    match words.char_indices().nth(160) {
        Some((at, _)) => format!("{}...", words[..at].trim_end()),
        None => words,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_one_service_and_nothing_else() {
        for good in [
            "docker",
            "getty@tty1",
            "systemd-fsck@dev-disk-by\\x2duuid",
            "dbus-:1.2-org.x@0",
            "NetworkManager",
        ] {
            assert!(is_name(good), "{good}");
        }
        for bad in [
            "",
            "../x",
            "a.service b",
            "a.service",
            "-.mount",
            "--root=x",
            "a b",
            "a\nb",
            "a/b",
            "*",
            "a?",
            "x@",
            "@x",
            ".x",
            "graphical.target",
            "ä",
            "a;b",
            &"a".repeat(201),
        ] {
            assert!(!is_name(bad), "{bad}");
        }
    }

    #[test]
    fn text_of_others_stays_on_its_line() {
        assert_eq!(
            plain("  Runs\n\tthings\u{202e} \u{7}now "),
            "Runs things now"
        );
        assert_eq!(plain(&"x".repeat(5000)).chars().count(), 163);
        assert_eq!(plain("\u{202e}\n"), "");
    }
}
