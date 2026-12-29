//! What people call a program.

use std::path::Path;

/// One program with many names, which looks at the name that it was started with.
const MANY: &[&str] = &[
    "coreutils",
    "busybox",
    "toybox",
    "uutils",
    "uutils-coreutils",
];

/// The name to show and to keep answers for. `real` is the file with all links followed, `called` the path that the caller has used.
pub fn shown(real: &Path, called: &Path) -> String {
    let base = |path: &Path| match path.file_name() {
        Some(name) => name.to_string_lossy().into_owned(),
        None => String::new(),
    };
    let name = base(real);
    // A link that came along with the program is honest. One that the app has made itself could have any name.
    let link = base(called);
    if MANY.contains(&unwrapped(&name)) && real.with_file_name(&link).exists() {
        return clean(&link);
    }
    clean(unwrapped(&name))
}

/// Nix calls the program behind a wrapper `.gimp-3.0-wrapped`, and `..gimp-3.0-wrapped-wrapped` if there are two.
pub fn unwrapped(name: &str) -> &str {
    let mut name = name;
    while let Some(inner) = name
        .trim_end_matches('_')
        .strip_suffix("-wrapped")
        .and_then(|name| name.strip_prefix('.'))
        .filter(|name| !name.is_empty())
    {
        name = inner;
    }
    name
}

/// For a question and a list: one line, and not too long.
pub fn clean(text: &str) -> String {
    short(text, 120)
}

/// Without line breaks and other control characters, and without those that turn the direction of a text around: an app chooses these
/// names, and the owner has to be able to trust what the question looks like.
pub fn short(text: &str, most: usize) -> String {
    let turns = |c: char| matches!(c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}');
    let mut short: String = text
        .chars()
        .map(|c| match c {
            _ if c.is_control() || turns(c) => '\u{fffd}',
            _ => c,
        })
        .take(most + 1)
        .collect();
    if short.chars().count() > most {
        short.truncate(short.char_indices().nth(most - 1).map_or(0, |(at, _)| at));
        short.push('\u{2026}');
    }
    short
}

/// The whole command, as somebody would type it.
pub fn command<S: AsRef<str>>(parts: &[S]) -> String {
    let plain = |c: char| c.is_alphanumeric() || "-_./:=,+@%^~".contains(c);
    let mut line = String::new();
    for part in parts {
        let part = part.as_ref();
        if !line.is_empty() {
            line.push(' ');
        }
        if !part.is_empty() && part.chars().all(plain) {
            line.push_str(part);
        } else {
            line.push('\'');
            line.push_str(&part.replace('\'', "'\\''"));
            line.push('\'');
        }
    }
    short(&line, 2000)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrappers_of_nix_have_the_name_that_people_know() {
        let shown = |real: &str| super::shown(Path::new(real), Path::new("/x/other"));
        assert_eq!(shown("/nix/store/x-gimp/bin/.gimp-3.0-wrapped"), "gimp-3.0");
        assert_eq!(shown("/nix/store/x/bin/..a-wrapped-wrapped"), "a");
        assert_eq!(shown("/nix/store/x/bin/.a-wrapped_"), "a");
        assert_eq!(shown("/nix/store/x/bin/ffmpeg"), "ffmpeg");
        assert_eq!(shown("/home/me/.-wrapped"), ".-wrapped");
        assert_eq!(shown("/home/me/a-wrapped"), "a-wrapped");
    }

    #[test]
    fn a_program_with_many_names_shows_the_one_that_came_along() {
        let folder = tempfile::tempdir().unwrap();
        let real = folder.path().join("coreutils");
        std::fs::write(&real, "").unwrap();
        std::os::unix::fs::symlink("coreutils", folder.path().join("ls")).unwrap();
        assert_eq!(shown(&real, &folder.path().join("ls")), "ls");
        assert_eq!(shown(&real, Path::new("/home/me/harmless")), "coreutils");
    }

    #[test]
    fn a_name_cannot_change_how_a_question_looks() {
        assert_eq!(clean("a\nb\u{202e}c"), "a\u{fffd}b\u{fffd}c");
        assert_eq!(clean(&"x".repeat(500)).chars().count(), 120);
        assert_eq!(
            command(&["ffmpeg", "-i", "my film.mp4", "it's", ""]),
            r"ffmpeg -i 'my film.mp4' 'it'\''s' ''"
        );
    }
}
