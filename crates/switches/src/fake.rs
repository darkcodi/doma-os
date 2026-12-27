//! Does with switches what the kernel does (`net/rfkill` in Linux 6.18), for tests.

use crate::{ADDED, CHANGE_ALL, CHANGED, GONE, Line, Sort, Switch, at_once};
use rustix::event::{PollFd, PollFlags, poll};
use rustix::fs::{CWD, Mode, mkfifoat};
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use tokio::sync::watch;

/// The switches by their numbers.
pub type Switches = BTreeMap<u32, (Sort, Switch)>;

/// Two pipes in place of `/dev/rfkill`, because one can't be both ends, and a folder in place of `/sys/class/rfkill`. The
/// pipe has the events for one reader, from the beginning.
pub struct Kernel {
    folder: PathBuf,
    inside: Arc<Mutex<Inside>>,
}

struct Inside {
    events: File,
    wishes: File,
    listed: PathBuf,
    switches: Switches,
    /// What tests see of them. It is told last, as with the real kernel: whoever sees a change can also read its event.
    seen: watch::Sender<Switches>,
    next: u32,
    /// Whether each sort was turned off last. A new switch is turned like that, and a key turns it around.
    off: [bool; Sort::EACH.len()],
}

impl Kernel {
    /// Puts everything into this folder.
    pub fn new(folder: &Path) -> io::Result<Kernel> {
        // Both ways, so that no end is ever missing.
        let pipe = |name: &str| {
            let place = folder.join(name);
            mkfifoat(CWD, &place, Mode::RUSR | Mode::WUSR)?;
            at_once().read(true).write(true).open(place)
        };
        let wishes = pipe("wishes")?;
        let news = wishes.try_clone()?;
        let inside = Arc::new(Mutex::new(Inside {
            events: pipe("events")?,
            wishes,
            listed: folder.join("listed"),
            switches: Switches::new(),
            seen: watch::Sender::default(),
            next: 0,
            off: [false; Sort::EACH.len()],
        }));
        let kernel = Kernel {
            folder: folder.to_owned(),
            inside,
        };
        fs::create_dir(kernel.listed())?;
        // It ends with the test.
        let inside = Arc::clone(&kernel.inside);
        std::thread::spawn(move || {
            while poll(&mut [PollFd::new(&news, PollFlags::IN)], None).is_ok() {
                drop(now(&inside));
            }
        });
        Ok(kernel)
    }

    pub fn events(&self) -> PathBuf {
        self.folder.join("events")
    }

    pub fn wishes(&self) -> PathBuf {
        self.folder.join("wishes")
    }

    pub fn listed(&self) -> PathBuf {
        self.folder.join("listed")
    }

    pub fn switches(&self) -> watch::Receiver<Switches> {
        now(&self.inside).seen.subscribe()
    }

    /// Adds a switch and returns its number. Some have a memory of their own, such as the one of a ThinkPad: whether it was on.
    pub fn add(&self, sort: Sort, memory: Option<bool>) -> u32 {
        let mut inside = now(&self.inside);
        let number = inside.next;
        inside.next += 1;
        let place = inside.listed.join(format!("rfkill{number}"));
        fs::create_dir(&place).expect("the folder of a switch");
        fs::write(place.join("type"), format!("{}\n", sort.name())).expect("the sort of a switch");
        let soft = memory == Some(false);
        let switch = Switch { soft, hard: false };
        if memory.is_some() {
            // The others follow it, and that is told first.
            inside.turn(sort, soft);
        }
        inside.switches.insert(number, (sort, switch));
        inside.tell(number, ADDED);
        if memory.is_none() {
            let off = inside.off[sort as usize];
            inside.set(number, |switch| switch.soft = off);
        }
        inside.show();
        number
    }

    /// Takes a switch away.
    pub fn remove(&self, number: u32) {
        let mut inside = now(&self.inside);
        fs::remove_dir_all(inside.listed.join(format!("rfkill{number}"))).expect("no such switch");
        inside.tell(number, GONE);
        inside.switches.remove(&number);
        inside.show();
    }

    /// Somebody presses the key for this sort.
    pub fn press(&self, sort: Sort) {
        let mut inside = now(&self.inside);
        let off = !inside.off[sort as usize];
        inside.turn(sort, off);
        inside.show();
    }

    /// Somebody moves a switch on the outside of the computer.
    pub fn block(&self, number: u32, hard: bool) {
        let mut inside = now(&self.inside);
        inside.set(number, |switch| switch.hard = hard);
        inside.show();
    }
}

impl Inside {
    /// Does what somebody has asked for.
    fn grant(&mut self) {
        let mut line = Line::default();
        while (&self.wishes).read_exact(&mut line).is_ok() {
            let [.., sort, what, off, _] = line;
            assert_eq!(what, CHANGE_ALL, "nobody turns a single switch");
            self.turn(Sort::EACH[usize::from(sort)], off != 0);
            self.show();
        }
    }

    fn turn(&mut self, sort: Sort, off: bool) {
        match sort {
            Sort::All => self.off = [off; Sort::EACH.len()],
            _ => self.off[sort as usize] = off,
        }
        for (number, (one, _)) in self.switches.clone() {
            if sort == Sort::All || sort == one {
                self.set(number, |switch| switch.soft = off);
            }
        }
    }

    fn set(&mut self, number: u32, change: impl FnOnce(&mut Switch)) {
        let (_, switch) = self.switches.get_mut(&number).expect("no such switch");
        let before = *switch;
        change(switch);
        if *switch != before {
            self.tell(number, CHANGED);
        }
    }

    fn tell(&mut self, number: u32, what: u8) {
        let (sort, switch) = self.switches[&number];
        let [a, b, c, d] = number.to_ne_bytes();
        let (soft, hard) = (switch.soft.into(), switch.hard.into());
        let line: Line = [a, b, c, d, sort as u8, what, soft, hard];
        self.events.write_all(&line).expect("the pipe is there");
    }

    fn show(&self) {
        self.seen.send_replace(self.switches.clone());
    }
}

/// The real one does what it is asked before it answers, so nothing here overtakes a wish.
fn now(inside: &Mutex<Inside>) -> MutexGuard<'_, Inside> {
    let mut inside = inside.lock().unwrap_or_else(|e| e.into_inner());
    inside.grant();
    inside
}
