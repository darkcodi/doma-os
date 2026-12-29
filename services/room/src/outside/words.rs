//! What `doma-outside` in a room and `doma-room` outside of it say to each other: one request, one answer, and the line is closed.
//!
//! `doma-outside` compiles this file by itself, without the rest of the crate, so it has to be as small as that program.

use std::io::{self, Read, Write};

/// Where the socket shows in a room.
pub const SOCKET: &str = "/run/doma-room/open.sock";
/// Longer ones are refused. A stub leaves the end of a long command out, because it is only for reading.
pub const LONGEST: usize = 128 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Wish {
    /// Start one of the owner's programs. The name, and the arguments for the question.
    Start {
        name: String,
        arguments: Vec<String>,
    },
    /// Open an address or a file. `with` is the ID of an app, or empty for whichever is usual.
    Open {
        with: String,
        /// Where a path begins that isn't absolute.
        folder: String,
        /// Empty: only show the app.
        target: String,
        /// For the compositor, so that the new window may come to the front.
        token: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reply {
    /// The program is in the room now, at this path. Whoever asked becomes it.
    Go(String),
    Done,
    /// One sentence for people.
    No(String),
    /// There is no such program.
    Missing(String),
}

impl Wish {
    pub fn write(&self, to: &mut impl Write) -> io::Result<()> {
        let mut parts = Vec::new();
        match self {
            Wish::Start { name, arguments } => {
                parts.extend(["start", name]);
                let mut left = LONGEST / 4;
                for argument in arguments {
                    if argument.len() >= left {
                        parts.push("\u{2026}");
                        break;
                    }
                    left -= argument.len() + 1;
                    parts.push(argument);
                }
            }
            Wish::Open {
                with,
                folder,
                target,
                token,
            } => parts.extend(["open", with, folder, target, token]),
        }
        write(to, &parts)
    }

    pub fn read(from: &mut impl Read) -> io::Result<Wish> {
        let mut parts = read(from)?.into_iter();
        let mut next = || parts.next().ok_or(io::ErrorKind::InvalidData);
        match next()?.as_str() {
            "start" => Ok(Wish::Start {
                name: next()?,
                arguments: parts.collect(),
            }),
            "open" => Ok(Wish::Open {
                with: next()?,
                folder: next()?,
                target: next()?,
                token: next()?,
            }),
            _ => Err(io::ErrorKind::InvalidData.into()),
        }
    }
}

impl Reply {
    pub fn write(&self, to: &mut impl Write) -> io::Result<()> {
        match self {
            Reply::Go(path) => write(to, &["go", path]),
            Reply::Done => write(to, &["done"]),
            Reply::No(why) => write(to, &["no", why]),
            Reply::Missing(why) => write(to, &["missing", why]),
        }
    }

    pub fn read(from: &mut impl Read) -> io::Result<Reply> {
        let mut parts = read(from)?.into_iter();
        let kind = parts.next().unwrap_or_default();
        let text = parts.next().unwrap_or_default();
        match kind.as_str() {
            "go" => Ok(Reply::Go(text)),
            "done" => Ok(Reply::Done),
            "no" => Ok(Reply::No(text)),
            "missing" => Ok(Reply::Missing(text)),
            _ => Err(io::ErrorKind::InvalidData.into()),
        }
    }
}

/// The length, and the parts with a zero between them. No path and no argument has one.
fn write(to: &mut impl Write, parts: &[&str]) -> io::Result<()> {
    let text = parts.join("\0");
    if text.len() > LONGEST {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "That is too long",
        ));
    }
    let mut all = (text.len() as u32).to_le_bytes().to_vec();
    all.extend(text.as_bytes());
    to.write_all(&all)?;
    to.flush()
}

fn read(from: &mut impl Read) -> io::Result<Vec<String>> {
    let mut length = [0; 4];
    from.read_exact(&mut length)?;
    let length = u32::from_le_bytes(length) as usize;
    if length > LONGEST {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut text = vec![0; length];
    from.read_exact(&mut text)?;
    let text = String::from_utf8_lossy(&text);
    Ok(text.split('\0').map(str::to_owned).collect())
}
