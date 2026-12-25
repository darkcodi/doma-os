//! Copying and pasting text.

use std::{
    io::{Read, Write},
    os::fd::OwnedFd,
    sync::Arc,
};

use calloop::{
    LoopHandle,
    channel::{Channel, Event, Sender, channel},
};
use rustix::event::{PollFd, PollFlags, poll};
use smithay_client_toolkit::data_device_manager::{
    ReadPipe, WritePipe, data_source::CopyPasteSource,
};

use super::{CLIPBOARD_PATIENCE, Shell};

/// What text is called on the clipboard, the best first.
pub(super) const TEXT: [&str; 5] = [
    "text/plain;charset=utf-8",
    "UTF8_STRING",
    "text/plain",
    "STRING",
    "TEXT",
];

/// More than this isn't text that somebody wants to paste.
const MOST: u64 = 16 * 1024 * 1024;

pub(super) struct Clipboard {
    /// What this app copied. Dropping the source would empty the clipboard.
    pub own: Option<(CopyPasteSource, Arc<str>)>,
    pasted: Sender<Option<String>>,
    arriving: Option<Channel<Option<String>>>,
}

impl Default for Clipboard {
    fn default() -> Clipboard {
        let (pasted, arriving) = channel();
        Clipboard {
            own: None,
            pasted,
            arriving: Some(arriving),
        }
    }
}

impl Clipboard {
    pub fn listen(&mut self, events: &LoopHandle<'static, Shell>) -> Result<(), String> {
        let Some(arriving) = self.arriving.take() else {
            return Ok(());
        };
        events
            .insert_source(arriving, |event, (), shell: &mut Shell| {
                if let Event::Msg(text) = event {
                    match text {
                        Some(text) => shell.host.pasted(&text),
                        None => shell.host.nothing_pasted(),
                    }
                }
            })
            .map(|_| ())
            .map_err(|error| error.to_string())
    }
}

impl Shell {
    pub(super) fn copy(&mut self, text: String) {
        let (Some(manager), Some(seat), Some(serial)) = (&self.copying, &self.seat, self.serial)
        else {
            tracing::warn!("There is no clipboard, or nobody has clicked anything yet.");
            return;
        };
        let Some(device) = &seat.device else { return };
        let source = manager.create_copy_paste_source(&self.qh, TEXT);
        source.set_selection(device, serial);
        self.clipboard.own = Some((source, text.into()));
    }

    pub(super) fn paste(&mut self) {
        if let Some((_, text)) = &self.clipboard.own {
            let text = text.clone();
            self.host.pasted(&text);
            return;
        }
        let offer = self
            .seat
            .as_ref()
            .and_then(|seat| seat.device.as_ref()?.data().selection_offer());
        let Some(offer) = offer else {
            self.host.nothing_pasted();
            return;
        };
        let kind = offer.with_mime_types(|kinds| {
            TEXT.iter()
                .find(|known| kinds.iter().any(|kind| kind == *known))
                .map(|kind| kind.to_string())
        });
        match kind.and_then(|kind| offer.receive(kind).ok()) {
            Some(pipe) => {
                let pasted = self.clipboard.pasted.clone();
                // The other program may take its time, and must not hold up this one.
                std::thread::spawn(move || {
                    let _ = pasted.send(read_text(pipe));
                });
            }
            None => self.host.nothing_pasted(),
        }
    }

    /// Another program pastes what this one copied.
    pub(super) fn give(&self, pipe: WritePipe) {
        if let Some((_, text)) = &self.clipboard.own {
            let text = text.clone();
            std::thread::spawn(move || write_text(pipe, &text));
        }
    }
}

fn read_text(pipe: ReadPipe) -> Option<String> {
    let bytes = read_all(pipe)?;
    let text = String::from_utf8_lossy(&bytes);
    // Some programs count the zero at the end as text.
    Some(text.trim_end_matches('\0').replace("\r\n", "\n"))
}

/// Everything another program writes, unless it stops half way or doesn't know an end.
pub(super) fn read_all(pipe: ReadPipe) -> Option<Vec<u8>> {
    let fd = OwnedFd::from(pipe);
    let mut bytes = Vec::new();
    let mut file = std::fs::File::from(fd);
    let mut part = [0; 64 * 1024];
    loop {
        if !is_ready(&file, PollFlags::IN) {
            return None;
        }
        match file.read(&mut part) {
            Ok(0) => break,
            Ok(count) => bytes.extend_from_slice(&part[..count]),
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => return None,
        }
        if bytes.len() as u64 > MOST {
            return None;
        }
    }
    Some(bytes)
}

fn write_text(pipe: WritePipe, text: &str) {
    write_all(pipe, text.as_bytes());
}

pub(super) fn write_all(pipe: WritePipe, bytes: &[u8]) {
    let mut file = std::fs::File::from(OwnedFd::from(pipe));
    let mut rest = bytes;
    while !rest.is_empty() && is_ready(&file, PollFlags::OUT) {
        match file.write(rest) {
            Ok(0) | Err(_) => return,
            Ok(count) => rest = &rest[count..],
        }
    }
}

/// Waits until the other side has done its part, but not forever.
fn is_ready(file: &std::fs::File, for_what: PollFlags) -> bool {
    let patience = rustix::event::Timespec {
        tv_sec: CLIPBOARD_PATIENCE.as_secs() as i64,
        tv_nsec: 0,
    };
    let mut fds = [PollFd::new(file, for_what)];
    matches!(poll(&mut fds, Some(&patience)), Ok(1..))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_goes_through_a_pipe_whole() {
        let (read, write) = rustix::pipe::pipe().unwrap();
        let text = "Grüße aus Doma\n".repeat(20_000);
        let sent = text.clone();
        let writer = std::thread::spawn(move || write_text(WritePipe::from(write), &sent));
        assert_eq!(read_text(ReadPipe::from(read)).as_deref(), Some(&*text));
        writer.join().unwrap();
    }

    #[test]
    fn a_program_that_goes_away_leaves_what_it_wrote() {
        let (read, write) = rustix::pipe::pipe().unwrap();
        let mut file = std::fs::File::from(write);
        file.write_all(b"half\0").unwrap();
        drop(file);
        assert_eq!(read_text(ReadPipe::from(read)).as_deref(), Some("half"));
    }
}
