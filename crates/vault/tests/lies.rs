//! Whoever has the repository mixes everything that was ever in it, and damages what they like. Nothing on this computer changes by that, and it
//! still opens. More seeds find more, at about a second for each. **What they find gets a test of its own.**

use doma_secrets::{Drawer, RecoveryKey};
use doma_vault::{Entry, Files, InMemory, Stamp, Vault};
use std::collections::BTreeMap;
use std::ops::Range;
use std::path::Path;
use std::sync::Arc;

const START: u64 = 1_800_000_000_000;
const LIST: &str = "secrets/keys.toml";

/// Always the same numbers for the same seed.
struct Random(u64);

impl Random {
    fn next(&mut self, below: usize) -> usize {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut one = self.0;
        one = (one ^ (one >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        one = (one ^ (one >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        ((one ^ (one >> 31)) % below.max(1) as u64) as usize
    }

    fn one<'a, T>(&mut self, all: &'a [T]) -> &'a T {
        &all[self.next(all.len())]
    }
}

struct Computer {
    name: &'static str,
    folder: tempfile::TempDir,
    own: Arc<InMemory>,
    vault: Vault,
}

impl Computer {
    fn new(name: &'static str) -> Computer {
        let (folder, own) = (tempfile::tempdir().unwrap(), Arc::<InMemory>::default());
        let vault = Vault::begin(&folder.path().join("vault"), own.clone(), name).unwrap();
        Computer {
            name,
            folder,
            own,
            vault,
        }
    }

    fn login(&mut self, title: &str, now: u64) {
        let at = Stamp {
            time: now,
            by: self.name.into(),
        };
        let mut entry = Entry::new("login", at.clone());
        entry.set("title", Some(title), at.clone());
        entry.set("password", Some(title), at);
        self.vault.add(entry).unwrap();
    }

    /// Takes this in, and says what is there afterwards.
    fn exchange(&mut self, there: &mut Files, now: u64) {
        self.vault.take_in(there, now).unwrap();
        if let Some(files) = self.vault.to_send(there, now).unwrap() {
            self.vault.sent(&files).unwrap();
            *there = files;
        }
    }

    fn passwords(&self) -> BTreeMap<String, Option<String>> {
        let entries = self.vault.entries();
        let all = entries.map(|(name, entry)| {
            let password = entry.get("password").map(Into::into);
            (name.to_owned(), password)
        });
        all.collect()
    }
}

fn lie(random: &mut Random, sets: &[Files], good: &Files) -> Files {
    let mut there = match random.next(3) {
        0 => random.one(sets).clone(),
        _ => good.clone(),
    };
    for _ in 0..=random.next(4) {
        let paths: Vec<String> = there.keys().cloned().collect();
        let important = [LIST, "secrets/vault.age", "mark"].map(String::from);
        let path = match random.next(2) {
            0 => random.one(&important).clone(),
            _ if paths.is_empty() => continue,
            _ => random.one(&paths).clone(),
        };
        let other = random.one(sets);
        match random.next(7) {
            0 => drop(there.remove(&path)),
            // From another time.
            1 => drop(
                other
                    .get(&path)
                    .map(|file| there.insert(path, file.clone())),
            ),
            // Under another name.
            2 => {
                let files: Vec<&Vec<u8>> = other.values().collect();
                if !files.is_empty() {
                    there.insert(path, (*random.one(&files)).clone());
                }
            }
            3 => {
                if let Some(file) = there.get_mut(&path).filter(|file| !file.is_empty()) {
                    let at = random.next(file.len());
                    file[at] ^= 1 << random.next(8);
                }
            }
            4 => {
                if let Some(file) = there.get_mut(&path) {
                    file.truncate(random.next(file.len()));
                }
            }
            // Lines of all the lists that there were.
            _ => {
                let text = |files: &Files| {
                    let list = files.get(LIST).cloned().unwrap_or_default();
                    String::from_utf8_lossy(&list).into_owned()
                };
                let (own, theirs) = (text(&there), text(other));
                let mut own: Vec<&str> = own.split('\n').collect();
                let theirs: Vec<&str> = theirs.split("\n\n").collect();
                match random.next(3) {
                    0 => drop(own.remove(random.next(own.len()))),
                    1 => {
                        let to = random.next(own.len());
                        let at = random.next(own.len());
                        own.swap(at, to);
                    }
                    // A computer with everything that belongs to it.
                    _ => own.extend(["", random.one(&theirs)]),
                }
                there.insert(LIST.into(), own.join("\n").into_bytes());
            }
        }
    }
    there
}

fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for file in std::fs::read_dir(from).unwrap().flatten() {
        let place = to.join(file.file_name());
        match file.path().is_dir() {
            true => copy(&file.path(), &place),
            false => drop(std::fs::copy(file.path(), place).unwrap()),
        }
    }
}

fn drawer_like(other: &InMemory) -> Arc<InMemory> {
    let own = Arc::<InMemory>::default();
    for name in ["computer", "trusts", "vault-key", "seen"] {
        if let Some(content) = other.read(name).unwrap() {
            own.write(name, &content).unwrap();
        }
    }
    own
}

#[test]
fn whatever_somebody_mixes_out_of_the_repository_changes_nothing() {
    tries(0..4);
}

fn tries(seeds: Range<u64>) {
    let words = RecoveryKey::generate();
    let (mut sets, mut there) = (Vec::new(), Files::new());
    let mut pc = Computer::new("pc");
    pc.vault.set_words(&words, START).unwrap();
    pc.login("A", START);
    pc.exchange(&mut there, START);
    sets.push(there.clone());
    let mut others = ["laptop", "lost"].map(Computer::new);
    for other in &mut others {
        other.vault.enter(Some(&words), &there, START).unwrap();
        other.login(other.name, START);
        other.exchange(&mut there, START);
        sets.push(there.clone());
        pc.exchange(&mut there, START);
        sets.push(there.clone());
    }
    let [mut laptop, mut lost] = others;
    pc.vault.remove_computer("lost", None, START + 1).unwrap();
    pc.exchange(&mut there, START + 1);
    // It writes what it likes, on top of everything that it has ever seen.
    for old in sets.clone() {
        lost.login("Of a thief", START + 2);
        let _ = lost.vault.take_in(&old, START + 2);
        if let Ok(Some(files)) = lost.vault.to_send(&old, START + 2) {
            lost.vault.sent(&files).unwrap();
            sets.push(files);
        }
    }
    // A set of a stranger, with the same names.
    let mut stranger = Computer::new("pc");
    let theirs = RecoveryKey::generate();
    stranger.vault.set_words(&theirs, START).unwrap();
    stranger.login("Of a stranger", START);
    sets.extend(stranger.vault.to_send(&Files::new(), START).unwrap());
    laptop.exchange(&mut there, START + 3);
    laptop.login("B", START + 3);
    laptop.exchange(&mut there, START + 3);
    sets.push(there.clone());
    pc.login("C", START + 4);
    pc.exchange(&mut there, START + 4);
    assert_eq!(pc.vault.take_in(&there, START + 4).unwrap(), []);
    let (passwords, good) = (pc.passwords(), there);
    assert_eq!(passwords.len(), 5);

    let before = pc.folder.path().join("vault");
    for seed in seeds {
        let mut random = Random(seed);
        // The same computer each time, as it was before.
        let folder = tempfile::tempdir().unwrap();
        let place = folder.path().join("vault");
        copy(&before, &place);
        let drawer = drawer_like(&pc.own);
        let mut vault = Vault::open(&place, drawer.clone(), "pc").unwrap();
        for round in 0..3 {
            let lie = lie(&mut random, &sets, &good);
            let now = START + 10 + round;
            let came = vault.take_in(&lie, now);
            assert!(came.is_ok(), "seed {seed}: {came:?}");
            let sent = vault.to_send(&lie, now).unwrap();
            // A host that takes what this computer sends.
            if let Some(files) = sent.filter(|_| random.next(3) == 0) {
                vault.sent(&files).unwrap();
            }
            drop(vault);
            vault = Vault::open(&place, drawer.clone(), "pc").unwrap();
            let entries = vault.entries();
            let now: BTreeMap<String, Option<String>> = entries
                .map(|(name, entry)| (name.to_owned(), entry.get("password").map(Into::into)))
                .collect();
            assert_eq!(now, passwords, "seed {seed}");
            let computers = vault.computers().unwrap();
            assert_eq!(computers, ["laptop", "pc"], "seed {seed}");
            assert_eq!(vault.newer() + vault.unreadable(), 0, "seed {seed}");
        }
        // The right one is back, and both go on.
        let mut there = good.clone();
        for _ in 0..2 {
            vault.take_in(&there, START + 20).unwrap();
            if let Some(files) = vault.to_send(&there, START + 20).unwrap() {
                vault.sent(&files).unwrap();
                there = files;
            }
        }
        vault.take_in(&there, START + 20).unwrap();
        assert!(vault.is_together().unwrap(), "seed {seed}");
    }
}
