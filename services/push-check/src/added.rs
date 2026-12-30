//! Reads what `git diff-tree` says about commits: only the lines that they add.

use crate::git::Git;
use std::io::{self, BufRead, BufReader, Write};
use std::process::{Child, Stdio};

/// Lines that follow each other and are new in one commit.
#[derive(Debug, Default)]
pub struct Piece {
    pub commit: String,
    /// The bytes of the path, from the top of the project.
    pub path: Vec<u8>,
    /// The number of the first one, from 1.
    pub line: usize,
    pub text: Vec<u8>,
}

/// Starts Git for these commits. It says them in this order.
pub fn of_commits(git: &Git, commits: &[String]) -> io::Result<Child> {
    let mut child = start(git, &["--stdin", "--root", "--cc"], &[])?;
    let mut input = child.stdin.take().expect("it was asked for");
    let mut text = commits.join("\n");
    text.push('\n');
    // Git begins to answer before it has read everything.
    std::thread::spawn(move || input.write_all(text.as_bytes()));
    Ok(child)
}

/// What is in this commit and wasn't in the other one, all at once.
pub fn between(git: &Git, from: &str, to: &str) -> io::Result<Child> {
    start(git, &[], &[from, to])
}

fn start(git: &Git, how: &[&str], what: &[&str]) -> io::Result<Child> {
    let all = [
        &[
            "diff-tree",
            "-r",
            "-p",
            "-U0",
            "--inter-hunk-context=0",
            "--no-color",
            "--no-ext-diff",
            "--no-textconv",
            "--no-renames",
        ],
        // Whatever the owner has set.
        &["--src-prefix=a/", "--dst-prefix=b/"][..],
        how,
        what,
    ];
    git.call(&all.concat())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
}

/// Hands over each piece. It goes on as long as `each` says so, and returns whether it got to the end.
pub fn read(
    from: impl io::Read,
    commit: &str,
    mut each: impl FnMut(&Piece) -> bool,
) -> io::Result<bool> {
    let mut from = BufReader::with_capacity(1 << 17, from);
    let mut piece = Piece {
        commit: commit.into(),
        ..Piece::default()
    };
    let mut line = Vec::new();
    // How many versions a merge had before it. Each has a column of its own in front of the lines. None in what stands above them.
    let mut columns = None;
    let mut number = 0;
    loop {
        line.clear();
        let is_over = from.read_until(b'\n', &mut line)? == 0;
        if let Some(before) = columns
            && matches!(line.first(), Some(b' ' | b'+' | b'-' | b'\\'))
        {
            let (marks, text) = line.split_at(line.len().min(before));
            // In a merge, what only one of both sides didn't have came with the other one.
            if marks.iter().all(|mark| *mark == b'+') {
                if piece.text.is_empty() {
                    piece.line = number;
                }
                piece.text.extend_from_slice(text);
                number += 1;
                continue;
            }
            number += usize::from(!marks.contains(&b'-') && marks[0] != b'\\');
        }
        if !piece.text.is_empty() {
            if !each(&piece) {
                return Ok(false);
            }
            piece.text.clear();
        }
        if is_over {
            return Ok(true);
        }
        if line.starts_with(b"@@") {
            columns = Some(line.iter().take_while(|b| **b == b'@').count() - 1);
            number = first_line(&line).unwrap_or(1);
        } else if columns.is_none() && line.starts_with(b"+++ ") {
            piece.path = path(line[4..].trim_ascii_end());
        } else if line.starts_with(b"diff ") {
            columns = None;
        } else if line.trim_ascii_end().iter().all(u8::is_ascii_hexdigit) && line.len() > 40 {
            columns = None;
            piece.commit = String::from_utf8_lossy(line.trim_ascii_end()).into_owned();
        }
    }
}

/// `@@ -1,2 +12,3 @@` begins at line 12.
fn first_line(head: &[u8]) -> Option<usize> {
    let at = head.iter().position(|b| *b == b'+')?;
    let digits = head[at + 1..]
        .iter()
        .take_while(|b| b.is_ascii_digit())
        .count();
    std::str::from_utf8(&head[at + 1..at + 1 + digits])
        .ok()?
        .parse()
        .ok()
}

/// `b/src/main.rs`, or `"b/a\tb.rs"` for a name with something odd in it.
fn path(text: &[u8]) -> Vec<u8> {
    let text = match text {
        [b'"', inside @ .., b'"'] => plain(inside),
        _ => text.to_vec(),
    };
    text.strip_prefix(b"b/").map(<[u8]>::to_vec).unwrap_or(text)
}

/// As in C: `\t`, `\"` and `\303`.
fn plain(text: &[u8]) -> Vec<u8> {
    let mut plain = Vec::new();
    let mut rest = text;
    while let Some((first, after)) = rest.split_first() {
        rest = after;
        if *first != b'\\' {
            plain.push(*first);
            continue;
        }
        let Some((letter, after)) = rest.split_first() else {
            break;
        };
        if matches!(letter, b'0'..=b'3') && rest.len() >= 3 {
            plain.push(rest[..3].iter().fold(0u8, |sum, b| {
                sum.wrapping_mul(8).wrapping_add(b.wrapping_sub(b'0'))
            }));
            rest = &rest[3..];
            continue;
        }
        plain.push(match letter {
            b'n' => b'\n',
            b't' => b'\t',
            b'r' => b'\r',
            b'a' => 7,
            b'b' => 8,
            b'v' => 11,
            b'f' => 12,
            other => *other,
        });
        rest = after;
    }
    plain
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pieces(text: &str) -> Vec<(String, String, usize, String)> {
        let mut all = Vec::new();
        let done = read(text.as_bytes(), "", |piece| {
            let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
            all.push((
                piece.commit[..1].into(),
                text(&piece.path),
                piece.line,
                text(&piece.text),
            ));
            true
        });
        assert!(done.unwrap());
        all
    }

    #[test]
    fn only_what_is_new() {
        let (a, b) = ("a".repeat(40), "b".repeat(40));
        let text = format!(
            "{a}\ndiff --git a/x.rs b/x.rs\nindex 1..2 100644\n--- a/x.rs\n+++ b/x.rs\n@@ -1 +1,2 @@ fn\n-old\n+one\n+++ two\n@@ -9,0 +11 @@\n+three\n\
             \\ No newline at end of file\ndiff --git a/y b/y\ndeleted file mode 100644\n--- a/y\n+++ /dev/null\n@@ -1 +0,0 @@\n-gone\n\
             {b}\ndiff --git a/a b b/a b\n--- /dev/null\n+++ b/a b\t\n@@ -0,0 +1 @@\n+four\n"
        );
        let own = |c: &str, path: &str, line, text: &str| {
            (c.to_string(), path.to_string(), line, text.to_string())
        };
        assert_eq!(
            pieces(&text),
            [
                own("a", "x.rs", 1, "one\n++ two\n"),
                own("a", "x.rs", 11, "three\n"),
                own("b", "a b", 1, "four\n"),
            ]
        );
    }

    #[test]
    fn a_merge_has_only_what_neither_side_had() {
        let c = "c".repeat(40);
        let text = format!(
            "{c}\ndiff --cc x\nindex 1,2..3\n--- a/x\n+++ b/x\n@@@ -1,2 -1,2 +1,4 @@@\n  same\n+ of one\n +of other\n++new\n- gone\n"
        );
        assert_eq!(pieces(&text), [("c".into(), "x".into(), 4, "new\n".into())]);
    }

    #[test]
    fn odd_names() {
        assert_eq!(path(b"b/plain"), b"plain");
        assert_eq!(path(br#""b/a\"b\t\303\244""#), "a\"b\tä".as_bytes());
    }
}
