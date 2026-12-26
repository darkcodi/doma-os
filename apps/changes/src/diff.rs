//! A unified diff, before it is shown.

use crate::words::{plain, short};

/// Lines longer than this are cut. Nobody reads them, and laying them out would take long.
const LONGEST: usize = 2000;

/// The same diff without what nobody can read: the lines of encrypted files, the numbers that only programs need, and
/// names in Git's own spelling. Anything that isn't a diff gives nothing.
pub fn readable(diff: &str) -> String {
    let mut shown = String::new();
    let mut add = |line: &str| {
        shown += line;
        shown.push('\n');
    };
    // How many lines the present part still has on both sides. Only these numbers tell a removed line that begins with
    // `-- ` from the header of the next file.
    let (mut old, mut new) = (0_usize, 0_usize);
    let mut file = None;
    for line in diff.lines() {
        if (old, new) == (0, 0)
            && let Some(names) = line.strip_prefix("diff --git ")
        {
            let name = name_in(names);
            let secret = is_secret(&name);
            add(&format!(
                "diff --git a/{name} b/{name}{}",
                if secret { "   (encrypted)" } else { "" }
            ));
            file = Some(secret);
            continue;
        }
        let Some(secret) = file else {
            continue;
        };
        if (old, new) != (0, 0) {
            // `\ No newline at end of file` counts on neither side.
            if !line.starts_with(['+', '\\']) {
                old = old.saturating_sub(1);
            }
            if !line.starts_with(['-', '\\']) {
                new = new.saturating_sub(1);
            }
            if !secret {
                add(&short(line, LONGEST));
            }
        } else if let Some(part) = line.strip_prefix("@@ -") {
            (old, new) = numbers(part);
            if !secret {
                add(line);
            }
        } else if ["new file", "deleted file", "Binary files"]
            .iter()
            .any(|start| line.starts_with(start))
        {
            add(line);
        }
    }
    shown
}

/// The names of the files in it.
pub fn names(diff: &str) -> Vec<&str> {
    let files = diff
        .lines()
        .filter_map(|line| line.strip_prefix("diff --git "));
    files
        .filter_map(|names| names.split_once(" b/").map(|(_, name)| name))
        .collect()
}

/// `secrets/wifi.age`, or the same for a single computer. Its lines change completely each time and say nothing.
fn is_secret(name: &str) -> bool {
    let own = name
        .strip_prefix("hosts/")
        .and_then(|name| name.split_once('/'));
    let name = own.map_or(name, |(_, name)| name);
    name.starts_with("secrets/") && name.ends_with(".age")
}

/// `12,3 +14,5 @@` has 3 old and 5 new lines. A missing number is a 1.
fn numbers(part: &str) -> (usize, usize) {
    let mut sides = part.split(' ').map(|side| match side.split_once(',') {
        Some((_, lines)) => lines.parse().unwrap_or(0),
        None => 1,
    });
    (sides.next().unwrap_or(0), sides.next().unwrap_or(0))
}

/// The name in `a/doma.toml b/doma.toml`. The sides have the same name, unless a file was renamed.
fn name_in(names: &str) -> String {
    let own = |name: &str| {
        let name = name
            .strip_prefix("a/")
            .or_else(|| name.strip_prefix("b/"))
            .unwrap_or(name);
        plain(name)
    };
    if names.ends_with('"') {
        let second = names.rfind(" \"").map_or(names, |at| &names[at + 1..]);
        return own(&unquoted(second));
    }
    let half = names.len() / 2;
    let second = names.get(half + 1..).filter(|name| name.starts_with("b/"));
    own(second.unwrap_or_else(|| names.rsplit(' ').next().unwrap_or(names)))
}

/// Git writes a name with unusual letters as `"b/gr\303\274n.toml"`.
fn unquoted(name: &str) -> String {
    let Some(inside) = name
        .strip_prefix('"')
        .and_then(|name| name.strip_suffix('"'))
    else {
        return name.into();
    };
    let mut bytes = Vec::new();
    let mut rest = inside.bytes().peekable();
    while let Some(byte) = rest.next() {
        if byte != b'\\' {
            bytes.push(byte);
            continue;
        }
        match rest.next() {
            Some(first @ b'0'..=b'3') => {
                let mut value = u32::from(first - b'0');
                for _ in 0..2 {
                    if let Some(digit) = rest.next_if(|c| (b'0'..=b'7').contains(c)) {
                        value = value * 8 + u32::from(digit - b'0');
                    }
                }
                bytes.push(value as u8);
            }
            Some(b'n' | b't' | b'r') => bytes.push(b' '),
            Some(other) => bytes.push(other),
            None => {}
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    const STUDIO: &str = r#"diff --git a/assets/harbor.jpg b/assets/harbor.jpg
new file mode 100644
index 0000000..1111111
Binary files /dev/null and b/assets/harbor.jpg differ
diff --git a/doma.toml b/doma.toml
index 1111111..2222222 100644
--- a/doma.toml
+++ b/doma.toml
@@ -3,3 +3,3 @@ name = "Animation studio"
 build = "1.0"
-wallpaper = { file = "assets/default.jpg", fit = "fill" }
+wallpaper = { file = "assets/harbor.jpg", fit = "fill" }
 
@@ -20 +20,2 @@ folders = [
-old
+new
+newer
\ No newline at end of file
"#;

    #[test]
    fn a_diff_keeps_what_people_read() {
        let shown = readable(STUDIO);
        assert_eq!(names(&shown), ["assets/harbor.jpg", "doma.toml"]);
        assert!(shown.contains("\n+newer\n"));
        assert!(!shown.contains("index ") && !shown.contains("\n--- a/"));
    }

    #[test]
    fn lines_that_look_like_headers_are_still_lines() {
        let part = "@@ -1,2 +1,2 @@\n--- old\n-diff --git a/x b/x\n+++ new\n+@@ -1 +1 @@\n";
        let diff = format!("diff --git a/a b/a\n--- a/a\n+++ b/a\n{part}");
        assert_eq!(readable(&diff), format!("diff --git a/a b/a\n{part}"));
    }

    #[test]
    fn secrets_are_named_but_not_shown() {
        for name in [
            "secrets/wifi.age",
            "hosts/desktop/secrets/home/.aws/credentials.age",
        ] {
            let diff = format!(
                "diff --git a/{name} b/{name}\nindex 1..2 100644\n--- a/{name}\n+++ b/{name}\n@@ -1 +1 @@\n-aaa\n+bbb\n"
            );
            assert_eq!(
                readable(&diff),
                format!("diff --git a/{name} b/{name}   (encrypted)\n")
            );
        }
        assert!(!is_secret("home/secrets/notes.age") && !is_secret("secrets/keys.toml"));
    }

    #[test]
    fn unusual_names_are_readable() {
        let diff = "diff --git \"a/home/gr\\303\\274n \\\"x\\\".txt\" \"b/home/gr\\303\\274n \\\"x\\\".txt\"\nold mode 100644\nnew mode 100755\n";
        assert_eq!(names(&readable(diff)), ["home/grün \"x\".txt"]);
        assert_eq!(
            names(&readable("diff --git a/a b.txt b/a b.txt\n")),
            ["a b.txt"]
        );
    }

    #[test]
    fn nonsense_gives_nothing_and_never_fails() {
        for text in [
            "",
            "hello",
            "@@ -1 +1 @@\n+x",
            "diff --git ",
            "diff --git é",
            "diff --git a/a b/a\n@@ -x,y +z @@\n+a",
        ] {
            readable(text);
        }
        assert_eq!(readable("hello\n+x"), "");
    }
}
