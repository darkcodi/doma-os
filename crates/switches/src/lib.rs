//! The kernel's switches for radios, in `/dev/rfkill`.
//!
//! A radio is off as long as one of its switches is. Everything that turns radios off goes through them: Doma, NetworkManager,
//! the command `rfkill`, and the keys on the keyboard, which the kernel takes by itself. A switch can be there without a radio,
//! because a ThinkPad unplugs its Bluetooth while it is off.
//!
//! `doma-platform` shows and turns the ones for Bluetooth, and `doma-radio-keeper` remembers all of them. [`fake`] stands in
//! for the kernel.

pub mod fake;

use rustix::fs::OFlags;
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use tokio::io::unix::AsyncFd;

/// Where the kernel tells about its switches, and takes wishes.
pub const KERNEL: &str = "/dev/rfkill";
/// Has a folder for each switch, named `rfkill` and its number, with its sort in the file `type`.
pub const LISTED: &str = "/sys/class/rfkill";

/// What a radio is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Sort {
    /// Every radio, whatever it is for. No switch has this sort, but a wish can.
    All,
    Wifi,
    Bluetooth,
    Uwb,
    Wimax,
    /// Mobile networks.
    Wwan,
    Gps,
    Fm,
    Nfc,
}

impl Sort {
    /// In the order of the kernel's numbers for them.
    pub const EACH: [Sort; 9] = [
        Sort::All,
        Sort::Wifi,
        Sort::Bluetooth,
        Sort::Uwb,
        Sort::Wimax,
        Sort::Wwan,
        Sort::Gps,
        Sort::Fm,
        Sort::Nfc,
    ];

    /// As the kernel names it in [`LISTED`].
    pub fn name(self) -> &'static str {
        match self {
            Sort::All => "all",
            Sort::Wifi => "wlan",
            Sort::Bluetooth => "bluetooth",
            Sort::Uwb => "ultrawideband",
            Sort::Wimax => "wimax",
            Sort::Wwan => "wwan",
            Sort::Gps => "gps",
            Sort::Fm => "fm",
            Sort::Nfc => "nfc",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Switch {
    /// Programs and keys turn it off and on.
    pub soft: bool,
    /// Something on the computer itself has turned it off, and no program can turn it on.
    pub hard: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum What {
    Added,
    Gone,
    Changed,
}

/// Something happened to a switch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Event {
    pub number: u32,
    pub sort: Sort,
    pub what: What,
    /// How it is now.
    pub switch: Switch,
}

/// The number of the switch in four bytes, and one byte each for its sort, what happens, and the two states. Newer kernels
/// have more, and give only this to whoever reads no more.
type Line = [u8; 8];
const ADDED: u8 = 0;
const GONE: u8 = 1;
const CHANGED: u8 = 2;
const CHANGE_ALL: u8 = 3;

/// `None` for a sort that is newer than this.
fn event([a, b, c, d, sort, what, soft, hard]: Line) -> Option<Event> {
    Some(Event {
        number: u32::from_ne_bytes([a, b, c, d]),
        sort: *Sort::EACH.get(usize::from(sort))?,
        what: match what {
            ADDED => What::Added,
            GONE => What::Gone,
            CHANGED => What::Changed,
            _ => return None,
        },
        switch: Switch {
            soft: soft != 0,
            hard: hard != 0,
        },
    })
}

/// What happens to the switches. It begins with all that are there, as if they had just been added.
#[derive(Debug)]
pub struct Events(AsyncFd<File>);

impl Events {
    /// Needs a tokio runtime.
    pub fn open(place: &Path) -> io::Result<Events> {
        let file = at_once().read(true).open(place)?;
        // SAFETY: `File` always gives the same descriptor and keeps it open until `AsyncFd` has let go of it.
        Ok(Events(unsafe { AsyncFd::register(file) }?))
    }

    /// Everything that has happened so far, without waiting.
    pub fn so_far(&self) -> io::Result<Vec<Event>> {
        let mut file = self.0.get_ref();
        let mut events = Vec::new();
        loop {
            let mut line = Line::default();
            match file.read(&mut line) {
                Ok(length) if length == line.len() => events.extend(event(line)),
                Ok(_) => return Err(io::ErrorKind::UnexpectedEof.into()),
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(events),
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) => return Err(e),
            }
        }
    }

    /// Waits until something happens.
    pub async fn next(&self) -> io::Result<Vec<Event>> {
        loop {
            let mut ready = self.0.readable().await?;
            let events = self.so_far()?;
            ready.clear_ready();
            if !events.is_empty() {
                return Ok(events);
            }
        }
    }
}

/// Turns all switches of a sort, and with them those that are added later. That can take seconds, because the kernel waits
/// for the radio.
pub fn turn(place: &Path, sort: Sort, on: bool) -> io::Result<()> {
    let line: Line = [0, 0, 0, 0, sort as u8, CHANGE_ALL, (!on).into(), 0];
    let written = at_once().write(true).open(place)?.write(&line)?;
    if written == line.len() {
        Ok(())
    } else {
        Err(io::ErrorKind::WriteZero.into())
    }
}

fn at_once() -> std::fs::OpenOptions {
    let mut options = File::options();
    options.custom_flags(OFlags::NONBLOCK.bits() as i32);
    options
}
