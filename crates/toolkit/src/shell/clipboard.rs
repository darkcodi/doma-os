//! Copying and pasting text and files.

use std::{
    io::{Read, Write},
    os::fd::OwnedFd,
};

use calloop::{
    LoopHandle,
    channel::{Channel, Event, Sender, channel},
};
use rustix::event::{PollFd, PollFlags, poll};
use smithay_client_toolkit::{
    data_device_manager::{
        ReadPipe, WritePipe, data_offer::SelectionOffer, data_source::CopyPasteSource,
    },
    primary_selection::selection::PrimarySelectionSource,
};

use super::{CLIPBOARD_PATIENCE, Shell};
use crate::{
    app::{Holds, PICTURES},
    collections::{Carried, FILES, TAKES, TEXT},
};

/// What another program has sent.
enum Pasted {
    Text(String),
    Files(&'static str, Vec<u8>),
    Other(crate::host::PasteTo, &'static str, Vec<u8>),
    Nothing,
    Marked(Option<String>),
}

/// More than this isn't text that somebody wants to paste.
const MOST: u64 = 16 * 1024 * 1024;
/// Pictures are larger. A photo of a good camera without any compression has about this much.
const MOST_OTHERS: u64 = 256 * 1024 * 1024;

pub(super) struct Clipboard {
    /// What this app copied. Dropping the source would empty the clipboard.
    pub own: Option<(CopyPasteSource, Carried)>,
    pub private: Option<crate::app::PrivateText>,
    /// What is selected here, for the middle button.
    pub marked: Option<(PrimarySelectionSource, Carried)>,
    pasted: Sender<Pasted>,
    arriving: Option<Channel<Pasted>>,
}

impl Default for Clipboard {
    fn default() -> Clipboard {
        let (pasted, arriving) = channel();
        Clipboard {
            own: None,
            private: None,
            marked: None,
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
            .insert_source(arriving, |event, (), shell: &mut Shell| match event {
                Event::Msg(Pasted::Text(text)) => shell.host.pasted(&text),
                Event::Msg(Pasted::Files(kind, data)) => shell.host.pasted_files(kind, &data),
                Event::Msg(Pasted::Other(to, form, data)) => shell.host.pasted_as(to, form, data),
                Event::Msg(Pasted::Nothing) => shell.host.nothing_pasted(),
                Event::Msg(Pasted::Marked(text)) => shell.host.pasted_marked(text.as_deref()),
                Event::Closed => {}
            })
            .map(|_| ())
            .map_err(|error| error.to_string())
    }
}

impl Shell {
    pub(super) fn copy(&mut self, carried: Carried, private: Option<crate::app::PrivateText>) {
        let (Some(manager), Some(seat), Some(serial)) = (&self.copying, &self.seat, self.serial)
        else {
            tracing::warn!("There is no clipboard, or nobody has clicked anything yet.");
            return;
        };
        let Some(device) = &seat.device else { return };
        let source = manager.create_copy_paste_source(&self.qh, carried.kinds());
        source.set_selection(device, serial);
        self.clipboard.own = Some((source, carried));
        self.clipboard.private = private;
    }

    pub(super) fn forget_private(&mut self) {
        if self.clipboard.private.take().is_some() {
            // Destroy just our source. Setting an empty selection could erase a newer copy.
            self.clipboard.own = None;
            self.clipboard_changed();
        }
    }

    pub(super) fn offer_marked(&mut self, text: String) {
        let (Some(manager), Some(seat), Some(serial)) = (&self.marking, &self.seat, self.serial)
        else {
            return;
        };
        let Some(device) = &seat.marking else { return };
        let carried = Carried::text(text);
        let source = manager.create_selection_source(&self.qh, carried.kinds());
        source.set_selection(device, serial);
        self.clipboard.marked = Some((source, carried));
    }

    /// What the middle button pastes.
    pub(super) fn paste_marked(&mut self) {
        let own = self.clipboard.marked.as_ref().map(|(_, own)| own);
        let own = TEXT.iter().find_map(|form| own?.data(form));
        let offer = self
            .seat
            .as_ref()
            .and_then(|seat| seat.marking.as_ref()?.data().selection_offer());
        let pipe = offer.filter(|_| own.is_none()).and_then(|offer| {
            let is_there =
                |form: &&str| offer.with_mime_types(|kinds| kinds.iter().any(|kind| kind == *form));
            let form = TEXT.iter().find(|form| is_there(form))?;
            offer.receive(form.to_string()).ok()
        });
        let pasted = self.clipboard.pasted.clone();
        std::thread::spawn(move || {
            let text = match own {
                Some(own) => Some(String::from_utf8_lossy(&own).into_owned()),
                None => pipe.and_then(read_text),
            };
            let _ = pasted.send(Pasted::Marked(text));
        });
    }

    /// Another program pastes what is selected here.
    pub(super) fn give_marked(&self, form: &str, pipe: WritePipe) {
        let own = self.clipboard.marked.as_ref();
        if let Some(data) = own.and_then(|(_, carried)| carried.data(form)) {
            std::thread::spawn(move || write_all(pipe, &data));
        }
    }

    pub(super) fn paste(&mut self) {
        let read = |pipe, _| read_text(pipe).map_or(Pasted::Nothing, Pasted::Text);
        self.ask_for(&TEXT, read);
    }

    pub(super) fn paste_files(&mut self) {
        let read = |pipe, kind| match read_all(pipe) {
            Some(data) => Pasted::Files(kind, data),
            // Whoever waits for files hears about none.
            None => Pasted::Files(kind, Vec::new()),
        };
        self.ask_for(&TAKES, read);
    }

    pub(super) fn paste_as(
        &mut self,
        forms: &'static [&'static str],
        to: crate::host::PasteTo,
        limit: u64,
    ) {
        let read = move |pipe, form| match read_up_to(pipe, limit.min(MOST_OTHERS)) {
            Some(data) => Pasted::Other(to, form, data),
            None => Pasted::Nothing,
        };
        self.ask_for(forms, read);
    }

    /// Reads the clipboard in the first of these forms that is there. What this app copied itself comes in the same way.
    fn ask_for(
        &mut self,
        forms: &[&'static str],
        read: impl FnOnce(ReadPipe, &'static str) -> Pasted + Send + 'static,
    ) {
        let own = self.clipboard.own.as_ref().map(|(_, carried)| carried);
        let offer = self.offered();
        let found = forms.iter().copied().find_map(|form| {
            if let Some(own) = own {
                let (reading, writing) = rustix::pipe::pipe().ok()?;
                if !self.send_copy(own, form, WritePipe::from(writing)) {
                    return None;
                }
                return Some((ReadPipe::from(reading), form));
            }
            let offer = offer.as_ref()?;
            let there = offer.with_mime_types(|kinds| kinds.iter().any(|kind| kind == form));
            let pipe = there.then(|| offer.receive(form.to_owned()).ok())??;
            Some((pipe, form))
        });
        let pasted = self.clipboard.pasted.clone();
        // The other program may take its time, and must not hold up this one.
        std::thread::spawn(move || {
            let _ = pasted.send(found.map_or(Pasted::Nothing, |(pipe, form)| read(pipe, form)));
        });
    }

    fn offered(&self) -> Option<SelectionOffer> {
        let seat = self.seat.as_ref()?;
        seat.device.as_ref()?.data().selection_offer()
    }

    /// Something else is on the clipboard, or this app has the keyboard again and hears what is there.
    pub(super) fn clipboard_changed(&mut self) {
        let offer = self.offered();
        let has = |forms: &[&str]| {
            offer.as_ref().is_some_and(|offer| {
                offer.with_mime_types(|kinds| kinds.iter().any(|kind| forms.contains(&&**kind)))
            })
        };
        self.host.clipboard(Holds {
            files: has(&[FILES]),
            picture: has(PICTURES),
            png_only: has(&["image/png"]) && !has(&TEXT) && !has(&TAKES),
            own: self.clipboard.own.is_some(),
        });
    }

    /// Another program pastes what this one copied.
    pub(super) fn give(
        &self,
        source: &wayland_client::protocol::wl_data_source::WlDataSource,
        form: &str,
        pipe: WritePipe,
    ) {
        if let Some((ours, carried)) = &self.clipboard.own
            && ours.inner() == source
        {
            self.send_copy(carried, form, pipe);
        }
    }

    fn send_copy(&self, carried: &Carried, form: &str, pipe: WritePipe) -> bool {
        if let Some(private) = &self.clipboard.private
            && TEXT.contains(&form)
        {
            let Some(text) = private.read() else {
                return false;
            };
            std::thread::spawn(move || write_all(pipe, text.as_bytes()));
        } else if let Some(data) = carried.data(form) {
            std::thread::spawn(move || write_all(pipe, &data));
        } else {
            return false;
        }
        true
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
    read_up_to(pipe, MOST)
}

fn read_up_to(pipe: ReadPipe, most: u64) -> Option<Vec<u8>> {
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
        if bytes.len() as u64 > most {
            return None;
        }
    }
    Some(bytes)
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
        let writer = std::thread::spawn(move || write_all(WritePipe::from(write), sent.as_bytes()));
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
