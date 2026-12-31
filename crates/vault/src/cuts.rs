//! The power fails after each file that an operation writes, one after the other. Afterwards the computer starts again with what is on the
//! disk, and nothing may be lost or closed.

use crate::entry::{Entry, Stamp};
use crate::{Access, Asked, Drawer, Files, RecoveryKey, Vault, VaultKey, twice};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, LazyLock};
use zeroize::Zeroizing;

const START: u64 = 1_800_000_000_000;

/// What only one computer has, on its disk as the service does it.
struct OwnDisk {
    folder: PathBuf,
    key: VaultKey,
}

impl OwnDisk {
    fn at(folder: PathBuf) -> OwnDisk {
        let key = VaultKey::from_bytes(Zeroizing::new([7; 32]));
        OwnDisk { folder, key }
    }
}

impl Drawer for OwnDisk {
    fn read(&self, name: &str) -> io::Result<Option<Zeroizing<Vec<u8>>>> {
        let whole = twice::look(&self.folder, name, |file| self.key.open(name, file).ok())?;
        Ok(whole.map(|whole| {
            whole.mend(&self.folder);
            whole.content
        }))
    }

    fn write(&self, name: &str, content: &[u8]) -> io::Result<()> {
        let file = self.key.seal(name, content).unwrap();
        twice::write(&self.folder, name, &file, |file| {
            self.key.open(name, file).is_ok()
        })
    }
}

pub(crate) struct Computer {
    folder: PathBuf,
    own: Arc<OwnDisk>,
    name: &'static str,
}

impl Computer {
    pub(crate) fn new(dir: &Path, name: &'static str) -> Computer {
        let computer = Computer {
            folder: dir.join(name),
            own: Arc::new(OwnDisk::at(dir.join(format!("only {name}")))),
            name,
        };
        drop(computer.begin());
        computer
    }

    pub(crate) fn begin(&self) -> Vault {
        Vault::begin(&self.folder, self.own.clone(), self.name).unwrap()
    }

    /// The same disk once more.
    fn copy(&self, to: &Path) -> Computer {
        let own = OwnDisk::at(to.join(format!("only {}", self.name)));
        copy(&self.own.folder, &own.folder);
        let folder = to.join(self.name);
        copy(&self.folder, &folder);
        Computer {
            folder,
            own: Arc::new(own),
            name: self.name,
        }
    }

    /// The disk damages the first copy of everything that is there twice, or the second one.
    fn is_damaged(&self, first: bool) {
        let mut folders = vec![self.own.folder.join("second"), self.folder.join("second")];
        while let Some(folder) = folders.pop() {
            for file in std::fs::read_dir(folder).into_iter().flatten().flatten() {
                let path = file.path();
                let of = path.to_str().unwrap().replacen("/second/", "/", 1);
                let is_leftover = file.file_name().to_string_lossy().starts_with('.');
                match path.is_dir() {
                    true => folders.push(path),
                    // The list opens nothing. It comes from what both sides had last.
                    false if is_leftover || of.ends_with("keys.toml") => {}
                    // Before the first one of all has its place, there is only this one.
                    false if !Path::new(&of).exists() => {}
                    false if first => std::fs::write(of, "damaged").unwrap(),
                    false => std::fs::write(path, "damaged").unwrap(),
                }
            }
        }
    }
}

fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for file in std::fs::read_dir(from).unwrap().flatten() {
        let to = to.join(file.file_name());
        match file.file_type().unwrap().is_dir() {
            true => copy(&file.path(), &to),
            false => drop(std::fs::copy(file.path(), to).unwrap()),
        }
    }
}

fn add(vault: &mut Vault, title: &str) -> String {
    let at = Stamp {
        time: START,
        by: vault.computer().into(),
    };
    let mut entry = Entry::new("login", at.clone());
    entry.set("title", Some(title), at.clone());
    entry.set("password", Some(title), at);
    vault.add(entry).unwrap()
}

/// Both computers exchange until nothing is left to say, and then both have exactly these.
fn comes_together(pc: &mut Vault, laptop: &mut Vault, mut there: Files, titles: &[&str]) {
    for _ in 0..6 {
        for vault in [&mut *pc, &mut *laptop] {
            vault.take_in(&there, START + 9).unwrap();
            if let Some(files) = vault.to_send(&there, START + 9).unwrap() {
                vault.sent(&files).unwrap();
                there = files;
            }
        }
    }
    for vault in [&*pc, &*laptop] {
        let mut found: Vec<&str> = vault
            .entries()
            .filter_map(|(_, entry)| entry.get("title"))
            .collect();
        found.sort_unstable();
        assert_eq!(found, titles, "{}", vault.computer());
        assert_eq!(vault.unreadable(), 0);
        assert!(vault.is_together().unwrap(), "{}", vault.computer());
    }
}

/// Runs `act` on copies of this computer, with a cut after one file, after two and so on, until it gets through. `then` looks at what is
/// there afterwards.
fn cut_everywhere(
    start: &Computer,
    act: impl Fn(&mut Vault) -> crate::Result<()> + Sync,
    then: impl Fn(&Computer, bool) + Sync,
) {
    // Each thread has a power cut of its own.
    const NEVER: u32 = 150;
    let end = AtomicU32::new(NEVER);
    std::thread::scope(|scope| {
        for first in 0..4 {
            let (end, act, then) = (&end, &act, &then);
            scope.spawn(move || {
                let mut files = first;
                while files < end.load(Ordering::Relaxed) {
                    if cut_after(files, start, act, then) {
                        end.fetch_min(files, Ordering::Relaxed);
                    }
                    files += 4;
                }
            });
        }
    });
    assert!(end.into_inner() < NEVER, "it never ends");
}

/// Whether nothing was cut any more.
fn cut_after(
    files: u32,
    start: &Computer,
    act: impl Fn(&mut Vault) -> crate::Result<()>,
    then: impl Fn(&Computer, bool),
) -> bool {
    let dir = tempfile::tempdir().unwrap();
    let computer = start.copy(dir.path());
    let mut vault = computer.begin();
    doma_secrets::stops::after(Some(files));
    let done = act(&mut vault);
    doma_secrets::stops::after(None);
    drop(vault);
    // It can have worked although the last files weren't in their places: the next start puts them there.
    let was_cut = doma_secrets::stops::has_failed();
    // At any moment, one of the two is enough.
    match files % 3 {
        1 => computer.is_damaged(true),
        2 => computer.is_damaged(false),
        _ => {}
    }
    then(&computer, done.is_ok());
    if !was_cut {
        done.unwrap();
        assert!(files > 1, "it writes something");
    }
    !was_cut
}

pub(crate) static WORDS: LazyLock<RecoveryKey> = LazyLock::new(RecoveryKey::generate);

/// Two computers with one entry each and a set in the repository.
pub(crate) fn two(dir: &Path) -> (Computer, Computer, Files) {
    let (pc, laptop) = (Computer::new(dir, "pc"), Computer::new(dir, "laptop"));
    let mut vault = pc.begin();
    vault.set_words(&WORDS, START).unwrap();
    add(&mut vault, "GitHub");
    add(&mut vault, "Router");
    let there = vault.to_send(&Files::new(), START).unwrap().unwrap();
    vault.sent(&there).unwrap();
    let mut other = laptop.begin();
    other.enter(Some(&WORDS), &there, START).unwrap();
    let there = other.to_send(&there, START).unwrap().unwrap();
    other.sent(&there).unwrap();
    vault.take_in(&there, START).unwrap();
    (pc, laptop, there)
}

#[test]
fn the_first_beginning() {
    for files in 0..9 {
        let dir = tempfile::tempdir().unwrap();
        let own = Arc::new(OwnDisk::at(dir.path().join("only pc")));
        let folder = dir.path().join("pc");
        doma_secrets::stops::after(Some(files));
        let begun = Vault::begin(&folder, own.clone(), "pc").and_then(|mut vault| {
            let at = Stamp {
                time: START,
                by: "pc".into(),
            };
            vault.add(Entry::new("login", at))
        });
        doma_secrets::stops::after(None);
        // Whoever was told that it is saved finds it again.
        let after = Vault::begin(&folder, own, "pc").unwrap();
        assert_eq!(after.entries().count(), usize::from(begun.is_ok()));
        assert_eq!(after.unreadable(), 0);
        if begun.is_ok() {
            return;
        }
    }
    panic!("it never ends");
}

#[test]
fn typing_the_words() {
    let dir = tempfile::tempdir().unwrap();
    let pc = Computer::new(dir.path(), "pc");
    add(&mut pc.begin(), "GitHub");
    cut_everywhere(
        &pc,
        |vault| vault.set_words(&WORDS, START),
        |computer, is_done| {
            let mut vault = computer.begin();
            assert_eq!(vault.entries().count(), 1);
            if vault.access().unwrap() == Access::NotSetUp {
                assert!(!is_done);
                vault.set_words(&WORDS, START).unwrap();
            } else if !is_done {
                // Typed once more, they finish it.
                vault.vouch(&WORDS, START).unwrap();
            }
            let there = vault.to_send(&Files::new(), START).unwrap().unwrap();
            let set = crate::Set::open(&there, &WORDS).unwrap();
            assert!(set.is_vouched && set.count() == 1);
        },
    );
}

#[test]
fn coming_in_with_the_words() {
    let dir = tempfile::tempdir().unwrap();
    let (pc, _, there) = two(dir.path());
    let new = Computer::new(dir.path(), "new");
    add(&mut new.begin(), "Own");
    cut_everywhere(
        &new,
        |vault| vault.enter(Some(&WORDS), &there, START + 5).map(drop),
        |computer, is_done| {
            let mut vault = computer.begin();
            // What it had before is there in any case.
            let own = |(_, entry): (&str, &Entry)| entry.get("title") == Some("Own");
            assert!(vault.entries().any(own));
            if !is_done {
                vault.enter(Some(&WORDS), &there, START + 6).unwrap();
            }
            let dir = tempfile::tempdir().unwrap();
            let pc = pc.copy(dir.path());
            let titles = ["GitHub", "Own", "Router"];
            comes_together(&mut pc.begin(), &mut vault, there.clone(), &titles);
        },
    );
}

/// The files that only this computer has are gone, and the words open the set again. **Whenever that is cut off, the next start has the entries,
/// or it asks for the words once more.** It never opens without them.
#[test]
fn opening_it_again_with_the_words() {
    let dir = tempfile::tempdir().unwrap();
    let (pc, laptop, there) = two(dir.path());
    for files in 0..60 {
        let dir = tempfile::tempdir().unwrap();
        let computer = Computer {
            own: Arc::new(OwnDisk::at(dir.path().join("nothing left"))),
            ..pc.copy(dir.path())
        };
        let again = || {
            let own = computer.own.clone();
            Vault::again(&computer.folder, own, "pc", &WORDS, START + 5)
        };
        doma_secrets::stops::after(Some(files));
        let is_done = again().is_ok();
        doma_secrets::stops::after(None);
        let mut vault = match Vault::begin(&computer.folder, computer.own.clone(), "pc") {
            Err(crate::Error::Damaged) if !is_done => again().unwrap(),
            begun => begun.unwrap(),
        };
        let found = (vault.entries().count(), vault.unreadable());
        assert_eq!(found, (2, 0), "after {files} files");
        let titles = ["GitHub", "Router"];
        let mut laptop = laptop.copy(dir.path()).begin();
        comes_together(&mut vault, &mut laptop, there.clone(), &titles);
        if is_done {
            assert!(files > 1, "it writes something");
            return;
        }
    }
    panic!("it never ends");
}

#[test]
fn removing_a_computer() {
    let dir = tempfile::tempdir().unwrap();
    let (pc, laptop, there) = two(dir.path());
    let third = Computer::new(dir.path(), "third");
    let mut vault = third.begin();
    vault.enter(Some(&WORDS), &there, START).unwrap();
    let there = vault.to_send(&there, START).unwrap().unwrap();
    vault.sent(&there).unwrap();
    pc.begin().take_in(&there, START).unwrap();
    for with_words in [false, true] {
        let words = with_words.then_some(&*WORDS);
        cut_everywhere(
            &pc,
            |vault| vault.remove_computer("laptop", words, START + 5),
            |computer, is_done| {
                let mut vault = computer.begin();
                let is_gone = !vault.computers().unwrap().contains(&"laptop".to_owned());
                assert!(is_gone || !is_done);
                assert_eq!(vault.removed().len(), usize::from(is_gone));
                if !is_gone {
                    vault.remove_computer("laptop", None, START + 5).unwrap();
                }
                add(&mut vault, "New");
                let dir = tempfile::tempdir().unwrap();
                let (laptop, third) = (laptop.copy(dir.path()), third.copy(dir.path()));
                let titles = ["GitHub", "New", "Router"];
                comes_together(&mut vault, &mut third.begin(), there.clone(), &titles);
                // The laptop gets nothing of it.
                let now = vault.to_send(&Files::new(), START + 9).unwrap().unwrap();
                let mut laptop = laptop.begin();
                laptop.take_in(&now, START + 9).unwrap();
                assert_eq!(laptop.entries().count(), 2);
                assert_eq!(laptop.to_send(&now, START + 9).unwrap(), None);
            },
        );
    }
}

/// The owner has clicked on both screens.
#[test]
fn coming_in_with_a_code() {
    let dir = tempfile::tempdir().unwrap();
    let (pc, _, there) = two(dir.path());
    let new = Computer::new(dir.path(), "new");
    let mut vault = new.begin();
    add(&mut vault, "Own");
    let (asking, files) = vault.ask(&there).unwrap();
    let mut other = pc.begin();
    other.take_in(&files, START + 1).unwrap();
    let asks = other.asking().unwrap();
    other.allow(&asks[0], START + 1).unwrap();
    let there = other.to_send(&files, START + 1).unwrap().unwrap();
    other.sent(&there).unwrap();
    drop((vault, other));
    let comes_in = |vault: &mut Vault| {
        assert_eq!(vault.asked(&there, Some(&asking.code))?, Asked::LetIn);
        vault.enter(None, &there, START + 5).map(drop)
    };
    cut_everywhere(&new, comes_in, |computer, is_done| {
        let mut vault = computer.begin();
        let own = |(_, entry): (&str, &Entry)| entry.get("title") == Some("Own");
        assert!(vault.entries().any(own));
        if !is_done {
            comes_in(&mut vault).unwrap();
        }
        let dir = tempfile::tempdir().unwrap();
        let pc = pc.copy(dir.path());
        let titles = ["GitHub", "Own", "Router"];
        comes_together(&mut pc.begin(), &mut vault, there.clone(), &titles);
    });
}

/// A new laptop has the name of the stolen one. The setup of the new one has done that part, and the first sign-in goes on with it.
#[test]
fn taking_the_place_of_another_one() {
    let dir = tempfile::tempdir().unwrap();
    let (pc, laptop, there) = two(dir.path());
    let mut vault = laptop.begin();
    vault.note_own_key("ssh-ed25519 AAAAstolen", START).unwrap();
    let there = vault.to_send(&there, START).unwrap().unwrap();
    pc.begin().take_in(&there, START).unwrap();
    let new = dir.path().join("new");
    std::fs::create_dir(&new).unwrap();
    let new = Computer::new(&new, "laptop");
    let looks = |computer: &Computer, vault: &mut Vault| {
        assert!(vault.took_a_place());
        vault
            .note_own_key("ssh-ed25519 AAAAnew", START + 7)
            .unwrap();
        vault.was_lost(START + 8).unwrap();
        let removed = vault.removed();
        assert_eq!(removed[0].line.as_deref(), Some("ssh-ed25519 AAAAstolen"));
        assert!(!vault.took_a_place());
        let dir = tempfile::tempdir().unwrap();
        let pc = pc.copy(dir.path());
        assert_eq!(computer.name, "laptop");
        let titles = ["GitHub", "Router"];
        comes_together(&mut pc.begin(), vault, there.clone(), &titles);
    };
    let enters = |vault: &mut Vault| vault.enter(Some(&WORDS), &there, START + 5).map(drop);
    cut_everywhere(&new, enters, |computer, is_done| {
        let mut vault = computer.begin();
        if !is_done {
            enters(&mut vault).unwrap();
        }
        looks(computer, &mut vault);
    });

    let setup = dir.path().join("setup");
    std::fs::create_dir(&setup).unwrap();
    let setup = Computer::new(&setup, "laptop");
    let mut vault = setup.begin();
    enters(&mut vault).unwrap();
    let leaves = || vault.leaves(&*setup.own, START + 5).unwrap();
    let arrives = |vault: &mut Vault| vault.arrives(leaves(), START + 6);
    cut_everywhere(&new, arrives, |computer, _| {
        let mut vault = computer.begin();
        // The file is still there, also if everything of it is in.
        arrives(&mut vault).unwrap();
        looks(computer, &mut vault);
    });
}

/// Another paper.
#[test]
fn changing_the_words() {
    let dir = tempfile::tempdir().unwrap();
    let (pc, laptop, there) = two(dir.path());
    let other = RecoveryKey::generate();
    cut_everywhere(
        &pc,
        |vault| vault.change_words(&other, START + 5),
        |computer, is_done| {
            let mut vault = computer.begin();
            let counts = vault.recovery_id().unwrap();
            assert!(counts == Some(other.id()) || !is_done && counts == Some(WORDS.id()));
            if !is_done {
                vault.change_words(&other, START + 6).unwrap();
            }
            let dir = tempfile::tempdir().unwrap();
            let mut laptop = laptop.copy(dir.path()).begin();
            let titles = ["GitHub", "Router"];
            comes_together(&mut vault, &mut laptop, there.clone(), &titles);
            let now = laptop.to_send(&Files::new(), START + 9).unwrap().unwrap();
            let set = crate::Set::open(&now, &other).unwrap();
            assert!(set.is_vouched && set.count() == 2);
            assert!(crate::Set::open(&now, &WORDS).is_err());
        },
    );
}

/// The laptop hears that there is another key, and seals everything anew.
#[test]
fn hearing_of_another_key() {
    let dir = tempfile::tempdir().unwrap();
    let (pc, laptop, there) = two(dir.path());
    let mut vault = pc.begin();
    let other = RecoveryKey::generate();
    vault.change_words(&other, START + 1).unwrap();
    add(&mut vault, "New");
    let there = vault.to_send(&there, START + 2).unwrap().unwrap();
    vault.sent(&there).unwrap();
    drop(vault);
    add(&mut laptop.begin(), "Laptop");
    cut_everywhere(
        &laptop,
        |vault| vault.take_in(&there, START + 3).map(drop),
        |computer, _| {
            let mut vault = computer.begin();
            let titles: Vec<_> = vault
                .entries()
                .map(|(_, entry)| entry.get("title"))
                .collect();
            assert!(
                titles.len() >= 3,
                "{titles:?}, {} closed",
                vault.unreadable()
            );
            let dir = tempfile::tempdir().unwrap();
            let pc = pc.copy(dir.path());
            let titles = ["GitHub", "Laptop", "New", "Router"];
            comes_together(&mut pc.begin(), &mut vault, there.clone(), &titles);
        },
    );
}

/// Two entries become one.
#[test]
fn becoming_one() {
    let dir = tempfile::tempdir().unwrap();
    let (pc, laptop, there) = two(dir.path());
    let twice = |vault: &mut Vault, name: &str, time: u64| {
        let at = Stamp {
            time,
            by: vault.computer().into(),
        };
        let mut entry = Entry::new("project", at.clone());
        entry.set("title", Some("shop"), at.clone());
        entry.set("from", Some("project:/home/sam/shop"), at.clone());
        entry.set(&format!("env/{name}"), Some(name), at);
        vault.add(entry).unwrap();
    };
    let mut vault = laptop.begin();
    twice(&mut vault, "LAPTOP", START + 1);
    let there = vault.to_send(&there, START + 1).unwrap().unwrap();
    vault.sent(&there).unwrap();
    drop(vault);
    twice(&mut pc.begin(), "PC", START + 2);
    cut_everywhere(
        &pc,
        |vault| vault.take_in(&there, START + 3).map(drop),
        |computer, _| {
            let mut vault = computer.begin();
            let dir = tempfile::tempdir().unwrap();
            let mut laptop = laptop.copy(dir.path()).begin();
            let titles = ["GitHub", "Router", "shop"];
            comes_together(&mut vault, &mut laptop, there.clone(), &titles);
            for vault in [&vault, &laptop] {
                let shop = |entry: &Entry| entry.get("title") == Some("shop");
                let (_, shop) = vault.entries().find(|(_, entry)| shop(entry)).unwrap();
                assert!(shop.get("env/PC").is_some() && shop.get("env/LAPTOP").is_some());
            }
        },
    );
}

/// **Import…** says that all of it comes in or nothing does.
#[test]
fn bringing_many_in_at_once() {
    use doma_keys::{NewEntry, Secret, field};
    let dir = tempfile::tempdir().unwrap();
    let pc = Computer::new(dir.path(), "pc");
    let login = |number: usize, password: &str| {
        NewEntry::login(&format!("Site {number}"), "", "sam", Secret::new(password))
            .with(field::FROM, &format!("1password:v/{number}"))
    };
    let first = [login(0, "one")];
    pc.begin().import(&first, START).unwrap();
    let file: Vec<NewEntry> = (0..8).map(|number| login(number, "two")).collect();
    cut_everywhere(
        &pc,
        |vault| vault.import(&file, START + 1).map(drop),
        |computer, is_done| {
            // As a power cut leaves it that comes before the first file is in its place.
            let some = computer.folder.join("entries/0");
            std::fs::create_dir_all(&some).unwrap();
            std::fs::write(some.join(".123.new"), "half").unwrap();
            let vault = computer.begin();
            let passwords = vault.entries().map(|(_, entry)| entry.get("password"));
            let passwords: Vec<_> = passwords.collect();
            let is_all = passwords == [Some("two"); 8];
            assert!(
                is_all || !is_done && passwords == [Some("one")],
                "{passwords:?}"
            );
            assert!(!computer.folder.join(".on-their-way").exists());
            // And nothing half written is left.
            for folder in std::fs::read_dir(computer.folder.join("entries")).unwrap() {
                let files = std::fs::read_dir(folder.unwrap().path()).unwrap();
                let mut names = files.map(|file| file.unwrap().file_name());
                assert!(names.all(|name| !name.to_string_lossy().starts_with('.')));
            }
        },
    );
}

/// The PC lets in a laptop that has the name of the one before. That one must not go on reading, whatever happens.
#[test]
fn letting_in_the_next_one_with_the_same_name() {
    let dir = tempfile::tempdir().unwrap();
    let (pc, laptop, there) = two(dir.path());
    let new = dir.path().join("new");
    std::fs::create_dir(&new).unwrap();
    let new = Computer::new(&new, "laptop");
    let (asking, files) = new.begin().ask(&there).unwrap();
    pc.begin().take_in(&files, START + 1).unwrap();
    cut_everywhere(
        &pc,
        |vault| {
            let asks = vault.asking()?;
            vault.allow(&asks[0], START + 5)
        },
        |computer, is_done| {
            let mut vault = computer.begin();
            if !is_done && let Some(ask) = vault.asking().unwrap().first() {
                // It can be the one before that is still on the list. The owner sees that by its digits.
                match ask.code == asking.code {
                    true => vault.allow(ask, START + 6).unwrap(),
                    false => vault.decline(ask).unwrap(),
                }
            }
            add(&mut vault, "New");
            let there = vault.to_send(&files, START + 7).unwrap().unwrap();
            vault.sent(&there).unwrap();
            let dir = tempfile::tempdir().unwrap();
            let mut old = laptop.copy(dir.path()).begin();
            old.take_in(&there, START + 8).unwrap();
            assert_eq!(old.entries().count(), 2);
            let key = &old.current.key;
            let mut entries = there.iter().filter(|(path, _)| crate::set::is_entry(path));
            assert!(entries.all(|(path, file)| key.open(path, file).is_err()));
            let dir = tempfile::tempdir().unwrap();
            let mut new = new.copy(dir.path()).begin();
            let came = new.asked(&there, Some(&asking.code)).unwrap();
            assert_eq!(came, Asked::LetIn);
            new.enter(None, &there, START + 8).unwrap();
            comes_together(&mut vault, &mut new, there, &["GitHub", "New", "Router"]);
        },
    );
}

fn titles(vault: &Vault) -> Vec<&str> {
    let titles = vault.entries().map(|(_, entry)| entry.get("title"));
    let mut titles: Vec<&str> = titles.flatten().collect();
    titles.sort_unstable();
    titles
}

/// **The disk is full, and nothing ends.** The program goes on with what it has in memory, and what somebody saves once there is room again has
/// to open after the next start. Until then, a start with a disk that is still full opens everything, too.
fn full_everywhere(start: &Computer, act: impl Fn(&mut Vault) -> crate::Result<()>) {
    let had: Vec<String> = titles(&start.begin()).into_iter().map(Into::into).collect();
    for files in 0.. {
        assert!(files < 60, "it never ends");
        let dir = tempfile::tempdir().unwrap();
        let computer = start.copy(dir.path());
        let mut vault = computer.begin();
        doma_secrets::stops::after(Some(files));
        let done = act(&mut vault);
        doma_secrets::stops::after(None);
        let was_full = doma_secrets::stops::has_failed();

        let dir = tempfile::tempdir().unwrap();
        let again = computer.copy(dir.path());
        doma_secrets::stops::after(Some(0));
        let opened = Vault::begin(&again.folder, again.own.clone(), again.name);
        doma_secrets::stops::after(None);
        let opened = opened.unwrap_or_else(|e| panic!("closed after {files} files: {e}"));
        let now = titles(&opened);
        assert!(had.iter().all(|title| now.contains(&title.as_str())));

        add(&mut vault, "After");
        // What waits since then must not get over this at the next start.
        let names: Vec<String> = vault.entries().map(|(name, _)| name.into()).collect();
        for name in &names {
            let newer = |entry: &mut Entry, at| entry.set("password", Some("newer"), at);
            vault.change(name, START + 90, newer).unwrap();
        }
        let now: Vec<String> = titles(&vault).into_iter().map(Into::into).collect();
        drop(vault);
        let vault = computer.begin();
        // There can be more, which it hadn't taken into its memory yet.
        for title in now {
            assert!(
                titles(&vault).contains(&title.as_str()),
                "{title} after {files} files"
            );
        }
        assert_eq!(vault.unreadable(), 0, "after {files} files");
        for name in &names {
            let now = vault.get(name).unwrap().get("password");
            assert_eq!(now, Some("newer"), "after {files} files");
        }
        if !was_full {
            done.unwrap();
            return;
        }
    }
}

#[test]
fn a_full_disk_while_a_computer_is_removed() {
    let dir = tempfile::tempdir().unwrap();
    let (pc, _, _) = two(dir.path());
    full_everywhere(&pc, |vault| {
        vault.remove_computer("laptop", None, START + 5)
    });
}

#[test]
fn a_full_disk_while_the_words_change() {
    let dir = tempfile::tempdir().unwrap();
    let (pc, _, _) = two(dir.path());
    let other = RecoveryKey::generate();
    full_everywhere(&pc, |vault| vault.change_words(&other, START + 5));
}

#[test]
fn a_full_disk_while_it_hears_of_another_key() {
    let dir = tempfile::tempdir().unwrap();
    let (pc, laptop, there) = two(dir.path());
    let mut vault = pc.begin();
    vault
        .change_words(&RecoveryKey::generate(), START + 1)
        .unwrap();
    add(&mut vault, "New");
    let there = vault.to_send(&there, START + 2).unwrap().unwrap();
    add(&mut laptop.begin(), "Laptop");
    full_everywhere(&laptop, |vault| vault.take_in(&there, START + 3).map(drop));
}

#[test]
fn a_full_disk_while_it_comes_in() {
    let dir = tempfile::tempdir().unwrap();
    let (_, _, there) = two(dir.path());
    let new = Computer::new(dir.path(), "new");
    add(&mut new.begin(), "Own");
    full_everywhere(&new, |vault| {
        vault.enter(Some(&WORDS), &there, START + 5).map(drop)
    });
}

#[test]
fn a_full_disk_while_many_come_in() {
    use doma_keys::{NewEntry, Secret, field};
    let dir = tempfile::tempdir().unwrap();
    let pc = Computer::new(dir.path(), "pc");
    let login = |number: usize, password: &str| {
        let title = format!("Site {number}");
        NewEntry::login(&title, "", "sam", Secret::new(password))
            .with(field::FROM, &format!("1password:v/{number}"))
    };
    let file = |password| (0..5).map(move |number| login(number, password));
    let first: Vec<NewEntry> = file("one").collect();
    pc.begin().import(&first, START).unwrap();
    let second: Vec<NewEntry> = file("two").collect();
    full_everywhere(&pc, |vault| vault.import(&second, START + 1).map(drop));
}

/// Some of the files of an import are in their places, and the others aren't. Then everything is sealed anew.
#[test]
fn another_key_after_an_import_that_broke_off_closes_nothing() {
    use doma_keys::{NewEntry, Secret};
    let dir = tempfile::tempdir().unwrap();
    let (pc, _, _) = two(dir.path());
    let login = |number| NewEntry::login(&format!("Site {number}"), "", "sam", Secret::new("x"));
    let file: Vec<NewEntry> = (0..4).map(login).collect();
    for files in 0..8 {
        let dir = tempfile::tempdir().unwrap();
        let computer = pc.copy(dir.path());
        let mut vault = computer.begin();
        doma_secrets::stops::after(Some(files));
        let done = vault.import(&file, START + 1);
        doma_secrets::stops::after(None);
        let count = vault.entries().count();
        assert_eq!(count, if done.is_ok() { 6 } else { 2 });
        let other = RecoveryKey::generate();
        vault.change_words(&other, START + 2).unwrap();
        drop(vault);
        let vault = computer.begin();
        assert_eq!((vault.entries().count(), vault.unreadable()), (count, 0));
    }
}
