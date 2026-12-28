//! The print window, as an app opens it: `doma-print`, a program of its own that all of Doma's apps share.
//!
//! It reads an [`Ask`] as one line of JSON, and after that what is to be printed, byte by byte. So a text of 100 MB needs no
//! file, and the window opens before all of it is there. When the window goes away, it writes one line. The program itself may go
//! on for a while, because it still has to hand the pages over.

use serde::{Deserialize, Serialize};
use std::io::{BufRead, BufReader, Read, Write};
use std::ops::Range;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const PROGRAM: &str = "doma-print";
/// What it writes once its window is gone.
pub const GONE: &str = "gone\n";
/// No question is longer.
const LONGEST: u64 = 1 << 20;

/// What an app wants to have printed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Ask {
    /// The ID of the app. The window remembers paper and margins for each.
    pub app: String,
    /// The window that asks, as other programs know it. Empty if nobody knows.
    #[serde(default)]
    pub window: String,
    /// The name of the file, or what the app calls it.
    pub title: String,
    pub what: Content,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Content {
    /// So many bytes of UTF-8 follow.
    Text {
        bytes: u64,
        /// What is selected, in bytes.
        #[serde(default)]
        selected: Option<Range<usize>>,
        /// All letters are equally wide.
        #[serde(default)]
        even: bool,
    },
    /// Its pixels follow, row by row: red, green, blue, opacity. The first three are multiplied with the last.
    Pixels { width: u32, height: u32 },
    /// A picture that is read from its file, by the program that may read pictures.
    File {
        /// The path as it is on the disk, which isn't always text.
        path: Vec<u8>,
        /// Quarter turns to the right.
        #[serde(default)]
        turned: u8,
    },
}

impl Content {
    pub fn file(path: &Path, turned: u8) -> Content {
        Content::File {
            path: path.as_os_str().as_bytes().to_vec(),
            turned: turned % 4,
        }
    }
}

/// The path of a [`Content::File`].
pub fn path_of(bytes: &[u8]) -> PathBuf {
    std::ffi::OsString::from_vec(bytes.to_vec()).into()
}

/// Opens the window, and waits until it is gone. The error is for the log.
pub fn show<'a>(ask: &Ask, content: impl IntoIterator<Item = &'a [u8]>) -> Result<(), String> {
    let own = doma_beside::program().map_err(|error| error.to_string())?;
    show_with(Command::new(own.with_file_name(PROGRAM)), ask, content)
}

fn show_with<'a>(
    mut program: Command,
    ask: &Ask,
    content: impl IntoIterator<Item = &'a [u8]>,
) -> Result<(), String> {
    let mut window = program
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|error| format!("{PROGRAM} doesn't start: {error}"))?;
    let (Some(mut to), Some(from)) = (window.stdin.take(), window.stdout.take()) else {
        return Err(format!("{PROGRAM} can't be talked to"));
    };
    let mut line = serde_json::to_vec(ask).map_err(|error| error.to_string())?;
    line.push(b'\n');
    let send = || {
        to.write_all(&line)?;
        content.into_iter().try_for_each(|part| to.write_all(part))
    };
    // Somebody may close the window before it has read everything.
    if let Err(error) = send() {
        tracing::debug!("the print window didn't want everything: {error}");
    }
    drop(to);
    let mut answer = String::new();
    let _ = BufReader::new(from.take(LONGEST)).read_line(&mut answer);
    if answer != GONE {
        let ended = window.wait().map_err(|error| error.to_string())?;
        return Err(format!("{PROGRAM} ended without a word ({ended})"));
    }
    // It may still be busy with the pages. Somebody has to wait for its end, or it stays in the list of what runs.
    std::thread::spawn(move || window.wait());
    Ok(())
}

/// In the program with the window: what an app wants. What follows can be read afterwards.
pub fn read(from: impl BufRead) -> Result<Ask, String> {
    let mut line = String::new();
    let read = from.take(LONGEST).read_line(&mut line);
    read.map_err(|error| error.to_string())?;
    serde_json::from_str(&line).map_err(|error| format!("That isn't a question: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shell(script: &str) -> Command {
        let mut command = Command::new("sh");
        command.args(["-c", script]);
        command
    }

    fn ask() -> Ask {
        Ask {
            app: "notepad".into(),
            window: String::new(),
            title: "a\nb \"c\".txt".into(),
            what: Content::Text {
                bytes: 7,
                selected: Some(1..3),
                even: false,
            },
        }
    }

    #[test]
    fn the_question_and_the_text_arrive_whole() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("heard");
        let script = format!("cat > '{}'; echo gone; sleep 0", file.display());
        show_with(shell(&script), &ask(), [&b"one\n"[..], b"two"]).unwrap();
        let heard = std::fs::read(&file).unwrap();
        let mut heard = heard.as_slice();
        assert_eq!(read(&mut heard).unwrap(), ask());
        assert_eq!(heard, b"one\ntwo");
        assert!(read(&b"{}\n"[..]).is_err());
    }

    #[test]
    fn a_window_that_closes_early_or_breaks_holds_nobody_up() {
        let much = vec![b'x'; 5 << 20];
        let closed = show_with(shell("read line; echo gone"), &ask(), [much.as_slice()]);
        assert_eq!(closed, Ok(()));
        assert!(show_with(shell("exit 3"), &ask(), [much.as_slice()]).is_err());
        let nowhere = Command::new("/nowhere/doma-print");
        assert!(show_with(nowhere, &ask(), []).is_err());
    }

    #[test]
    fn a_path_needs_no_letters() {
        let path = PathBuf::from(std::ffi::OsString::from_vec(b"/a \xff.png".to_vec()));
        let Content::File {
            path: bytes,
            turned,
        } = Content::file(&path, 5)
        else {
            unreachable!()
        };
        assert_eq!((path_of(&bytes), turned), (path, 1));
    }
}
