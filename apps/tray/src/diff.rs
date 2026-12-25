//! A unified diff, taken apart into lines to show.

/// One file in a diff.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct File {
    /// `doma.toml`
    pub path: String,
    pub change: Change,
    pub lines: Vec<Line>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Change {
    #[default]
    Edited,
    New,
    Gone,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub kind: Kind,
    pub text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Same,
    Added,
    Removed,
    /// Lines that are left out, or a file that isn't text.
    Note,
}

/// Lines longer than this are cut. Nobody reads them, and laying them out would take long.
const LONGEST: usize = 2000;

impl File {
    fn note(&mut self, text: &str) {
        let line = Line {
            kind: Kind::Note,
            text: text.into(),
        };
        if self.lines.last() != Some(&line) {
            self.lines.push(line);
        }
    }

    /// What stands above the lines: `hosts/desktop/doma.toml   (new file)`
    pub fn header(&self) -> String {
        let is = match self.change {
            Change::Edited => "",
            Change::New => "   (new file)",
            Change::Gone => "   (removed)",
        };
        format!("{}{is}", self.path)
    }
}

/// Reads what `git diff` writes. Anything else gives no files.
pub fn files(diff: &str) -> Vec<File> {
    let mut files: Vec<File> = Vec::new();
    // How many lines the present part still has on both sides. Only these numbers tell a removed line that begins with
    // `-- ` from the header of the next file.
    let (mut old, mut new) = (0, 0);
    let mut parts = 0;
    for line in diff.lines() {
        if let Some(names) = line
            .strip_prefix("diff --git ")
            .filter(|_| (old, new) == (0, 0))
        {
            files.push(File {
                path: name_in(names),
                ..File::default()
            });
            parts = 0;
            continue;
        }
        let Some(file) = files.last_mut() else {
            continue;
        };
        if (old, new) != (0, 0) {
            let (kind, text) = match line.split_at_checked(1) {
                Some(("+", text)) => (Kind::Added, text),
                Some(("-", text)) => (Kind::Removed, text),
                Some((" ", text)) => (Kind::Same, text),
                // Git leaves the space out of an empty line if asked to.
                None => (Kind::Same, ""),
                // `\ No newline at end of file`
                Some(_) => continue,
            };
            if kind != Kind::Added {
                old = usize::saturating_sub(old, 1);
            }
            if kind != Kind::Removed {
                new = usize::saturating_sub(new, 1);
            }
            file.lines.push(Line {
                kind,
                text: crate::words::short(&text.replace('\t', "    "), LONGEST),
            });
            continue;
        }
        if let Some(part) = line.strip_prefix("@@ -") {
            (old, new) = numbers(part);
            if parts > 0 {
                file.note("...");
            }
            parts += 1;
        } else if line.starts_with("new file mode") {
            file.change = Change::New;
        } else if line.starts_with("deleted file mode") {
            file.change = Change::Gone;
        } else if let Some(name) = line
            .strip_prefix("+++ ")
            .or_else(|| line.strip_prefix("--- "))
        {
            if name != "/dev/null" {
                file.path = strip_side(&unquoted(name.trim_end_matches('\t')));
            }
        } else if line.starts_with("Binary files ") || line.starts_with("GIT binary patch") {
            file.note("Not a text");
        }
    }
    for file in &mut files {
        if file.path.starts_with("secrets/") && file.path.ends_with(".age") {
            // It is encrypted, so its lines say nothing.
            file.lines.clear();
            file.note("Encrypted");
        } else if file.lines.is_empty() {
            file.note(match file.change {
                Change::Edited => "The same content",
                Change::New | Change::Gone => "Empty",
            });
        }
    }
    files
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
    if names.ends_with('"') {
        let second = names.rfind(" \"").map_or(names, |at| &names[at + 1..]);
        return strip_side(&unquoted(second));
    }
    let half = names.len() / 2;
    let second = names.get(half + 1..).filter(|name| name.starts_with("b/"));
    strip_side(second.unwrap_or_else(|| names.rsplit(' ').next().unwrap_or(names)))
}

fn strip_side(name: &str) -> String {
    let own = name.strip_prefix("a/").or_else(|| name.strip_prefix("b/"));
    crate::words::plain(own.unwrap_or(name))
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
@@ -3,7 +3,7 @@ name = "Animation studio"
 build = "1.0"
 
 [appearance]
-wallpaper = { file = "assets/default.jpg", fit = "fill" }
+wallpaper = { file = "assets/harbor.jpg", fit = "fill" }
 
 [software]
 apps = [
@@ -20 +20,2 @@ folders = [
-old
+new
+newer
\ No newline at end of file
"#;

    #[test]
    fn a_diff_is_taken_apart() {
        let files = files(STUDIO);
        assert_eq!(files.len(), 2);
        assert_eq!(files[0].header(), "assets/harbor.jpg   (new file)");
        assert_eq!(
            files[0].lines,
            [Line {
                kind: Kind::Note,
                text: "Not a text".into()
            }]
        );
        assert_eq!(files[1].header(), "doma.toml");
        let kinds: Vec<Kind> = files[1].lines.iter().map(|line| line.kind).collect();
        use Kind::*;
        let first = [Same, Same, Same, Removed, Added, Same, Same, Same];
        assert_eq!(kinds[..8], first);
        assert_eq!(
            kinds[8..],
            [Note, Removed, Added, Added],
            "dots between two parts"
        );
        assert_eq!(files[1].lines[0].text, "build = \"1.0\"");
    }

    #[test]
    fn lines_that_look_like_headers_are_still_lines() {
        let diff = "diff --git a/a b/a\n--- a/a\n+++ b/a\n@@ -1,2 +1,2 @@\n--- old\n-diff --git a/x b/x\n+++ new\n+@@ -1 +1 @@\n";
        let files = files(diff);
        assert_eq!(files.len(), 1);
        let texts: Vec<&str> = files[0]
            .lines
            .iter()
            .map(|line| line.text.as_str())
            .collect();
        assert_eq!(
            texts,
            ["-- old", "diff --git a/x b/x", "++ new", "@@ -1 +1 @@"]
        );
    }

    #[test]
    fn secrets_are_named_but_not_shown() {
        let diff = "diff --git a/secrets/wifi.age b/secrets/wifi.age\nindex 1..2 100644\n--- a/secrets/wifi.age\n+++ b/secrets/wifi.age\n@@ -1 +1 @@\n-aaa\n+bbb\n";
        let files = files(diff);
        assert_eq!(files[0].path, "secrets/wifi.age");
        assert_eq!(
            files[0].lines,
            [Line {
                kind: Kind::Note,
                text: "Encrypted".into()
            }]
        );
    }

    #[test]
    fn unusual_names_are_readable() {
        let diff = "diff --git \"a/home/gr\\303\\274n \\\"x\\\".txt\" \"b/home/gr\\303\\274n \\\"x\\\".txt\"\nold mode 100644\nnew mode 100755\n";
        assert_eq!(files(diff)[0].path, "home/grün \"x\".txt");
        assert_eq!(files("diff --git a/a b.txt b/a b.txt\n")[0].path, "a b.txt");
        assert_eq!(files("diff --git a/gone b/gone\ndeleted file mode 100644\n--- a/gone\n+++ /dev/null\n@@ -1 +0,0 @@\n-x\n")[0].header(), "gone   (removed)");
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
            files(text);
        }
        assert!(files("hello\n+x").is_empty());
    }
}
