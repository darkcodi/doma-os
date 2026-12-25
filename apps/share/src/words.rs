//! Sizes, places and names, as people write them.

/// `3 KB`, `3.4 MB`, `48 MB`, `1.2 GB`.
pub fn size(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["KB", "MB", "GB", "TB"];
    if bytes == 0 {
        return "Empty".into();
    }
    let mut value = bytes as f64 / 1000.0;
    let mut unit = 0;
    // What would be shown as 1000 is one of the next.
    while value >= 999.5 && unit + 1 < UNITS.len() {
        value /= 1000.0;
        unit += 1;
    }
    if unit > 0 && value < 9.95 {
        let text = format!("{value:.1}");
        return format!("{} {}", text.trim_end_matches(".0"), UNITS[unit]);
    }
    format!("{} {}", value.round().max(1.0), UNITS[unit])
}

/// `1 file`, `312 files`.
pub fn count(n: usize, one: &str, many: &str) -> String {
    if n == 1 {
        format!("1 {one}")
    } else {
        format!("{n} {many}")
    }
}

/// `a`, `a and b`, `a, b and c`.
pub fn and(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [one] => one.clone(),
        [start @ .., end] => format!("{} and {end}", start.join(", ")),
    }
}

/// Like [`and`], with a number for what doesn't fit: `a, b and 7 more`.
pub fn and_more(items: &[String], show: usize) -> String {
    if items.len() <= show {
        return and(items);
    }
    let mut some: Vec<String> = items[..show].to_vec();
    some.push(format!("{} more", items.len() - show));
    and(&some)
}

/// The last part of a path: `trailer.mp4`.
pub fn last(path: &str) -> &str {
    let path = path.trim_end_matches('/');
    path.rsplit('/').next().unwrap_or(path)
}

/// The folder of something, without the `~/` that everything has: `Projects/film`. `Home` for the home folder itself.
pub fn folder_of(path: &str) -> String {
    match path.trim_end_matches('/').rsplit_once('/') {
        Some(("~", _)) | None => "Home".into(),
        Some((folder, _)) => folder.strip_prefix("~/").unwrap_or(folder).into(),
    }
}

/// `~/Documents` is `Documents`.
pub fn place(path: &str) -> &str {
    match path.trim_end_matches('/') {
        "~" => "Home",
        path => path.strip_prefix("~/").unwrap_or(path),
    }
}

/// Text that somebody else wrote. What can't be seen, or turns the direction of the text, shows as `�`, so that a name
/// can't pretend to be something else.
pub fn plain(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            c if c.is_control() => '\u{fffd}',
            '\u{200b}'..='\u{200f}'
            | '\u{2028}'..='\u{202e}'
            | '\u{2060}'..='\u{206f}'
            | '\u{feff}' => '\u{fffd}',
            c => c,
        })
        .collect()
}

/// A name for a file or folder, made from any text: `Animation studio` is `animation-studio`.
pub fn file_name(text: &str) -> String {
    let mut name = String::new();
    for c in text.chars() {
        if c.is_alphanumeric() {
            name.extend(c.to_lowercase());
        } else if !name.is_empty() && !name.ends_with('-') {
            name.push('-');
        }
        if name.len() >= 60 {
            break;
        }
    }
    let name = name.trim_end_matches('-');
    if name.is_empty() {
        "desktop".into()
    } else {
        name.into()
    }
}

/// The first name like this one that isn't taken: `my-desktop.doma`, then `my-desktop-2.doma`.
pub fn free_name(name: &str, taken: impl Fn(&str) -> bool) -> String {
    if !taken(name) {
        return name.into();
    }
    // The ending stays, because it says what the file is.
    let (start, ending) = match name.rsplit_once('.') {
        Some((start, ending)) if !start.is_empty() => (start, format!(".{ending}")),
        _ => (name, String::new()),
    };
    (2..)
        .map(|n| format!("{start}-{n}{ending}"))
        .find(|name| !taken(name))
        .unwrap_or_else(|| name.into())
}

/// `Super+Return` is `Super + Return`.
pub fn keys(keys: &str) -> String {
    let (start, plus) = match keys.strip_suffix("++") {
        Some(start) => (start, true),
        None => (keys, false),
    };
    let mut parts: Vec<&str> = start.split('+').collect();
    if plus {
        parts.push("+");
    }
    plain(&parts.join(" + "))
}

/// An address without what every address has: `codeberg.org/studio/my-desktop`.
pub fn address(address: &str) -> String {
    let short = plain(address.trim());
    let short = short
        .strip_prefix("https://")
        .or_else(|| short.strip_prefix("ssh://"))
        .unwrap_or(&short);
    // `git@codeberg.org:studio/my-desktop.git` names the same place.
    let short = match short.split_once('@') {
        Some((user, rest)) if !user.contains('/') => rest.replacen(':', "/", 1),
        _ => short.into(),
    };
    short
        .trim_end_matches('/')
        .trim_end_matches(".git")
        .to_string()
}

/// The first digits of a commit, as Git shows them.
pub fn short_revision(revision: &str) -> &str {
    // A bundle or file has the hash of its content, and every one of those begins the same way.
    let revision = revision.strip_prefix("sha256-").unwrap_or(revision);
    revision.get(..7).unwrap_or(revision)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_revision_is_as_short_as_git_shows_it() {
        assert_eq!(short_revision("4c1d9e2f00"), "4c1d9e2");
        assert_eq!(short_revision("sha256-0a1b2c3d4e"), "0a1b2c3");
        assert_eq!(short_revision("one"), "one");
    }

    #[test]
    fn sizes_read_like_in_the_mock() {
        for (bytes, text) in [
            (0, "Empty"),
            (1, "1 KB"),
            (2_960, "3 KB"),
            (640_000, "640 KB"),
            (999_700, "1 MB"),
            (3_400_000, "3.4 MB"),
            (5_000_000, "5 MB"),
            (9_960_000, "10 MB"),
            (48_100_000, "48 MB"),
            (134_000_000, "134 MB"),
            (4_100_000_000, "4.1 GB"),
            (32_015_679_488, "32 GB"),
        ] {
            assert_eq!(size(bytes), text);
        }
    }

    #[test]
    fn places_leave_out_the_home_folder() {
        assert_eq!(folder_of("~/Projects/film/trailer.mp4"), "Projects/film");
        assert_eq!(folder_of("~/notes.txt"), "Home");
        assert_eq!(folder_of("assets/harbor.jpg"), "assets");
        assert_eq!(last("~/Projects/"), "Projects");
        assert_eq!(place("~/Documents"), "Documents");
        assert_eq!(place("~/"), "Home");
    }

    #[test]
    fn addresses_are_short() {
        for (long, short) in [
            (
                "https://codeberg.org/studio/my-desktop.git",
                "codeberg.org/studio/my-desktop",
            ),
            (
                "git@codeberg.org:studio/my-desktop.git",
                "codeberg.org/studio/my-desktop",
            ),
            ("ssh://git@example.org/me/doma", "example.org/me/doma"),
            ("https://example.org/a@b/c", "example.org/a@b/c"),
        ] {
            assert_eq!(address(long), short);
        }
    }

    #[test]
    fn lists_end_with_and() {
        let names = |n: usize| -> Vec<String> { (1..=n).map(|i| format!("{i}")).collect() };
        assert_eq!(and(&names(1)), "1");
        assert_eq!(and(&names(3)), "1, 2 and 3");
        assert_eq!(and_more(&names(3), 3), "1, 2 and 3");
        assert_eq!(and_more(&names(9), 2), "1, 2 and 7 more");
    }

    #[test]
    fn hidden_characters_are_shown() {
        assert_eq!(
            plain("cat \u{202e}txt.exe\n"),
            "cat \u{fffd}txt.exe\u{fffd}"
        );
        assert_eq!(plain("Mira’s Büro"), "Mira’s Büro");
    }

    #[test]
    fn names_for_files_are_harmless() {
        assert_eq!(file_name("Animation studio"), "animation-studio");
        assert_eq!(file_name("../../etc"), "etc");
        assert_eq!(file_name("Büro 2"), "büro-2");
        assert_eq!(file_name("…"), "desktop");
        assert!(file_name(&"a".repeat(500)).len() <= 64);
    }

    #[test]
    fn a_taken_name_gets_a_number() {
        let taken = |name: &str| ["a.doma", "a-2.doma", "studio"].contains(&name);
        assert_eq!(free_name("a.doma", taken), "a-3.doma");
        assert_eq!(free_name("studio", taken), "studio-2");
        assert_eq!(free_name("b.doma", taken), "b.doma");
    }

    #[test]
    fn keys_have_room() {
        assert_eq!(keys("Ctrl+Super+B"), "Ctrl + Super + B");
        assert_eq!(keys("Super++"), "Super + +");
    }
}
