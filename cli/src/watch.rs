//! `doma screen watch`: what is on a screen, while it happens (docs/DEVELOPMENT.md, "One session per task").
//!
//! The compositor sends lines and shares memory with the pictures; its `screen/watch.rs` describes both. Here, every new
//! picture replaces the file of its display in one step, so that any picture viewer can show it. Watching changes nothing
//! on the screen, and while nothing changes there, nothing happens here.

use crate::error::{Error, Result};
use crate::output::{Said, line};
use crate::screen;
use doma_screens::Picture;
use rustix::net::{RecvAncillaryBuffer, RecvAncillaryMessage, RecvFlags, ReturnFlags};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, VecDeque};
use std::fs::{self, File};
use std::io::{self, IoSliceMut, Write};
use std::mem::MaybeUninit;
use std::os::fd::OwnedFd;
use std::os::unix::fs::FileExt;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};

/// No display is larger, and no line longer.
const LARGEST: u32 = 16384;
const LONGEST_LINE: usize = 64 * 1024;

/// What the screen says.
#[derive(Debug, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "kebab-case",
    rename_all_fields = "kebab-case"
)]
enum Told {
    /// Comes with the memory for the pictures of this display.
    Display {
        display: Named,
        width: u32,
        height: u32,
    },
    Picture {
        display: String,
        frame: u64,
    },
    Gone {
        display: String,
    },
    /// Who is in charge. Goes on to whoever reads us as it is.
    State {
        #[serde(flatten)]
        state: BTreeMap<String, Value>,
    },
    /// The greeting, and lines of a newer screen.
    #[serde(other)]
    Other,
}

#[derive(Debug, Deserialize)]
struct Named {
    name: String,
}

struct Canvas {
    memory: File,
    width: u32,
    height: u32,
}

/// Prints one line for each picture and for each change of who is in charge, until the screen ends or somebody presses
/// Ctrl+C.
pub fn watch(name: &str, out: Option<&Path>) -> Result<Said> {
    let task = crate::tasks::split(name);
    let held = task
        .map(|(task, screen)| crate::tasks::watch(task, screen))
        .transpose()?;
    let (socket, folder) = match (&held, task, out) {
        (Some(socket), Some(_), Some(out)) => (socket.path(), crate::paths::absolute(out)?),
        (Some(socket), Some((task, screen)), None) => {
            (socket.path(), crate::tasks::pictures(task, screen)?)
        }
        _ => places(name, out)?,
    };
    let stream = UnixStream::connect(&socket).map_err(|e| {
        Error::new(
            "unavailable",
            format!(
                "Nobody can watch the screen {name}: {} doesn't answer: {e}. Create it again with a newer build.",
                socket.display()
            ),
        )
    })?;
    fs::create_dir_all(&folder).map_err(Error::writing(&folder))?;
    let gone = |e: io::Error| Error::failed(format!("The screen {name} can't be watched: {e}."));
    let mut ears = Ears::new(stream);
    let mut canvases: BTreeMap<String, Canvas> = BTreeMap::new();
    while let Some(told) = ears.next().map_err(gone)? {
        match told {
            Told::Display {
                display,
                width,
                height,
            } => {
                let memory = ears.memory().map_err(gone)?;
                let canvas = Canvas {
                    memory,
                    width,
                    height,
                };
                canvases.insert(display.name, canvas);
            }
            Told::Picture { display, frame } => {
                let Some(canvas) = canvases.get(&display) else {
                    continue;
                };
                let file = folder.join(file_name(&display));
                save(&canvas.read().map_err(gone)?, &file)?;
                line(
                    &json!({"type": "picture", "display": display, "frame": frame, "picture": file}),
                );
                // Only now, so that a screen draws no more pictures than somebody can look at.
                if ears
                    .answer(&json!({"type": "next", "display": display}))
                    .is_err()
                {
                    break;
                }
            }
            Told::Gone { display } => {
                canvases.remove(&display);
                line(&json!({"type": "gone", "display": display}));
            }
            Told::State { mut state } => {
                state.insert("type".into(), "state".into());
                line(&state);
            }
            Told::Other => {}
        }
    }
    Ok(Said::nothing())
}

/// The socket for watching, and where the pictures go.
fn places(name: &str, out: Option<&Path>) -> Result<(PathBuf, PathBuf)> {
    let out = out.map(crate::paths::absolute).transpose()?;
    // The socket of a screen, as every other command takes it. The one for watching is beside it.
    if name.contains('/') {
        let folder = out.ok_or_else(|| {
            Error::new(
                "unsupported",
                "A screen without a name has no folder for pictures. Name one with --out.",
            )
        })?;
        return Ok((Path::new(name).with_file_name("watch.sock"), folder));
    }
    let info = screen::running(name)?.info;
    let sockets = info.wayland_display.parent().unwrap_or(Path::new("/"));
    let folder = out.unwrap_or_else(|| info.captures.join("live"));
    Ok((sockets.join("doma/watch.sock"), folder))
}

/// The name comes from the programs under test, and must stay the name of a file in this folder.
fn file_name(display: &str) -> String {
    let plain = |c: char| match c.is_ascii_alphanumeric() || c == '-' || c == '_' {
        true => c,
        false => '_',
    };
    let name: String = display.chars().take(100).map(plain).collect();
    format!("{name}.png")
}

/// In one step: a viewer that reloads never sees half a picture.
fn save(picture: &Picture, file: &Path) -> Result<()> {
    let new = file.with_extension("new.png");
    picture.save(&new)?;
    fs::rename(&new, file).map_err(Error::writing(file))
}

impl Canvas {
    fn read(&self) -> io::Result<Picture> {
        let wrong = || io::Error::other("it sent a picture that makes no sense");
        if self.width > LARGEST || self.height > LARGEST {
            return Err(wrong());
        }
        let bytes = u64::from(self.width) * u64::from(self.height) * 4;
        if self.memory.metadata()?.len() < bytes {
            return Err(wrong());
        }
        let mut pixels = vec![0; usize::try_from(bytes).map_err(|_| wrong())?];
        self.memory.read_exact_at(&mut pixels, 0)?;
        // The fourth byte means nothing there, and how opaque it is here.
        for pixel in pixels.as_chunks_mut::<4>().0 {
            pixel[3] = 255;
        }
        Picture::new(self.width, self.height, pixels).ok_or_else(wrong)
    }
}

/// Reads lines, and the memory that comes along with some of them.
struct Ears {
    stream: UnixStream,
    received: Vec<u8>,
    memories: VecDeque<OwnedFd>,
}

impl Ears {
    fn new(stream: UnixStream) -> Ears {
        Ears {
            stream,
            received: Vec::new(),
            memories: VecDeque::new(),
        }
    }

    /// The next line. `None` once the screen has ended.
    fn next(&mut self) -> io::Result<Option<Told>> {
        loop {
            if let Some(end) = self.received.iter().position(|byte| *byte == b'\n') {
                let line: Vec<u8> = self.received.drain(..=end).collect();
                return Ok(Some(serde_json::from_slice(&line)?));
            }
            if self.received.len() > LONGEST_LINE {
                return Err(io::Error::other("it sent a line without an end"));
            }
            if !self.receive()? {
                return Ok(None);
            }
        }
    }

    fn receive(&mut self) -> io::Result<bool> {
        let mut chunk = [0; 4096];
        let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(4))];
        let mut along = RecvAncillaryBuffer::new(&mut space);
        let got = rustix::io::retry_on_intr(|| {
            let mut parts = [IoSliceMut::new(&mut chunk)];
            rustix::net::recvmsg(
                &self.stream,
                &mut parts,
                &mut along,
                RecvFlags::CMSG_CLOEXEC,
            )
        });
        let got = match got {
            Err(rustix::io::Errno::CONNRESET) => return Ok(false),
            got => got?,
        };
        for message in along.drain() {
            if let RecvAncillaryMessage::ScmRights(descriptors) = message {
                self.memories.extend(descriptors);
            }
        }
        if got.flags.contains(ReturnFlags::CTRUNC) {
            return Err(io::Error::other("it sent more than a picture"));
        }
        self.received.extend_from_slice(&chunk[..got.bytes]);
        Ok(got.bytes > 0)
    }

    fn memory(&mut self) -> io::Result<File> {
        let memory = self.memories.pop_front().map(File::from);
        memory.ok_or_else(|| io::Error::other("it sent a display without its pictures"))
    }

    fn answer(&mut self, answer: &Value) -> io::Result<()> {
        self.stream.write_all(format!("{answer}\n").as_bytes())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_display_cannot_choose_another_folder() {
        assert_eq!(file_name("HEADLESS-1"), "HEADLESS-1.png");
        assert_eq!(file_name("../.bashrc"), "____bashrc.png");
    }
}
