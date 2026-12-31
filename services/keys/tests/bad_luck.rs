//! Days of bad luck, one after the other: a power cut, a full disk, a password that was changed here, by root, or in an older Doma, an update in
//! the middle of it. **What somebody was told is saved is there afterwards, and one of the passwords that the account had always opens it.**
//!
//! With another [`STORIES`], it tries others. On 31 December 2026, 396 of them went well.

mod common;
use common::*;
use doma_keys::*;
use doma_keys_service::service::{Service, Typer};
use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::Arc;

/// By their seeds. One process has room for forty: the made-up guards of all of them stay open.
const STORIES: std::ops::Range<u64> = 0..4;

/// Always the same for the same seed.
struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: u64) -> u64 {
        let next = self.0.wrapping_mul(6_364_136_223_846_793_005);
        self.0 = next.wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) % sides
    }
}

struct Story {
    computer: Pc,
    service: Arc<Service>,
    /// What the account has had, the last one at the end.
    passwords: Vec<String>,
    /// What the disk with the accounts has.
    on_disk: String,
    /// It was open with this password of the account, and the disk had room.
    is_settled: bool,
    is_full: bool,
    /// Every login that somebody was told is saved.
    saved: BTreeMap<Id, String>,
    number: u32,
    seed: u64,
}

impl Story {
    fn new(seed: u64) -> Story {
        let computer = Pc::new();
        let service = computer.service();
        Story {
            computer,
            service,
            passwords: vec!["amber".into()],
            on_disk: "amber".into(),
            is_settled: false,
            is_full: false,
            saved: BTreeMap::new(),
            number: 0,
            seed,
        }
    }

    fn says(&self, what: &str) {
        println!("{}: {what}", self.seed);
    }

    fn password(&self) -> String {
        self.passwords.last().unwrap().clone()
    }

    fn state(&self) -> State {
        self.service.status().state
    }

    fn gets_full(&mut self, full: bool) {
        self.is_full = full;
        let mut folders = vec![self.computer.path("")];
        while let Some(folder) = folders.pop() {
            let mode = if full { 0o500 } else { 0o700 };
            fs::set_permissions(&folder, fs::Permissions::from_mode(mode)).unwrap();
            let inside = fs::read_dir(&folder).unwrap().flatten();
            let paths = inside.map(|one| one.path());
            folders.extend(paths.filter(|path: &PathBuf| path.is_dir()));
        }
    }

    fn saves(&mut self) {
        self.number += 1;
        let value = format!("value-{}", self.number);
        let entry = NewEntry::login(
            &format!("Site {}", self.number),
            &format!("https://{}.example", self.number),
            "sam",
            Secret::new(&value),
        );
        let keep = Request::Keep {
            entry,
            replaces: false,
        };
        match ask(&self.service, Role::Window, keep) {
            Ok(Reply::Kept(kept)) => {
                self.saved.insert(kept.id, value);
            }
            Err(Refusal::Locked) => assert_ne!(self.state(), State::Open),
            Err(Refusal::Other(_)) if self.is_full => {}
            other => panic!("{other:?}"),
        }
    }

    /// Whoever is asked for the password from before knows those that the account had.
    fn is_let_in(&mut self, state: State) {
        self.says(&format!("  {state:?}"));
        match state {
            State::Open => {}
            State::OtherPassword => {
                assert!(!self.is_settled, "the right password didn't open it");
                let mut earlier = self.passwords.iter().rev();
                let opens = |password: &&String| {
                    self.service.unlock(Typer::Window, password.as_bytes()) == State::Open
                };
                let opened = earlier.find(opens);
                assert!(opened.is_some(), "locked out: {:?}", self.service.status());
                self.says(&format!("  opened with {opened:?}"));
            }
            State::New if self.is_full && self.saved.is_empty() => return,
            state => panic!("{state:?} {:?}", self.service.status()),
        }
        for (id, value) in &self.saved {
            let shown = show(&self.service, id, field::PASSWORD);
            // The window shows twenty a minute.
            if shown != Err(Refusal::TooOften) {
                assert_eq!(shown.as_ref(), Ok(value));
            }
        }
        self.is_settled |= !self.is_full;
    }

    fn signs_in(&mut self) {
        let state = sign_in(&self.service, &self.password());
        self.is_let_in(state);
    }

    /// Without a word to the service, because it doesn't run, or with one.
    fn another_password(&mut self, is_told: bool, is_on_disk: bool) {
        let password = format!("password {}", self.passwords.len());
        let was_open = self.state() == State::Open;
        self.passwords.push(password.clone());
        if is_told {
            self.service.changed(password.as_bytes());
        }
        if is_on_disk {
            self.on_disk = password;
        }
        self.is_settled &= is_told && was_open && !self.is_full;
    }

    /// The memory is gone, and the account has what is on the disk.
    fn restarts(&mut self) {
        let before = self.password();
        if before != self.on_disk {
            // The account has the one from before again.
            let on_disk = self.on_disk.clone();
            self.passwords.push(on_disk);
        }
        self.service = self.computer.restarts();
    }

    fn goes_on(&mut self, dice: &mut Dice) {
        match dice.roll(20) {
            0..=4 => {
                self.says("saves something");
                self.saves();
            }
            5..=6 => {
                self.says("passwd");
                self.another_password(true, true);
            }
            7 => {
                self.says("passwd, and a power cut");
                self.another_password(true, false);
                self.restarts();
                self.signs_in();
            }
            8 => {
                self.says("another password in an older Doma");
                self.restarts();
                self.another_password(false, true);
                self.restarts();
                self.signs_in();
            }
            9..=10 => {
                self.says("locks");
                self.service.lock();
            }
            11..=13 => {
                self.says("unlocks the screen");
                let state = self
                    .service
                    .unlock(Typer::Screen, self.password().as_bytes());
                self.is_let_in(state);
            }
            14 => {
                self.says("signs out and in");
                self.service.signed_out();
                self.signs_in();
            }
            15 => {
                self.says("a restart");
                self.on_disk = self.password();
                self.restarts();
                self.signs_in();
            }
            16 => {
                self.says("an update of the service");
                self.service = self.computer.service();
            }
            17 => {
                self.says("the disk gets full");
                self.gets_full(true);
            }
            _ => {
                self.says("there is room again");
                self.gets_full(false);
            }
        }
    }
}

fn story(seed: u64) {
    let mut dice = Dice(seed);
    let mut story = Story::new(seed);
    story.signs_in();
    for _ in 0..25 {
        story.goes_on(&mut dice);
    }
    story.says("the end");
    story.gets_full(false);
    let state = story
        .service
        .unlock(Typer::Screen, story.password().as_bytes());
    story.is_let_in(state);
    story.on_disk = story.password();
    story.restarts();
    let state = sign_in(&story.service, &story.password());
    assert_eq!(state, State::Open, "it is settled by now");
    story.is_let_in(state);
}

#[test]
fn days_of_bad_luck_lose_nothing_and_lock_nobody_out() {
    if rustix::process::getuid().is_root() {
        return;
    }
    std::thread::scope(|scope| {
        for first in 0..4 {
            scope.spawn(move || STORIES.skip(first).step_by(4).for_each(story));
        }
    });
}
