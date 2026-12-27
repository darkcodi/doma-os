//! Remembers which radios are off, whoever has turned them off, and turns them off again at the next start before anything
//! can use them.
//!
//! It follows the kernel's switches (`crates/switches`), which Doma, NetworkManager, `rfkill` and the keys on the keyboard
//! turn. BlueZ alone would turn Bluetooth on at each start. systemd has a service for this as well, but it writes a choice down five
//! seconds later, so that one right before a restart is lost, and it knows each radio by its place in the computer, so that a
//! new one is on.
//!
//! Nobody can ask this program for anything. It only looks at the switches, which whoever sits at the computer may turn.

pub mod bus;
pub mod choices;
mod kept;

use bus::Bus;
use choices::{Choices, Step};
use doma_switches::{Event, Events, KERNEL, LISTED, Sort, turn};
use std::io;
use std::path::{Path, PathBuf};

/// Where everything is. Tests have places of their own.
#[derive(Debug, Clone)]
pub struct Places {
    /// The kernel tells about its switches in one file and takes wishes in the other. It is the same file, but not for a
    /// stand-in.
    pub events: PathBuf,
    pub wishes: PathBuf,
    pub listed: PathBuf,
    /// The folder with what was chosen.
    pub kept: PathBuf,
    /// What NetworkManager remembers itself.
    pub network_manager: PathBuf,
}

impl Default for Places {
    fn default() -> Places {
        Places {
            events: KERNEL.into(),
            wishes: KERNEL.into(),
            listed: LISTED.into(),
            kept: "/persistent/doma/radios".into(),
            network_manager: "/var/lib/NetworkManager/NetworkManager.state".into(),
        }
    }
}

/// Turns everything as it was chosen last, says that it is ready, and writes down each choice until the end comes. What was
/// chosen right before the end counts, too.
pub async fn keep(
    places: &Places,
    bus: &Bus,
    ready: impl FnOnce(),
    end: impl Future<Output = ()>,
) -> io::Result<()> {
    let mut keeper = Keeper {
        places,
        bus,
        choices: Choices::new(kept::read(&places.kept)),
    };
    // Also for radios that come later.
    for (sort, on) in keeper.choices.at_the_start() {
        keeper.turn(sort, on);
    }
    let events = Events::open(&places.events)?;
    keeper.take(events.so_far()?).await;
    ready();
    tokio::pin!(end);
    loop {
        tokio::select! {
            news = events.next() => keeper.take(news?).await,
            () = &mut end => {
                keeper.take(events.so_far()?).await;
                return Ok(());
            }
        }
    }
}

/// `bluetoothctl` turns off a radio itself and no switch, and BlueZ forgets that. This turns the switch as well, so that it is
/// remembered. It has to run right before BlueZ ends, which turns off everything then.
pub async fn keep_bluetooth(places: &Places, bus: &Bus) -> io::Result<()> {
    match bus.bluetooth_was_turned_off().await {
        Ok(true) => turn(&places.wishes, Sort::Bluetooth, false),
        Ok(false) => Ok(()),
        Err(e) => Err(io::Error::other(format!("BlueZ doesn't answer: {e}"))),
    }
}

struct Keeper<'a> {
    places: &'a Places,
    bus: &'a Bus,
    choices: Choices,
}

impl Keeper<'_> {
    async fn take(&mut self, events: Vec<Event>) {
        for event in events {
            let listed = |there: &dyn Fn(u32) -> bool| somebody_new(self.places, event.sort, there);
            match self.choices.event(event, listed) {
                Step::Nothing => {}
                Step::Turn(on) => self.turn(event.sort, on),
                Step::Keep(on) => self.write(event.sort, on),
                Step::Chosen(on) => {
                    self.write(event.sort, on);
                    self.tell_network_manager(event.sort, on).await;
                }
            }
        }
    }

    fn turn(&self, sort: Sort, on: bool) {
        if let Err(e) = turn(&self.places.wishes, sort, on) {
            tracing::error!("{} can't be turned: {e}", sort.name());
        }
    }

    fn write(&self, sort: Sort, on: bool) {
        match kept::write(&self.places.kept, sort, on) {
            Ok(()) => tracing::info!("{} is {} from now on", sort.name(), kept::word(on)),
            Err(e) => tracing::error!("{} can't be written down: {e}", sort.name()),
        }
    }

    /// NetworkManager turns the switches as in its own file when it starts, and a key doesn't change that file.
    async fn tell_network_manager(&self, sort: Sort, on: bool) {
        let Some(radio) = bus::Radio::of(sort) else {
            return;
        };
        // It writes that down first if it was the one who has turned the switch. Telling it then could take back what
        // somebody has chosen since.
        let file = std::fs::read_to_string(&self.places.network_manager).unwrap_or_default();
        if radio.is_on(&file) == on {
            return;
        }
        if let Err(e) = self.bus.tell_network_manager(radio, on).await {
            tracing::warn!("NetworkManager doesn't know about {}: {e}", sort.name());
        }
    }
}

/// Whether the kernel lists a switch of this sort that isn't there yet.
fn somebody_new(places: &Places, sort: Sort, there: &dyn Fn(u32) -> bool) -> bool {
    let is_new = |folder: &Path| {
        let name = folder.file_name()?.to_str()?;
        let number = name.strip_prefix("rfkill")?.parse().ok()?;
        let named = std::fs::read_to_string(folder.join("type")).ok()?;
        Some(named.trim_end() == sort.name() && !there(number))
    };
    let folders = std::fs::read_dir(&places.listed).into_iter().flatten();
    let mut folders = folders.flatten().map(|folder| folder.path());
    folders.any(|folder| is_new(&folder) == Some(true))
}
