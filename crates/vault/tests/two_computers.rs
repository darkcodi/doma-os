//! Two computers with a vault each, real Git repositories, and whoever carries the files between them.

use doma_history::{Cancel, Options, Repository, SealedSent};
use doma_secrets::RecoveryKey;
use doma_vault::{Access, Asked, Entry, Files, HostKey, ITEM, InMemory, Notice, Set, Stamp, Vault};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use tempfile::TempDir;

const DAY: u64 = 24 * 60 * 60 * 1000;
const START: u64 = 1_800_000_000_000;

struct Computer {
    dir: TempDir,
    name: String,
    repository: Repository,
    /// What the service seals with the password of the sign-in.
    own: Arc<InMemory>,
    vault: Option<Vault>,
}

/// The owner's private repository.
struct Host(TempDir);

fn git(folder: &Path, args: &[&str]) -> String {
    let done = Command::new("git")
        .args(args)
        .current_dir(folder)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap();
    assert!(
        done.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&done.stderr)
    );
    String::from_utf8_lossy(&done.stdout).trim().to_owned()
}

impl Host {
    fn new() -> Host {
        let dir = tempfile::tempdir().unwrap();
        git(dir.path(), &["init", "--quiet", "--bare", "-b", "main"]);
        Host(dir)
    }

    fn address(&self) -> String {
        self.0.path().to_str().unwrap().to_owned()
    }

    fn sets(&self) -> usize {
        let count = git(self.0.path(), &["rev-list", "--count", "refs/doma/keys"]);
        count.parse().unwrap()
    }
}

impl Computer {
    fn new(name: &str) -> Computer {
        let dir = tempfile::tempdir().unwrap();
        let options = Options {
            computer: Some(name.into()),
            ..Options::default()
        };
        let repository = Repository::open(&dir.path().join("profile"), options).unwrap();
        Computer {
            dir,
            name: name.into(),
            repository,
            own: Arc::default(),
            vault: None,
        }
    }

    fn folder(&self) -> PathBuf {
        self.dir.path().join("vault")
    }

    /// The first sign-in, before anybody has typed the words.
    fn begun(name: &str) -> Computer {
        let mut computer = Computer::new(name);
        let vault = Vault::begin(&computer.folder(), computer.own.clone(), name).unwrap();
        computer.vault = Some(vault);
        computer
    }

    fn first(name: &str, recovery: &RecoveryKey) -> Computer {
        let mut computer = Computer::begun(name);
        computer.vault().set_words(recovery, START).unwrap();
        computer
    }

    fn with_words(name: &str, host: &Host, recovery: &RecoveryKey) -> (Computer, Vec<Notice>) {
        let mut computer = Computer::begun(name);
        let there = computer.get(host);
        let notices = computer.enter(&there, Some(recovery)).unwrap();
        (computer, notices)
    }

    fn enter(
        &mut self,
        there: &Files,
        recovery: Option<&RecoveryKey>,
    ) -> doma_vault::Result<Vec<Notice>> {
        self.vault().enter(recovery, there, START)
    }

    fn get(&self, host: &Host) -> Files {
        let got = self.repository.get_sealed(&host.address(), &Cancel::new());
        got.unwrap().files
    }

    fn vault(&mut self) -> &mut Vault {
        self.vault.as_mut().unwrap()
    }

    /// What the profile service would do: carry, and nothing else.
    fn exchange(&mut self, host: &Host, now: u64) -> Vec<Notice> {
        let cancel = Cancel::new();
        let mut notices = Vec::new();
        for _ in 0..5 {
            let there = self
                .repository
                .get_sealed(&host.address(), &cancel)
                .unwrap();
            let vault = self.vault.as_mut().unwrap();
            notices.extend(vault.take_in(&there.files, now).unwrap());
            let Some(files) = vault.to_send(&there.files, now).unwrap() else {
                return notices;
            };
            let sent = self
                .repository
                .send_sealed(&host.address(), &there, &files, false, &cancel);
            if sent.unwrap() == SealedSent::Done {
                self.vault().sent(&files).unwrap();
                return notices;
            }
        }
        panic!("it never ends")
    }

    fn login(&mut self, title: &str, password: &str, now: u64) -> String {
        let at = Stamp {
            time: now,
            by: self.name.clone(),
        };
        let mut entry = Entry::new("login", at.clone());
        entry.set("title", Some(title), at.clone());
        entry.set("password", Some(password), at);
        self.vault().add(entry).unwrap()
    }

    fn set(&mut self, name: &str, field: &str, text: &str, now: u64) {
        let change = |entry: &mut Entry, at| entry.set(field, Some(text), at);
        self.vault().change(name, now, change).unwrap();
    }

    fn field(&self, name: &str, field: &str) -> Option<String> {
        let entry = self.vault.as_ref().unwrap().get(name)?;
        entry.get(field).map(Into::into)
    }

    fn reopened_without_looking(mut self) -> Computer {
        drop(self.vault.take());
        let after = Vault::open(&self.folder(), self.own.clone(), &self.name).unwrap();
        self.vault = Some(after);
        self
    }

    /// The same as after a restart.
    fn reopened(mut self) -> Computer {
        let before = self.vault.take().unwrap();
        let after = Vault::open(&self.folder(), self.own.clone(), &self.name).unwrap();
        assert!(before.entries().eq(after.entries()));
        self.vault = Some(after);
        self
    }

    /// As a newer Doma does it here: it has sealed this file, and signs a set with it.
    fn seals_as_a_newer_doma(self, path: &str, file: &[u8], host: &Host, now: u64) -> Computer {
        let place = self.folder().join("newer").join(path);
        std::fs::create_dir_all(place.parent().unwrap()).unwrap();
        std::fs::write(&place, file).unwrap();
        let mut computer = self.reopened();
        // Without a look before that, because it has taken in everything itself.
        let cancel = Cancel::new();
        let there = computer.repository.get_sealed(&host.address(), &cancel);
        let there = there.unwrap();
        let files = computer.vault().to_send(&there.files, now);
        let files = files.unwrap().unwrap();
        let repository = &computer.repository;
        let sent = repository.send_sealed(&host.address(), &there, &files, false, &cancel);
        assert_eq!(sent.unwrap(), SealedSent::Done);
        computer.vault().sent(&files).unwrap();
        assert_eq!(files[path], file);
        computer
    }
}

fn same(a: &Computer, b: &Computer) -> bool {
    let (a, b) = (a.vault.as_ref().unwrap(), b.vault.as_ref().unwrap());
    a.entries().eq(b.entries())
}

fn two() -> (Host, Computer, Computer, RecoveryKey) {
    let (host, recovery) = (Host::new(), RecoveryKey::generate());
    let mut pc = Computer::first("pc", &recovery);
    pc.exchange(&host, START);
    let (laptop, notices) = Computer::with_words("laptop", &host, &recovery);
    assert_eq!(notices, []);
    (host, pc, laptop, recovery)
}

#[test]
fn both_computers_have_the_same_entries() {
    let (host, mut pc, mut laptop, _) = two();
    let github = pc.login("GitHub", "one", START);
    pc.exchange(&host, START);
    assert_eq!(laptop.exchange(&host, START), []);
    assert_eq!(laptop.field(&github, "password").as_deref(), Some("one"));
    assert_eq!(pc.exchange(&host, START), []);
    let sets = host.sets();
    // Nobody has anything new, so nobody sends anything.
    for _ in 0..2 {
        assert_eq!(pc.exchange(&host, START + DAY), []);
        assert_eq!(laptop.exchange(&host, START + DAY), []);
    }
    assert_eq!(host.sets(), sets);
    pc = pc.reopened();
    laptop = laptop.reopened();
    assert!(same(&pc, &laptop));

    // Nothing in the repository says what it is.
    let names = git(
        host.0.path(),
        &["ls-tree", "-r", "--name-only", "refs/doma/keys"],
    );
    let mut names = names.lines();
    // The other one is only for the vault: which line the Git host knows.
    for _ in 0..2 {
        assert!(names.next().unwrap().starts_with("entries/"));
    }
    assert_eq!(
        names.collect::<Vec<_>>(),
        ["mark", "secrets/keys.toml", "secrets/vault.age"]
    );
    let about = git(
        host.0.path(),
        &["log", "-1", "--format=%an %ae %s", "refs/doma/keys"],
    );
    assert_eq!(about, "Doma Keys keys@doma.invalid Keys");
}

#[test]
fn without_a_network_both_go_on_and_nothing_is_lost() {
    let (host, mut pc, mut laptop, _) = two();
    let github = pc.login("GitHub", "one", START);
    pc.exchange(&host, START);
    laptop.exchange(&host, START);

    // Days without a network. Both change the same password, and each something else.
    pc.set(&github, "password", "from the pc", START + DAY);
    pc.set(&github, "note", "note", START + DAY);
    let npm = pc.login("npm", "x", START + DAY);
    laptop.set(&github, "password", "from the laptop", START + 2 * DAY);
    laptop.set(&github, "user", "sam", START + 2 * DAY);
    let crates = laptop.login("crates.io", "y", START + 2 * DAY);

    pc.exchange(&host, START + 3 * DAY);
    laptop.exchange(&host, START + 3 * DAY);
    pc.exchange(&host, START + 3 * DAY);
    assert!(same(&pc, &laptop));
    for computer in [&pc, &laptop] {
        let field = |name, field| computer.field(name, field).unwrap();
        assert_eq!(field(&github, "password"), "from the laptop");
        assert_eq!(field(&github, "note"), "note");
        assert_eq!(field(&github, "user"), "sam");
        assert_eq!(field(&npm, "password"), "x");
        assert_eq!(field(&crates, "password"), "y");
        let entry = computer.vault.as_ref().unwrap().get(&github).unwrap();
        let earlier: Vec<_> = entry
            .earlier("password")
            .iter()
            .map(|value| (value.text.as_deref().unwrap(), value.at.by.as_str()))
            .collect();
        assert_eq!(earlier, [("from the pc", "pc"), ("one", "pc")]);
    }
}

#[test]
fn the_slower_one_takes_in_the_faster_one() {
    let (host, mut pc, mut laptop, _) = two();
    let cancel = Cancel::new();
    pc.login("a", "a", START);
    laptop.login("b", "b", START);
    // Both have looked before either has sent.
    let there = pc.repository.get_sealed(&host.address(), &cancel).unwrap();
    let files = pc.vault().to_send(&there.files, START).unwrap().unwrap();
    laptop.exchange(&host, START);
    let sent = pc
        .repository
        .send_sealed(&host.address(), &there, &files, false, &cancel)
        .unwrap();
    assert_eq!(sent, SealedSent::NeedsTheirs);
    pc.exchange(&host, START);
    laptop.exchange(&host, START);
    assert_eq!(pc.vault().entries().count(), 2);
    assert!(same(&pc, &laptop));
}

#[test]
fn a_code_on_both_screens_lets_a_computer_in() {
    let (host, mut pc, _, _) = two();
    let cancel = Cancel::new();
    let github = pc.login("GitHub", "one", START);
    pc.exchange(&host, START);

    let mut third = Computer::begun("third");
    let there = third
        .repository
        .get_sealed(&host.address(), &cancel)
        .unwrap();
    let own = third.login("Router", "r", START);
    let (asking, files) = third.vault().ask(&there.files).unwrap();
    let shown = Access::Asking {
        computer: "third".into(),
        code: asking.code.clone(),
    };
    assert_eq!(third.vault().access().unwrap(), shown);
    let sent = third
        .repository
        .send_sealed(&host.address(), &there, &files, false, &cancel);
    assert_eq!(sent.unwrap(), SealedSent::Done);
    assert_eq!(
        third.vault().asked(&there.files, None).unwrap(),
        Asked::Send(files.clone())
    );
    assert_eq!(third.vault().asked(&files, None).unwrap(), Asked::Waits);
    assert!(third.enter(&files, None).is_err());
    // It goes on with what it has.
    third = third.reopened();
    assert_eq!(third.field(&own, "password").as_deref(), Some("r"));

    assert_eq!(pc.exchange(&host, START), []);
    let asks = pc.vault().asking().unwrap();
    assert_eq!((asks.len(), &asks[0].code), (1, &asking.code));
    pc.vault().allow(&asks[0], START).unwrap();
    pc.exchange(&host, START);

    let there = third.get(&host);
    // Nothing comes in before the owner has said here, too, that the code is the same.
    let code = Some(asking.code.as_str());
    for (compared, came) in [
        (None, Asked::Compare(asking.code.clone())),
        (Some("0000 0000 0000"), Asked::Compare(asking.code.clone())),
        (code, Asked::LetIn),
    ] {
        assert!(third.enter(&there, None).is_err());
        assert_eq!(third.vault().asked(&there, compared).unwrap(), came);
    }
    assert_eq!(third.enter(&there, None).unwrap(), []);
    assert!(third.vault().found().is_none());
    assert_eq!(third.field(&github, "password").as_deref(), Some("one"));
    assert_eq!(third.field(&own, "password").as_deref(), Some("r"));
    third.set(&github, "password", "two", START + DAY);
    third.exchange(&host, START + DAY);
    assert_eq!(pc.exchange(&host, START + DAY), []);
    assert_eq!(pc.field(&github, "password").as_deref(), Some("two"));
}

/// Somebody with the repository has written many questions into it. The owner sits at the new computer now, so the last one is theirs.
#[test]
fn what_asks_last_comes_first_among_many_false_questions() {
    let (host, mut pc, _, _) = two();
    let mut there = pc.get(&host);
    let dir = tempfile::tempdir().unwrap();
    for at in 0..40 {
        let (folder, own) = (dir.path().join(at.to_string()), Arc::<InMemory>::default());
        let mut one = Vault::begin(&folder, own, "x").unwrap();
        let (_, files) = one.ask(&there).unwrap();
        let list = String::from_utf8(files["secrets/keys.toml"].clone()).unwrap();
        let list = list.replace("[asking.x]", &format!("[asking.n{at}]"));
        there.insert("secrets/keys.toml".into(), list.into_bytes());
    }
    pc.vault().take_in(&there, START).unwrap();
    let before = pc.vault().asking().unwrap();
    assert_eq!(before.len(), 8);
    let mut third = Computer::begun("third");
    let (asks, files) = third.vault().ask(&there).unwrap();
    pc.vault().take_in(&files, START).unwrap();
    let shown = pc.vault().asking().unwrap();
    assert_eq!((&*shown[0].computer, &shown[0].code), ("third", &asks.code));
    pc = pc.reopened();
    let again = pc.vault().asking().unwrap();
    assert_eq!(again, shown);
    // The others stay in their order.
    assert_eq!(again[1..], before[..7]);
}

#[test]
fn a_computer_that_was_turned_away_can_ask_again() {
    let (host, mut pc, _, _) = two();
    let mut third = Computer::begun("third");
    let there = third.get(&host);
    assert_eq!(
        third.vault().take_in(&there, START).unwrap(),
        [Notice::NotIn]
    );
    assert_eq!(third.vault().found().as_ref(), Some(&there));
    let (first, files) = third.vault().ask(&there).unwrap();
    pc.vault().take_in(&files, START).unwrap();
    let asks = pc.vault().asking().unwrap();
    pc.vault().decline(&asks[0]).unwrap();
    let there = pc.vault().to_send(&files, START).unwrap().unwrap();
    assert_eq!(third.vault().asked(&there, None).unwrap(), Asked::Declined);
    let (again, files) = third.vault().ask(&there).unwrap();
    assert_ne!(first.code, again.code);
    pc.vault().take_in(&files, START).unwrap();
    assert_eq!(pc.vault().asking().unwrap()[0].code, again.code);
}

/// The tower came in with the words on the old paper, and the PC has made a new one before it heard of that. The laptop knows both, so the tower is on
/// the list of the PC, which believes nothing of it before the owner has said yes. The tower believes the PC all the time.
#[test]
fn two_that_dont_know_each_other_dont_send_in_turns() {
    let (host, mut pc, mut laptop, old) = two();
    laptop.exchange(&host, START);
    pc.exchange(&host, START);
    let (mut tower, _) = Computer::with_words("tower", &host, &old);
    let router = tower.login("Router", "r", START);
    tower.exchange(&host, START);
    laptop.exchange(&host, START);
    // From here on, the set is one of the laptop, which the PC believes.
    laptop.login("GitHub", "g", START);
    laptop.exchange(&host, START);
    let paper = RecoveryKey::generate();
    pc.vault().change_words(&paper, START + 1).unwrap();
    for one in [&mut pc, &mut laptop, &mut tower] {
        one.exchange(&host, START + 2);
    }
    let sets = host.sets();
    for look in 0..10 {
        for one in [&mut pc, &mut tower, &mut laptop] {
            one.exchange(&host, START + 3 + look);
        }
    }
    let more = host.sets() - sets;
    assert!(more <= 6, "{more} sets that say nothing new");

    // What is new still gets out, and then it is quiet again.
    let bank = pc.login("Bank", "b", START + 20);
    let mail = tower.login("Mail", "m", START + 20);
    let sets = host.sets();
    for look in 0..10 {
        for one in [&mut pc, &mut tower, &mut laptop] {
            one.exchange(&host, START + 21 + look);
        }
    }
    let more = host.sets() - sets;
    assert!(more <= 8, "{more} sets for two new entries");
    assert_eq!(laptop.field(&bank, "password").as_deref(), Some("b"));

    // The question is still on the PC, and one yes brings all of them together.
    let asks = pc.vault().asking().unwrap();
    assert_eq!(asks.len(), 1);
    assert_eq!(asks[0].computer, "tower");
    pc.vault().allow(&asks[0], START + 50).unwrap();
    for look in 0..4 {
        for one in [&mut pc, &mut tower, &mut laptop] {
            one.exchange(&host, START + 51 + look);
        }
    }
    let sets = host.sets();
    for one in [&mut pc, &mut tower, &mut laptop] {
        one.exchange(&host, START + 60);
        assert!(one.vault().is_together().unwrap(), "{}", one.name);
        for (name, password) in [(&router, "r"), (&bank, "b"), (&mail, "m")] {
            assert_eq!(one.field(name, "password").as_deref(), Some(password));
        }
        assert_eq!(one.vault().recovery_id().unwrap(), Some(paper.id()));
    }
    assert_eq!(host.sets(), sets);
}

/// Somebody has put an old copy of the repository back. That isn't another computer that disagrees, so what is newer gets there again.
#[test]
fn an_old_repository_gets_everything_back() {
    let (host, mut pc, mut laptop, _) = two();
    laptop.exchange(&host, START);
    pc.exchange(&host, START);
    let before = git(host.0.path(), &["rev-parse", "refs/doma/keys"]);
    let github = pc.login("GitHub", "one", START + 1);
    pc.exchange(&host, START + 1);
    git(host.0.path(), &["update-ref", "refs/doma/keys", &before]);
    for _ in 0..2 {
        pc.exchange(&host, START + 2);
    }
    assert!(pc.vault().is_together().unwrap());
    laptop.exchange(&host, START + 3);
    assert_eq!(laptop.field(&github, "password").as_deref(), Some("one"));
}

/// Whoever carries the files, or has the repository, can do all of this.
#[test]
fn a_hostile_carrier_gets_nothing_and_takes_nothing() {
    let (host, mut pc, mut laptop, recovery) = two();
    let github = pc.login("GitHub", "old", START);
    let bank = pc.login("Bank", "bank", START);
    pc.exchange(&host, START);
    laptop.exchange(&host, START);
    let old = pc.get(&host);
    pc.set(&github, "password", "new", START + DAY);
    pc.exchange(&host, START + DAY);
    laptop.exchange(&host, START + DAY);
    let good = pc.get(&host);

    // An older set.
    let notices = laptop.vault().take_in(&old, START + DAY).unwrap();
    assert!(
        matches!(notices[..], [Notice::WentBack { there: Some(_) }]),
        "{notices:?}"
    );
    // No set at all.
    let notices = laptop.vault().take_in(&Files::new(), START + DAY).unwrap();
    assert_eq!(notices, [Notice::WentBack { there: None }]);
    // One entry from before, with everything else new.
    let mut mixed = good.clone();
    mixed.insert(github.clone(), old[&github].clone());
    assert_eq!(
        laptop.vault().take_in(&mixed, START + DAY).unwrap(),
        [Notice::NotWhole]
    );
    // One entry left out.
    let mut less = good.clone();
    less.remove(&bank);
    assert_eq!(
        laptop.vault().take_in(&less, START + DAY).unwrap(),
        [Notice::NotWhole]
    );
    // The bank's password under GitHub's name.
    let mut swapped = good.clone();
    swapped.insert(github.clone(), good[&bank].clone());
    let notices = laptop.vault().take_in(&swapped, START + DAY).unwrap();
    assert_eq!(
        notices,
        [Notice::NotWhole, Notice::Strange(vec![github.clone()])]
    );
    // Nonsense, and names that lead somewhere else.
    let mut nonsense = good.clone();
    for name in ["../../etc/passwd", "entries/../x", "entries/a/BC", "x"] {
        nonsense.insert(name.into(), b"x".to_vec());
    }
    let notices = laptop.vault().take_in(&nonsense, START + DAY).unwrap();
    assert!(
        matches!(&notices[..], [Notice::NotWhole, Notice::Strange(names)] if names.len() == 4)
            || matches!(&notices[..], [Notice::Strange(names)] if names.len() == 4),
        "{notices:?}"
    );
    // Damaged lists of computers.
    for junk in [&b""[..], b"schema = 1\n", b"\xff\xff", b"[["] {
        let mut broken = good.clone();
        broken.insert("secrets/keys.toml".into(), junk.to_vec());
        broken.insert("secrets/vault.age".into(), junk.to_vec());
        let _ = laptop.vault().take_in(&broken, START + DAY).unwrap();
        assert_eq!(
            laptop.vault().computers().unwrap(),
            ["laptop", "pc"],
            "{junk:?}"
        );
    }

    // After all of that, everything is as it was, and the next exchange repairs the repository.
    assert_eq!(laptop.field(&github, "password").as_deref(), Some("new"));
    assert_eq!(laptop.field(&bank, "password").as_deref(), Some("bank"));
    git(host.0.path(), &["update-ref", "-d", "refs/doma/keys"]);
    laptop.exchange(&host, START + DAY);
    assert_eq!(pc.exchange(&host, START + DAY), []);
    assert!(same(&pc, &laptop));

    // A vault of their own, for the public keys that everybody with the repository can read.
    let mut theirs = Computer::first("pc", &RecoveryKey::generate());
    theirs.login("GitHub", "of a stranger", START);
    let fake = theirs.vault().to_send(&Files::new(), START);
    let mut fake = fake.unwrap().unwrap();
    let mut new = Computer::begun("new");
    assert!(new.enter(&fake, Some(&recovery)).is_err());
    fake.insert(
        "secrets/keys.toml".into(),
        good["secrets/keys.toml"].clone(),
    );
    let mut new = Computer::begun("new");
    assert!(new.enter(&fake, Some(&recovery)).is_err());
    assert_eq!(pc.vault().take_in(&fake, START + DAY).unwrap().len(), 3);
    assert_eq!(pc.vault().entries().count(), 2);
}

/// What a computer can't notice that has just come in: a whole set from before. So it says from when it is.
#[test]
fn a_new_computer_believes_an_old_set_and_says_from_when_it_is() {
    let (host, mut pc, _, recovery) = two();
    let github = pc.login("GitHub", "old", START);
    pc.exchange(&host, START + DAY);
    let old = pc.get(&host);
    pc.set(&github, "password", "new", START + 9 * DAY);
    pc.exchange(&host, START + 9 * DAY);

    let mut new = Computer::begun("new");
    assert_eq!(new.enter(&old, Some(&recovery)).unwrap(), []);
    assert_eq!(new.field(&github, "password").as_deref(), Some("old"));
    let last = new.vault().written_by(&old).unwrap();
    assert_eq!((last.time, last.by.as_str()), (START + DAY, "pc"));
}

#[test]
fn a_lost_laptop_reads_nothing_new_and_writes_nothing() {
    let (host, mut pc, mut laptop, recovery) = two();
    let github = pc.login("GitHub", "one", START);
    pc.exchange(&host, START);
    laptop.exchange(&host, START);
    assert!(
        pc.vault().remove_computer("laptop", None, START).is_err(),
        "not known yet"
    );
    laptop
        .vault()
        .note_own_key("ssh-ed25519 AAAA laptop", START)
        .unwrap();
    laptop.exchange(&host, START);
    pc.exchange(&host, START);

    let removed = pc.vault().remove_computer("laptop", None, START + DAY);
    removed.unwrap();
    let lost = pc.vault().removed();
    assert_eq!((lost.len(), lost[0].name.as_str()), (1, "laptop"));
    assert_eq!(lost[0].knew, [github.as_str()]);
    assert_eq!(lost[0].line.as_deref(), Some("ssh-ed25519 AAAA laptop"));
    assert!(lost[0].is_at_host);
    let taken_away = pc
        .vault()
        .note_at_host(HostKey::Computer("laptop"), false, START + DAY);
    taken_away.unwrap();
    assert!(!pc.vault().removed()[0].is_at_host);
    pc.set(&github, "password", "two", START + 2 * DAY);
    assert!(pc.vault().removed()[0].knew.is_empty());
    // The words have let in the PC itself, so they aren't needed for that.
    assert!(!pc.vault().needs_words().unwrap());
    pc.exchange(&host, START + 2 * DAY);

    // The thief has the laptop with its key, and the key for the Git host.
    let there = laptop.get(&host);
    laptop.set(&github, "password", "of the thief", START + 3 * DAY);
    // They put their own set there, with the old key and the list from before.
    let all = laptop.vault().to_send(&Files::new(), START + 3 * DAY);
    let all = all.unwrap().unwrap();
    let took = laptop.vault().take_in(&there, START + 3 * DAY).unwrap();
    assert_eq!(took, [Notice::Removed]);
    assert_eq!(
        laptop.field(&github, "password").as_deref(),
        Some("of the thief")
    );
    assert_eq!(
        laptop.vault().to_send(&there, START + 3 * DAY).unwrap(),
        None
    );
    laptop.reopened();
    let notices = pc.vault().take_in(&all, START + 3 * DAY).unwrap();
    assert!(!notices.is_empty());
    assert_eq!(pc.field(&github, "password").as_deref(), Some("two"));
    assert_eq!(pc.vault().computers().unwrap(), ["pc"]);

    // The words still open everything, although nobody typed them when the key changed.
    pc.exchange(&host, START + 3 * DAY);
    let (new, notices) = Computer::with_words("new", &host, &recovery);
    assert_eq!(notices, []);
    assert_eq!(new.field(&github, "password").as_deref(), Some("two"));
}

#[test]
fn deleted_entries_go_after_30_days_on_both() {
    let (host, mut pc, mut laptop, _) = two();
    let old = pc.login("Old", "x", START);
    pc.exchange(&host, START);
    laptop.exchange(&host, START);
    let delete = |entry: &mut Entry, at| entry.delete(at);
    pc.vault().change(&old, START + DAY, delete).unwrap();
    pc.exchange(&host, START + DAY);
    let away = laptop.get(&host);
    laptop.exchange(&host, START + 2 * DAY);
    assert!(laptop.vault().get(&old).unwrap().deleted().is_some());
    assert_eq!(laptop.field(&old, "password").as_deref(), Some("x"));

    // A computer that was off all the time, and one that wasn't.
    let late = START + 40 * DAY;
    let bring = |entry: &mut Entry, _| entry.tidy(START + DAY, late);
    pc.vault().change(&old, late, bring).unwrap();
    pc.exchange(&host, late);
    laptop.exchange(&host, late);
    assert_eq!(laptop.field(&old, "password"), None);
    pc.vault().take_in(&away, late).unwrap();
    assert_eq!(pc.field(&old, "password"), None);
}

/// The first sign-in makes a vault by itself. The words come later, on both computers, and each has entries by then.
#[test]
fn two_separate_beginnings_become_one() {
    let (host, recovery) = (Host::new(), RecoveryKey::generate());
    let mut pc = Computer::begun("pc");
    let github = pc.login("GitHub", "one", START);
    assert_eq!(pc.vault().access().unwrap(), Access::NotSetUp);
    assert_eq!(pc.exchange(&host, START), [Notice::NotIn]);
    pc = pc.reopened();
    pc.vault().set_words(&recovery, START).unwrap();
    pc = pc.reopened();
    assert_eq!(pc.exchange(&host, START), []);

    let mut laptop = Computer::begun("laptop");
    let router = laptop.login("Router", "r", START);
    assert_eq!(laptop.exchange(&host, START), [Notice::NotIn]);
    let there = laptop.get(&host);
    assert!(
        laptop
            .enter(&there, Some(&RecoveryKey::generate()))
            .is_err()
    );
    assert_eq!(laptop.field(&router, "password").as_deref(), Some("r"));
    laptop = laptop.reopened();
    assert_eq!(laptop.enter(&there, Some(&recovery)).unwrap(), []);
    laptop = laptop.reopened();
    laptop.exchange(&host, START);
    assert_eq!(pc.exchange(&host, START), []);
    assert_eq!(laptop.field(&github, "password").as_deref(), Some("one"));
    assert_eq!(pc.field(&router, "password").as_deref(), Some("r"));
    assert!(same(&pc, &laptop));
}

/// Both computers are gone, and with them the password of the Git host. There is only the paper.
#[test]
fn the_paper_alone_brings_everything_back() {
    let sshd = std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
        .map(|folder| folder.join("sshd"))
        .chain(["/usr/sbin/sshd".into(), "/usr/bin/sshd".into()])
        .find(|path| path.exists());
    let Some(sshd) = sshd else {
        eprintln!("there is no sshd here, so this test shows nothing");
        return;
    };
    let (host, mut pc, laptop, recovery) = two();
    let github = pc.login("GitHub", "the password of the Git host", START);
    pc.exchange(&host, START);
    let paper = recovery.words().to_string();
    let git = std::env::split_paths(&std::env::var_os("PATH").unwrap())
        .map(|folder| folder.join("git"))
        .find(|path| path.exists())
        .unwrap();
    // Once, on the first day, the Git host was told about this key, and that it may only read.
    let allowed = format!(
        "restrict,command=\"{} upload-pack '{}'\" {}\n",
        git.display(),
        host.address(),
        recovery.git_key().public()
    );
    drop((pc, laptop, recovery));

    let new = Computer::begun("new");
    let dir = new.dir.path();
    let made = Command::new("ssh-keygen")
        .args(["-q", "-t", "ed25519", "-N", "", "-f"])
        .arg(dir.join("host"))
        .status();
    assert!(made.unwrap().success());
    std::fs::write(dir.join("allowed"), allowed).unwrap();
    let config = format!(
        "HostKey {0}/host\nAuthorizedKeysFile {0}/allowed\nStrictModes no\nUsePAM no\nPidFile none\n\
         PasswordAuthentication no\nKbdInteractiveAuthentication no\n",
        dir.display()
    );
    std::fs::write(dir.join("config"), config).unwrap();
    let proxy = format!("{} -i -f {}/config", sshd.display(), dir.display());
    let ssh = dir.join("ssh");
    let script = format!("#!/bin/sh\nexec ssh -F /dev/null -o 'ProxyCommand={proxy}' \"$@\"\n");
    std::fs::write(&ssh, script).unwrap();
    let mode = |path: &Path, mode| {
        let mode = std::os::unix::fs::PermissionsExt::from_mode(mode);
        std::fs::set_permissions(path, mode).unwrap();
    };
    mode(&ssh, 0o755);

    let typed = RecoveryKey::parse(&paper).unwrap();
    let key = dir.join("from the paper");
    std::fs::write(&key, typed.git_key().file().as_bytes()).unwrap();
    mode(&key, 0o600);
    let options = Options {
        computer: Some("new".into()),
        ssh,
        key: Some(key),
        known_hosts: Some(dir.join("known")),
        ..Options::default()
    };
    let user = std::env::var("USER").unwrap_or_else(|_| "nobody".into());
    let address = format!("ssh://{user}@host.test{}", host.address());
    let repository = Repository::open(&dir.join("profile"), options).unwrap();
    let there = match repository.get_sealed(&address, &Cancel::new()) {
        Ok(there) => there,
        // The build server has users that sshd doesn't know.
        Err(error) => panic!("{error}"),
    };
    let mut new = Computer::begun("new");
    assert_eq!(new.enter(&there.files, Some(&typed)).unwrap(), []);
    assert_eq!(
        new.field(&github, "password").as_deref(),
        Some("the password of the Git host")
    );
}

#[test]
fn the_profile_never_notices() {
    let (host, pc, _, _) = two();
    // `git clone` and an older Doma get branches only.
    let clone = tempfile::tempdir().unwrap();
    git(clone.path(), &["clone", "--quiet", &host.address(), "."]);
    assert_eq!(git(clone.path(), &["for-each-ref"]), "");
    let looked = pc.repository.look(&host.address(), &Cancel::new()).unwrap();
    assert!(looked.is_empty());
    let joined = tempfile::tempdir().unwrap();
    let joined = Repository::join(
        &joined.path().join("profile"),
        &host.address(),
        Options::default(),
        &Cancel::new(),
    )
    .unwrap();
    assert!(
        joined.versions(0).unwrap().is_empty(),
        "the set isn't a profile"
    );
}

#[test]
fn a_copy_on_a_drive_opens_with_the_words() {
    let recovery = RecoveryKey::generate();
    let mut pc = Computer::first("pc", &recovery);
    let github = pc.login("GitHub", "a \"b\", c", START);
    let old = pc.login("Old", "x", START);
    let copy = pc.vault().sealed_copy(START).unwrap();
    assert!(doma_keys::is_a_copy(&copy));
    for name in ["GitHub", "password"] {
        let mut parts = copy.windows(name.len());
        assert!(!parts.any(|part| part == name.as_bytes()));
    }
    let stranger = RecoveryKey::generate();
    assert!(pc.vault().take_in_copy(&copy, &stranger, START).is_err());
    pc.set(&github, "password", "newer", START + DAY);
    let delete = |entry: &mut Entry, at| entry.delete(at);
    pc.vault().change(&old, START + DAY, delete).unwrap();
    let took = pc.vault().take_in_copy(&copy, &recovery, START + DAY);
    let took = took.unwrap();
    assert_eq!(
        (took.new, took.changed, took.same, took.deleted),
        (0, 0, 1, 1)
    );
    assert_eq!(pc.field(&github, "password").as_deref(), Some("newer"));
    assert!(pc.vault().get(&old).unwrap().deleted().is_some());

    let mut other = Computer::first("other", &RecoveryKey::generate());
    let took = other.vault().take_in_copy(&copy, &recovery, START).unwrap();
    assert_eq!((took.new, took.changed), (2, 0));
    let bring_back = |entry: &mut Entry, at| entry.delete(at);
    other.vault().change(&old, START, bring_back).unwrap();
    assert_eq!(
        other.field(&github, "password").as_deref(),
        Some("a \"b\", c")
    );

    // The drive goes bad, and one entry on it doesn't open. The rest comes in, and somebody hears of it.
    let start = doma_keys::COPY_START.len();
    let mut files: doma_keys::Files = serde_json::from_slice(&copy[start..]).unwrap();
    files.0.get_mut(&github).unwrap().0[60] ^= 1;
    let mut bad = copy[..start].to_vec();
    bad.extend(serde_json::to_vec(&files).unwrap());
    let mut third = Computer::first("third", &RecoveryKey::generate());
    let took = third.vault().take_in_copy(&bad, &recovery, START).unwrap();
    assert_eq!((took.new, took.unread), (1, 1));

    // A table goes out and comes in again.
    let (table, left_out) = other.vault().as_table();
    assert_eq!(left_out, 0);
    let import = doma_key_import::table(&table).unwrap();
    assert_eq!(
        import.entries[0].get("password").unwrap().reveal(),
        "a \"b\", c"
    );
    let first = other.vault().import(&import.entries, START).unwrap();
    assert_eq!((first.new, first.changed, first.same), (1, 0, 0));
    let again = other.vault().import(&import.entries, START).unwrap();
    assert_eq!((again.new, again.changed, again.same), (0, 0, 1));
}

/// Each computer has a setup of its own in the profile repository, with a recovery key of its own. The owner should
/// still need one paper only.
#[test]
fn one_paper_opens_both_setups_and_the_vault() {
    use doma_secrets::{For, Secrets};
    let dir = tempfile::tempdir().unwrap();
    let setup = |name: &str| {
        let root = dir.path().join(name);
        std::fs::create_dir_all(&root).unwrap();
        let secrets = Secrets::open(&root, &dir.path().join(format!("{name}-key"))).unwrap();
        (root, secrets)
    };
    // The PC had one before Doma Keys was there. The owner types those words, and the vault takes them, too.
    let paper = RecoveryKey::generate().words().to_string();
    let (_, pc) = setup("pc");
    pc.set_up("pc", &RecoveryKey::parse(&paper).unwrap())
        .unwrap();
    // The laptop had another one.
    let other = RecoveryKey::generate();
    let (root, laptop) = setup("laptop");
    laptop.set_up("laptop", &other).unwrap();
    laptop
        .encrypt_password("wifi", b"at home", &For::All)
        .unwrap();
    let before = std::fs::read(root.join("secrets/wifi.age")).unwrap();

    let (host, typed) = (Host::new(), RecoveryKey::parse(&paper).unwrap());
    let mut keys = Computer::first("pc", &typed);
    keys.exchange(&host, START);
    let (_, notices) = Computer::with_words("laptop", &host, &typed);
    assert_eq!(notices, []);
    // The words are there at this moment, so the setup of the laptop gets them as well.
    laptop.change_recovery_key(&typed).unwrap();
    let after = std::fs::read(root.join("secrets/wifi.age")).unwrap();
    assert_eq!(*typed.open(&after).unwrap(), b"at home");
    assert!(other.open(&after).is_err());
    // Versions from before still need the old paper.
    assert!(typed.open(&before).is_err());
    assert_eq!(*other.open(&before).unwrap(), b"at home");
}

/// The second import of the same file, after the owner has deleted something here.
#[test]
fn what_was_deleted_doesnt_come_back_with_the_file() {
    let mut pc = Computer::first("pc", &RecoveryKey::generate());
    let table = "name,url,username,password\nForum,https://forum.example,sam,x\n";
    let file = doma_key_import::table(table).unwrap();
    pc.vault().import(&file.entries, START).unwrap();
    let name = pc.vault().entries().next().unwrap().0.to_owned();
    pc.vault()
        .change(&name, START + 1, |entry, at| entry.delete(at))
        .unwrap();
    let again = pc.vault().import(&file.entries, START + 2).unwrap();
    assert_eq!((again.new, again.deleted), (0, 1));
}

/// Both have taken over `gh` and the project `shop` before they knew of each other.
#[test]
fn the_same_thing_twice_is_one_entry_on_both() {
    for turned in [false, true] {
        let (host, recovery) = (Host::new(), RecoveryKey::generate());
        let mut pc = Computer::first("pc", &recovery);
        let mut laptop = Computer::begun("laptop");
        let token = |computer: &mut Computer, value: &str, now: u64| {
            let at = Stamp {
                time: now,
                by: computer.name.clone(),
            };
            let mut entry = Entry::new("token", at.clone());
            entry.set("from", Some("gh:github.com"), at.clone());
            entry.set("token", Some(value), at);
            computer.vault().add(entry).unwrap()
        };
        let one = token(&mut pc, "a", START + 1);
        let two = token(&mut laptop, "b", START + 2);
        let bank = |computer: &mut Computer| {
            let name = computer.login("Bank", "same", START);
            computer.set(&name, "website", "bank.example", START);
            computer.set(&name, "user", "sam", START);
            name
        };
        let _ = (bank(&mut pc), bank(&mut laptop));
        pc.exchange(&host, START + 3);
        let there = laptop.get(&host);
        let mut notices = laptop.enter(&there, Some(&recovery)).unwrap();
        notices.sort_by_key(|notice| format!("{notice:?}"));
        let stays = one.clone().min(two.clone());
        let is_one = |had_another| move |notice: &&Notice| matches!(notice, Notice::BecameOne { had_another: had, .. } if *had == had_another);
        assert_eq!(notices.len(), 2, "{notices:?}");
        assert_eq!(notices.iter().filter(is_one(true)).count(), 1);
        if turned {
            // The PC finds the same thing by itself before it hears of the laptop.
            laptop.set(&stays, "note", "from the laptop", START + 5);
        }
        laptop.exchange(&host, START + 6);
        assert_eq!(pc.exchange(&host, START + 7), []);
        laptop.exchange(&host, START + 8);
        assert!(same(&pc, &laptop));
        for computer in [&mut pc, &mut laptop] {
            assert_eq!(computer.vault().entries().count(), 2);
            let entry = computer.vault().get(&stays).unwrap();
            assert_eq!(entry.get("token"), Some("b"));
            assert_eq!(entry.earlier("token")[0].text.as_deref(), Some("a"));
        }
        // Quiet from now on.
        let sets = host.sets();
        for _ in 0..2 {
            assert_eq!(pc.exchange(&host, START + DAY), []);
            assert_eq!(laptop.exchange(&host, START + DAY), []);
        }
        assert_eq!(host.sets(), sets);
    }
}

/// Three that are equal, and each computer knows other two of them. One of them becomes the second on the laptop while the PC makes that
/// one a part of the first.
#[test]
fn nothing_is_lost_if_an_entry_becomes_another_one_that_becomes_another_one() {
    let (host, mut pc, mut laptop, _) = two();
    let entry = |computer: &str, value: &str, time: u64| {
        let at = Stamp {
            time,
            by: computer.into(),
        };
        let mut entry = Entry::new("project", at.clone());
        entry.set("from", Some("project:/home/sam/shop"), at.clone());
        entry.set(&format!("env/{value}"), Some(value), at);
        entry
    };
    pc.exchange(&host, START);
    // The numbers are random, so it is tried until they are in the order that hurts.
    let names: Vec<String> = loop {
        let one = pc.vault().add(entry("pc", "ONE", START + 1)).unwrap();
        let two = pc.vault().add(entry("pc", "TWO", START + 1)).unwrap();
        if one < two {
            break vec![one, two];
        }
        for name in [one, two] {
            let gone = |entry: &mut Entry, at| entry.delete(at);
            pc.vault().change(&name, START + 1, gone).unwrap();
        }
    };
    let there = pc
        .vault()
        .to_send(&Files::new(), START + 1)
        .unwrap()
        .unwrap();
    // The laptop only ever saw the second one, and has a third.
    let mut half = there.clone();
    half.remove(&names[0]);
    laptop.vault().take_in(&half, START + 2).unwrap();
    laptop
        .vault()
        .add(entry("laptop", "THREE", START + 3))
        .unwrap();
    laptop.vault().take_in(&half, START + 4).unwrap();
    // The PC makes one of its two meanwhile.
    pc.vault().take_in(&there, START + 5).unwrap();
    pc.exchange(&host, START + 6);
    laptop.exchange(&host, START + 7);
    pc.exchange(&host, START + 8);
    laptop.exchange(&host, START + 9);
    assert!(same(&pc, &laptop));
    let shown: Vec<_> = pc.vault().entries().collect();
    let live: Vec<_> = shown
        .iter()
        .filter(|(_, entry)| entry.deleted().is_none())
        .collect();
    assert_eq!(live.len(), 1);
    for value in ["ONE", "TWO", "THREE"] {
        assert_eq!(
            live[0].1.get(&format!("env/{value}")),
            Some(value),
            "{value}"
        );
    }
}

#[test]
fn two_items_of_1password_never_become_one() {
    let (host, mut pc, mut laptop, _) = two();
    let equal = |computer: &mut Computer, item: Option<&str>| {
        let name = computer.login("Forum", "x", START);
        let change = |entry: &mut Entry, at: Stamp| {
            entry.set("website", Some("forum.example"), at.clone());
            entry.set("user", Some("sam"), at);
            if let Some(item) = item {
                entry.note_elsewhere(ITEM, 1, item);
            }
        };
        computer.vault().change(&name, START, change).unwrap();
    };
    equal(&mut pc, Some("1"));
    equal(&mut pc, Some("2"));
    equal(&mut laptop, None);
    pc.exchange(&host, START);
    laptop.exchange(&host, START);
    pc.exchange(&host, START);
    for computer in [&mut pc, &mut laptop] {
        let mut items: Vec<String> = computer
            .vault()
            .entries()
            .filter_map(|(_, entry)| Some(entry.elsewhere(ITEM)?.text.clone()))
            .collect();
        items.sort();
        assert_eq!(items, ["1", "2"]);
        assert_eq!(computer.vault().entries().count(), 2);
    }
    assert!(same(&pc, &laptop));
}

/// Both have typed the same words before either has sent anything. Neither can open what the other one has sealed.
#[test]
fn the_same_words_on_two_computers_at_once_become_one_set_by_themselves() {
    let (host, recovery) = (Host::new(), RecoveryKey::generate());
    let mut pc = Computer::first("pc", &recovery);
    let mut laptop = Computer::first("laptop", &recovery);
    let github = pc.login("GitHub", "one", START);
    let router = laptop.login("Router", "r", START);
    pc.exchange(&host, START);
    assert_eq!(laptop.exchange(&host, START + 1), [Notice::NotIn; 1]);
    assert!(laptop.vault().waits_for_another());
    assert_eq!(laptop.exchange(&host, START + 1), [Notice::NotIn; 1]);
    assert_eq!(pc.exchange(&host, START + 2), []);
    assert_eq!(laptop.exchange(&host, START + 3), []);
    assert!(!laptop.vault().waits_for_another());
    assert_eq!(pc.exchange(&host, START + 4), []);
    laptop.exchange(&host, START + 5);
    let sets = host.sets();
    pc.exchange(&host, START + 6);
    laptop.exchange(&host, START + 7);
    assert_eq!(host.sets(), sets);
    assert!(same(&pc, &laptop));
    assert_eq!(laptop.field(&github, "password").as_deref(), Some("one"));
    assert_eq!(pc.field(&router, "password").as_deref(), Some("r"));
    assert_eq!(pc.vault().computers().unwrap(), ["laptop", "pc"]);
    assert!(pc.vault().is_together().unwrap());
    let (pc, laptop) = (pc.reopened(), laptop.reopened());
    assert!(same(&pc, &laptop));
}

/// Two papers. The set that is there first stays as it is until the owner has decided.
#[test]
fn a_computer_with_other_words_changes_nothing_there() {
    let (host, mut pc, _, recovery) = two();
    let github = pc.login("GitHub", "one", START);
    pc.exchange(&host, START);
    let sets = host.sets();
    let mut other = Computer::first("other", &RecoveryKey::generate());
    let own = other.login("Router", "r", START);
    assert_eq!(other.exchange(&host, START), [Notice::NotIn]);
    assert_eq!(host.sets(), sets);
    let there = other.get(&host);
    assert_eq!(other.enter(&there, Some(&recovery)).unwrap(), []);
    other.exchange(&host, START);
    pc.exchange(&host, START);
    assert_eq!(other.field(&github, "password").as_deref(), Some("one"));
    assert_eq!(pc.field(&own, "password").as_deref(), Some("r"));
}

#[test]
fn somebody_can_look_into_a_set_with_the_words_before_anything_is_taken() {
    let (host, mut pc, mut laptop, recovery) = two();
    pc.login("GitHub", "one", START);
    laptop.exchange(&host, START);
    pc.exchange(&host, START + DAY);
    let there = laptop.get(&host);
    let set = Set::open(&there, &recovery).unwrap();
    assert!(set.is_vouched);
    assert_eq!(
        (set.count(), &set.computers[..]),
        (1, &["laptop".to_owned(), "pc".into()][..])
    );
    let written = set.written.unwrap();
    assert_eq!((written.time, written.by.as_str()), (START + DAY, "pc"));
    assert!(Set::open(&there, &RecoveryKey::generate()).is_err());
    let mut paper = pc.vault().paper().unwrap();
    assert_eq!((paper.by.as_str(), paper.at_host), ("pc", None));
    assert_eq!(paper.line, recovery.git_key().public());
    pc.vault()
        .note_at_host(HostKey::Paper, true, START)
        .unwrap();
    paper = pc.vault().paper().unwrap();
    assert_eq!(paper.at_host, Some(true));
}

/// The laptop was let in by the third computer and has let in the PC. Then both of the others are gone.
#[test]
fn the_words_are_asked_for_only_if_a_new_computer_needs_them() {
    let (host, recovery) = (Host::new(), RecoveryKey::generate());
    let mut first = Computer::first("first", &recovery);
    first.exchange(&host, START);
    let mut pc = Computer::begun("pc");
    let there = pc.get(&host);
    let (_, files) = pc.vault().ask(&there).unwrap();
    first.vault().take_in(&files, START).unwrap();
    let asks = first.vault().asking().unwrap();
    first.vault().allow(&asks[0], START).unwrap();
    first.exchange(&host, START);
    let there = pc.get(&host);
    let came = pc.vault().asked(&there, Some(&asks[0].code)).unwrap();
    assert_eq!(came, Asked::LetIn);
    pc.enter(&there, None).unwrap();
    pc.login("GitHub", "one", START);
    assert!(!pc.vault().needs_words().unwrap());
    pc.vault()
        .remove_computer("first", None, START + DAY)
        .unwrap();
    assert!(pc.vault().needs_words().unwrap());
    pc.exchange(&host, START + DAY);
    // Nobody is locked out all the same. The new computer says that it can't tell whose set this is.
    let there = pc.get(&host);
    assert!(!Set::open(&there, &recovery).unwrap().is_vouched);
    let (new, notices) = Computer::with_words("new", &host, &recovery);
    assert!(notices.contains(&Notice::KeyFromStranger), "{notices:?}");
    assert_eq!(new.vault.as_ref().unwrap().entries().count(), 1);

    assert!(pc.vault().vouch(&RecoveryKey::generate(), START).is_err());
    pc.vault().vouch(&recovery, START + 2 * DAY).unwrap();
    assert!(!pc.vault().needs_words().unwrap());
    pc.exchange(&host, START + 2 * DAY);
    assert!(Set::open(&pc.get(&host), &recovery).unwrap().is_vouched);
}

/// A thief has the old `pc`. The new one has the same name, because the owner chose the same setup.
#[test]
fn a_new_computer_in_the_place_of_a_lost_one_has_another_key() {
    let (host, mut pc, mut laptop, recovery) = two();
    let github = pc.login("GitHub", "one", START);
    pc.exchange(&host, START);
    laptop.exchange(&host, START);
    let (mut new, notices) = Computer::with_words("pc", &host, &recovery);
    assert_eq!(notices, []);
    new.vault().was_lost(START + DAY).unwrap();
    assert_eq!(new.vault().removed()[0].knew, [github.as_str()]);
    new.set(&github, "password", "two", START + 2 * DAY);
    new.exchange(&host, START + 2 * DAY);
    assert_eq!(laptop.exchange(&host, START + 2 * DAY), []);
    assert_eq!(laptop.field(&github, "password").as_deref(), Some("two"));
    assert_eq!(pc.exchange(&host, START + 3 * DAY), [Notice::Removed]);
    assert_eq!(pc.field(&github, "password").as_deref(), Some("one"));
    assert!(same(&new, &laptop));
}

#[test]
fn new_words_take_the_place_of_the_old_ones_on_both() {
    let (host, mut pc, mut laptop, old) = two();
    let github = pc.login("GitHub", "one", START);
    pc.exchange(&host, START);
    laptop.exchange(&host, START);
    pc.exchange(&host, START);
    let new = RecoveryKey::generate();
    pc.vault().change_words(&new, START + DAY).unwrap();
    assert_eq!(pc.vault().recovery_id().unwrap(), Some(new.id()));
    pc.exchange(&host, START + DAY);
    assert_eq!(laptop.exchange(&host, START + DAY), []);
    laptop.set(&github, "password", "two", START + 2 * DAY);
    laptop.exchange(&host, START + 2 * DAY);
    pc.exchange(&host, START + 2 * DAY);
    assert_eq!(laptop.vault().recovery_id().unwrap(), Some(new.id()));
    assert_eq!(pc.field(&github, "password").as_deref(), Some("two"));
    let there = pc.get(&host);
    assert!(Set::open(&there, &old).is_err());
    assert_eq!(Set::open(&there, &new).unwrap().count(), 1);
    assert_eq!(laptop.vault().paper().unwrap().line, new.git_key().public());
}

/// The laptop has a newer Doma, which seals an entry in a way that this one doesn't know.
#[test]
fn what_a_newer_doma_has_written_stays_as_it_is() {
    let (host, mut pc, mut laptop, _) = two();
    let github = pc.login("GitHub", "one", START);
    pc.exchange(&host, START);
    laptop.exchange(&host, START);
    let newer = b"DOMA KEYS 2\nwhatever".to_vec();
    let other = "entries/0/000000000000000000000000000000a".to_owned();
    let other = format!("{}a", &other[..other.len() - 1]);
    let other = other[..41].to_owned();
    for name in [&github, &other] {
        laptop = laptop.seals_as_a_newer_doma(name, &newer, &host, START);
    }
    let there = laptop.get(&host);
    pc.vault().take_in(&there, START + 1).unwrap();
    assert_eq!(pc.vault().newer(), 2);
    pc.login("Bank", "two", START + 1);
    let sent = pc.vault().to_send(&there, START + 1).unwrap().unwrap();
    assert_eq!((&sent[&github], &sent[&other]), (&newer, &newer));
    assert_eq!(pc.field(&github, "password").as_deref(), Some("one"));
    let set = |entry: &mut Entry, at| entry.set("password", Some("two"), at);
    assert!(pc.vault().change(&github, START + 2, set).is_err());
    let entry = Entry::new(
        "login",
        Stamp {
            time: START,
            by: "pc".into(),
        },
    );
    assert!(pc.vault().put_all([(other.clone(), entry)].into()).is_err());
    let (folder, own) = (pc.folder(), pc.own.clone());
    drop(pc.vault.take());
    let again = Vault::open(&folder, own, "pc").unwrap();
    assert_eq!((again.newer(), again.unreadable()), (2, 0));
}

/// Everybody with the repository can write the first line of a newer Doma into a file. If that counted, nobody could change or delete this entry any
/// more, on any computer, until a Doma that never comes.
#[test]
fn nobody_with_the_repository_can_pretend_to_be_a_newer_doma() {
    let (host, mut pc, _, _) = two();
    let github = pc.login("GitHub", "one", START);
    pc.exchange(&host, START);
    let mut there = pc.get(&host);
    let other = format!("entries/0/{}a", "0".repeat(30));
    for name in [&github, &other] {
        there.insert(name.clone(), b"DOMA KEYS 2\nwhatever".to_vec());
    }
    let notices = pc.vault().take_in(&there, START + 1).unwrap();
    assert!(
        matches!(&notices[..], [Notice::NotWhole, Notice::Strange(names)] if names.len() == 2),
        "{notices:?}"
    );
    assert_eq!(pc.vault().newer(), 0);
    pc.set(&github, "password", "two", START + 2);
    let sent = pc.vault().to_send(&there, START + 2).unwrap().unwrap();
    assert!(!sent.contains_key(&other), "it goes on to the others");
    let pc = pc.reopened();
    assert_eq!(pc.field(&github, "password").as_deref(), Some("two"));
}

/// The laptop is gone by now, so this computer is the only one that still has what it has written last.
#[test]
fn an_old_set_takes_the_place_of_nothing_that_a_newer_doma_has_written() {
    let (host, mut pc, mut laptop, _) = two();
    let github = pc.login("GitHub", "one", START);
    pc.exchange(&host, START);
    laptop.exchange(&host, START);
    let (first, last) = (b"DOMA KEYS 2\nfirst", b"DOMA KEYS 2\nlast");
    let laptop = laptop.seals_as_a_newer_doma(&github, first, &host, START);
    let old = laptop.get(&host);
    laptop.seals_as_a_newer_doma(&github, last, &host, START + 1);
    pc.exchange(&host, START + 1);
    let notices = pc.vault().take_in(&old, START + 2).unwrap();
    assert!(
        matches!(notices[..], [Notice::WentBack { there: Some(_) }]),
        "{notices:?}"
    );
    let sent = pc.vault().to_send(&old, START + 2).unwrap().unwrap();
    assert_eq!(sent[&github], last);
}

#[test]
fn a_file_that_is_damaged_here_comes_back_from_the_other_computer() {
    let (host, mut pc, _, _) = two();
    let github = pc.login("GitHub", "one", START);
    let bank = pc.login("Bank", "two", START);
    pc.exchange(&host, START);
    for place in [&github, &format!("second/{github}")] {
        std::fs::write(pc.folder().join(place), b"half of i").unwrap();
    }
    pc.vault = Some(Vault::open(&pc.folder(), pc.own.clone(), "pc").unwrap());
    assert_eq!(pc.vault().unreadable(), 1);
    assert_eq!(pc.field(&github, "password"), None);
    assert_eq!(pc.field(&bank, "password").as_deref(), Some("two"));
    assert_eq!(pc.exchange(&host, START), []);
    assert_eq!(pc.vault().unreadable(), 0);
    assert_eq!(pc.field(&github, "password").as_deref(), Some("one"));
}

/// The small files are gone, such as with a damaged disk, and only the set is there.
#[test]
fn the_words_open_the_files_of_this_computer_again() {
    let (host, mut pc, _, recovery) = two();
    let github = pc.login("GitHub", "one", START);
    let folder = pc.folder();
    drop(pc.vault.take());
    let empty = || Arc::<InMemory>::default();
    // Never a new beginning on top of entries that are there.
    let begun = Vault::begin(&folder, empty(), "pc").unwrap_err();
    assert!(matches!(begun, doma_vault::Error::Damaged));
    let other = RecoveryKey::generate();
    assert!(Vault::again(&folder, empty(), "pc", &other, START).is_err());
    pc.own = empty();
    pc.vault = Some(Vault::again(&folder, pc.own.clone(), "pc", &recovery, START).unwrap());
    assert_eq!(pc.field(&github, "password").as_deref(), Some("one"));
    let mut pc = pc.reopened();
    pc.exchange(&host, START);
    let there = pc.get(&host);
    assert_eq!(Set::open(&there, &recovery).unwrap().count(), 1);
}

/// A laptop that is on its way out still has the key at this moment.
#[test]
fn what_a_removed_computer_writes_in_the_last_moment_doesnt_count() {
    let (host, mut pc, mut laptop, _) = two();
    let github = pc.login("GitHub", "one", START);
    pc.exchange(&host, START);
    laptop.exchange(&host, START);
    pc.exchange(&host, START);
    pc.vault()
        .remove_computer("laptop", None, START + DAY)
        .unwrap();
    // The PC hasn't told anybody yet.
    laptop.set(&github, "password", "of the thief", START + 2 * DAY);
    laptop.login("Bank", "of the thief", START + 2 * DAY);
    laptop.exchange(&host, START + 2 * DAY);
    pc.exchange(&host, START + 3 * DAY);
    assert_eq!(pc.field(&github, "password").as_deref(), Some("one"));
    assert_eq!(pc.vault().entries().count(), 1);
    assert_eq!(laptop.exchange(&host, START + 3 * DAY), [Notice::Removed]);
    // It can come back with a yes, and then what it had counts.
    let there = laptop.get(&host);
    let (_, files) = laptop.vault().ask(&there).unwrap();
    pc.vault().take_in(&files, START + 4 * DAY).unwrap();
    let asks = pc.vault().asking().unwrap();
    pc.vault().allow(&asks[0], START + 4 * DAY).unwrap();
    pc.exchange(&host, START + 4 * DAY);
    let there = laptop.get(&host);
    let came = laptop.vault().asked(&there, Some(&asks[0].code)).unwrap();
    assert_eq!(came, Asked::LetIn);
    laptop.enter(&there, None).unwrap();
    laptop.exchange(&host, START + 4 * DAY);
    pc.exchange(&host, START + 4 * DAY);
    assert!(same(&pc, &laptop));
    assert_eq!(pc.vault().entries().count(), 2);
}

/// The other computer would refuse the whole set because of one entry.
#[test]
fn an_entry_that_is_far_too_large_never_gets_in() {
    let (host, mut pc, mut laptop, _) = two();
    let name = pc.login("GitHub", "one", START);
    let long = |entry: &mut Entry, at| entry.set("note", Some(&"x".repeat(2 << 20)), at);
    let refused = pc.vault().change(&name, START, long).unwrap_err();
    assert!(refused.to_string().contains("too large"), "{refused}");
    assert_eq!(pc.field(&name, "note"), None);
    pc.exchange(&host, START);
    assert_eq!(laptop.exchange(&host, START), []);
    assert_eq!(laptop.field(&name, "password").as_deref(), Some("one"));
}

/// A new computer asks, and whoever has the repository answers before the owner does: with a set, words and a `pc` of their own.
#[test]
fn a_stranger_cant_let_a_computer_in() {
    let (host, mut pc, mut laptop, _) = two();
    pc.login("GitHub", "one", START);
    pc.exchange(&host, START);
    laptop.exchange(&host, START);
    pc.exchange(&host, START);
    let mut new = Computer::begun("new");
    let bank = new.login("Bank", "b", START);
    let there = new.get(&host);
    let (asking, files) = new.vault().ask(&there).unwrap();

    let elsewhere = Host::new();
    let mut theirs = Computer::first("pc", &RecoveryKey::generate());
    theirs.exchange(&elsewhere, START);
    let mut own = theirs.get(&elsewhere);
    let text = |files: &Files| String::from_utf8(files["secrets/keys.toml"].clone()).unwrap();
    let list = doma_secrets::add_keys(&text(&own), &text(&files)).unwrap();
    own.insert("secrets/keys.toml".into(), list.into_bytes());
    theirs.vault().take_in(&own, START).unwrap();
    let asks = theirs.vault().asking().unwrap();
    let ask = asks.iter().find(|ask| ask.computer == "new").unwrap();
    theirs.vault().allow(ask, START).unwrap();
    let fake = theirs.vault().to_send(&files, START).unwrap().unwrap();
    // The owner has compared the code with that of the real PC, and says so before anybody has answered.
    let code = Some(asking.code.as_str());
    let came = new.vault().asked(&fake, code).unwrap();
    assert!(
        matches!(&came, Asked::Compare(other) if *other != asking.code),
        "{came:?}"
    );
    assert!(new.enter(&fake, None).is_err());

    // The laptop was stolen and is off the list. The thief answers, and makes the others look as they were before that.
    laptop.vault().take_in(&files, START).unwrap();
    let asks = laptop.vault().asking().unwrap();
    laptop.vault().allow(&asks[0], START).unwrap();
    let old = laptop.vault().to_send(&files, START).unwrap().unwrap();
    pc.vault().remove_computer("laptop", None, START).unwrap();
    pc.exchange(&host, START);
    let there = new.get(&host);
    let Asked::Send(files) = new.vault().asked(&there, None).unwrap() else {
        panic!("it asks those who are left");
    };
    let Access::Asking { code, .. } = new.vault().access().unwrap() else {
        panic!("it asks");
    };
    pc.vault().take_in(&files, START).unwrap();
    let asks = pc.vault().asking().unwrap();
    assert_eq!(asks[0].code, code);
    let came = new.vault().asked(&old, Some(&code)).unwrap();
    assert!(
        matches!(&came, Asked::Compare(other) if *other != code),
        "{came:?}"
    );
    assert!(new.enter(&old, None).is_err());

    // After all of that, the real one lets it in.
    pc.vault().allow(&asks[0], START).unwrap();
    let there = pc.vault().to_send(&files, START).unwrap().unwrap();
    assert_eq!(
        new.vault().asked(&there, Some(&code)).unwrap(),
        Asked::LetIn
    );
    assert_eq!(new.enter(&there, None).unwrap(), []);
    assert_eq!(new.vault().computers().unwrap(), ["new", "pc"]);
    assert_eq!(new.field(&bank, "password").as_deref(), Some("b"));
}

/// Everybody with the repository can write into the list of computers, and nothing of that counts without a signature. It must not get into our own
/// list either: that one would grow with each look, until nobody can read it any more, and with it this computer couldn't open its entries.
#[test]
fn nobody_with_the_repository_can_fill_the_list_of_computers() {
    const LIST: &str = "secrets/keys.toml";
    let (host, mut pc, mut laptop, _) = two();
    let github = pc.login("GitHub", "one", START);
    laptop.exchange(&host, START);
    pc.exchange(&host, START);
    let good = pc.get(&host);
    let list = String::from_utf8(good[LIST].clone()).unwrap();
    let mut asks = Computer::begun("x");
    let (_, asked) = asks.vault().ask(&good).unwrap();
    let asked = String::from_utf8(asked[LIST].clone()).unwrap();
    let own = asked.split("[asking.x]\n").nth(1).unwrap();
    let valid = list.split("proofs = [\"").nth(1).unwrap();
    let valid = valid.split('"').next().unwrap().to_uppercase();
    // Small enough for a list of many computers, and as large as a file can be.
    for (round, count) in [20, 20, 20, 20, 20, 160, 160, 160].into_iter().enumerate() {
        let more = |what: &str| -> String {
            let names = (0..count).map(|at| format!("\n[{what}.n{round}-{at}]\n{own}"));
            names.collect()
        };
        // Signatures that are none, and a good one in other letters.
        let proofs = (0..count * 5).map(|at| format!("\"{:0128x}\", ", round * 1_000 + at));
        let odd = proofs.collect::<String>() + &format!("\"{}\", ", valid.to_uppercase());
        let mut there = good.clone();
        let filled = list.replace("proofs = [", &format!("proofs = [{odd}"));
        let filled = filled + &more("computers") + &more("asking");
        assert!(filled.len() < 1 << 20, "{}", filled.len());
        there.insert(LIST.into(), filled.into_bytes());
        pc.vault().take_in(&there, START).unwrap();
        // The new computer waits for an answer, and hears this.
        let _ = asks.vault().asked(&there, None);
        (pc, asks) = (pc.reopened(), asks.reopened());
    }
    assert_eq!(pc.vault().computers().unwrap(), ["laptop", "pc"]);
    assert!(matches!(asks.vault().access(), Ok(Access::Asking { .. })));
    pc.set(&github, "password", "two", START + 1);
    pc.exchange(&host, START + 1);
    assert_eq!(pc.get(&host)[LIST], good[LIST]);
}

/// The disk has damaged the key that is for all computers. This one has its own copy, and the words have signed the other one.
#[test]
fn a_damaged_key_of_the_set_stops_nothing() {
    let (host, mut pc, mut laptop, _) = two();
    let github = pc.login("GitHub", "one", START);
    pc.exchange(&host, START);
    laptop.exchange(&host, START);
    pc.exchange(&host, START);
    let sets = host.sets();
    for twice in [false, true] {
        for junk in [&b""[..], b"age-encryption.org/v1\n", b"\xff"] {
            std::fs::write(pc.folder().join("secrets/vault.age"), junk).unwrap();
            if twice {
                std::fs::write(pc.folder().join("second/secrets/vault.age"), junk).unwrap();
            } else {
                pc = pc.reopened();
            }
            assert_eq!(pc.exchange(&host, START), []);
            pc = pc.reopened();
            assert_eq!(pc.exchange(&host, START), []);
            assert!(!pc.vault().needs_words().unwrap());
            assert!(pc.vault().is_together().unwrap());
        }
    }
    assert_eq!(host.sets(), sets);
    assert_eq!(pc.field(&github, "password").as_deref(), Some("one"));
}

/// The file with the list of computers opens nothing, so without it nobody may lose what is here.
#[test]
fn a_damaged_list_of_computers_closes_nothing() {
    let (host, mut pc, mut laptop, _) = two();
    let github = pc.login("GitHub", "one", START);
    pc.exchange(&host, START);
    laptop.exchange(&host, START);
    for junk in [&b"schema = "[..], b"\xff", b"[["] {
        std::fs::write(pc.folder().join("secrets/keys.toml"), junk).unwrap();
        pc = pc.reopened();
        assert_eq!(pc.field(&github, "password").as_deref(), Some("one"));
        pc.exchange(&host, START);
        assert_eq!(pc.vault().computers().unwrap(), ["laptop", "pc"]);
    }
}

/// The laptop has a newer Doma and has changed an entry that was changed here, too, and nobody has sent that yet.
#[test]
fn a_change_from_here_stays_beside_what_a_newer_doma_has_written() {
    let (host, mut pc, mut laptop, _) = two();
    let github = pc.login("GitHub", "one", START);
    pc.exchange(&host, START);
    laptop.exchange(&host, START);
    laptop.set(&github, "note", "of the laptop", START + 1);
    laptop.exchange(&host, START + 1);
    let version = "DOMA KEYS ".len();
    let mut file = laptop.get(&host)[&github].clone();
    file[version] = b'2';
    let laptop = laptop.seals_as_a_newer_doma(&github, &file, &host, START + 1);
    let there = laptop.get(&host);

    pc.set(&github, "password", "two", START + 2);
    pc.vault().take_in(&there, START + 2).unwrap();
    // The next time that somebody unlocks the screen.
    let mut pc = pc.reopened();
    assert_eq!(pc.field(&github, "password").as_deref(), Some("two"));
    assert_eq!(pc.vault().newer(), 1);
    // The laptop gets lost before this computer is updated, so there is another key.
    pc.vault()
        .remove_computer("laptop", None, START + 3)
        .unwrap();
    let pc = pc.reopened();

    // The update: this Doma can read it.
    let mut found = Vec::new();
    let mut folders = vec![pc.folder()];
    while let Some(folder) = folders.pop() {
        for file in std::fs::read_dir(folder).unwrap().flatten() {
            let path = file.path();
            match path.is_dir() {
                true => folders.push(path),
                false => found.push(path),
            }
        }
    }
    let is_newer = |path: &PathBuf| std::fs::read(path).unwrap().starts_with(b"DOMA KEYS 2\n");
    let newer = found.into_iter().find(is_newer).expect("it is still here");
    let mut file = std::fs::read(&newer).unwrap();
    file[version] = b'1';
    std::fs::write(&newer, file).unwrap();
    let mut pc = pc.reopened_without_looking();
    assert_eq!((pc.vault().newer(), pc.vault().unreadable()), (0, 0));
    assert_eq!(pc.field(&github, "password").as_deref(), Some("two"));
    assert_eq!(pc.field(&github, "note").as_deref(), Some("of the laptop"));
    let mut pc = pc.reopened();
    pc.exchange(&host, START + 4);
    pc.exchange(&host, START + 4);
    assert!(pc.vault().is_together().unwrap());
}

/// Somebody makes new words on both, before either knows of the other's.
#[test]
fn two_new_papers_at_once_end_with_one() {
    let (host, mut pc, mut laptop, _) = two();
    let github = pc.login("GitHub", "one", START);
    for _ in 0..2 {
        pc.exchange(&host, START);
        laptop.exchange(&host, START);
    }
    let (one, two) = (RecoveryKey::generate(), RecoveryKey::generate());
    pc.vault().change_words(&one, START + DAY).unwrap();
    laptop.vault().change_words(&two, START + DAY + 1).unwrap();
    for _ in 0..3 {
        pc.exchange(&host, START + 2 * DAY);
        laptop.exchange(&host, START + 2 * DAY);
    }
    let sets = host.sets();
    assert_eq!(pc.exchange(&host, START + 2 * DAY), []);
    assert_eq!(laptop.exchange(&host, START + 2 * DAY), []);
    assert_eq!(host.sets(), sets, "it never ends");
    assert!(same(&pc, &laptop));
    let counts = pc.vault().recovery_id().unwrap();
    assert_eq!(laptop.vault().recovery_id().unwrap(), counts);
    let words = [&one, &two];
    let words = words.into_iter().find(|key| Some(key.id()) == counts);
    let words = words.expect("one of the two papers counts");
    assert_eq!(pc.vault().paper().unwrap().line, words.git_key().public());
    let set = Set::open(&pc.get(&host), words).unwrap();
    assert!(set.is_vouched);
    let (new, _) = Computer::with_words("new", &host, words);
    assert_eq!(new.field(&github, "password").as_deref(), Some("one"));
}

#[test]
fn a_computer_with_another_name_is_the_same_one() {
    let (host, mut pc, mut laptop, recovery) = two();
    pc.login("GitHub", "one", START);
    pc.exchange(&host, START);
    laptop.exchange(&host, START);
    pc.exchange(&host, START);
    pc.name = "desk".into();
    let mut pc = pc.reopened();
    let github = pc.login("npm", "two", START + 1);
    assert_eq!(pc.exchange(&host, START + 1), []);
    assert_eq!(laptop.exchange(&host, START + 1), []);
    assert_eq!(laptop.vault().computers().unwrap(), ["desk", "laptop"]);
    assert_eq!(laptop.field(&github, "password").as_deref(), Some("two"));
    let set = Set::open(&laptop.get(&host), &recovery).unwrap();
    assert_eq!(set.computers, ["desk", "laptop"]);
    laptop
        .vault()
        .remove_computer("desk", None, START + 2)
        .unwrap();
    laptop.exchange(&host, START + 2);
    assert_eq!(pc.exchange(&host, START + 2), [Notice::Removed]);
}

/// Somebody brings the setup of `pc` to `laptop`, which has the entries already. From the next version of the system on, both have that name.
#[test]
fn a_computer_that_gets_the_name_of_another_one_is_still_itself() {
    let (host, mut pc, mut laptop, _) = two();
    let github = pc.login("GitHub", "one", START);
    pc.exchange(&host, START);
    laptop.exchange(&host, START);
    laptop.name = "pc".into();
    let mut laptop = laptop.reopened();
    assert_eq!(laptop.vault().computers().unwrap(), ["laptop", "pc"]);
    assert_eq!(laptop.vault().computer(), "laptop");
    // It is the other one that can go, and not this one.
    let itself = laptop.vault().remove_computer("laptop", None, START + 1);
    assert!(itself.is_err());
    laptop
        .vault()
        .remove_computer("pc", None, START + 1)
        .unwrap();
    laptop.set(&github, "password", "two", START + 1);
    laptop.exchange(&host, START + 1);
    assert_eq!(pc.exchange(&host, START + 1), [Notice::Removed]);
    assert_eq!(pc.field(&github, "password").as_deref(), Some("one"));
    // Then the name is free.
    let mut laptop = laptop.reopened();
    assert_eq!(laptop.vault().computers().unwrap(), ["pc"]);
    assert_eq!(laptop.vault().computer(), "pc");
}

/// A carrier that says that an old set was sent.
#[test]
fn an_old_set_that_was_sent_changes_nothing() {
    let (host, mut pc, mut laptop, _) = two();
    let old = pc.get(&host);
    let github = pc.login("GitHub", "one", START);
    pc.exchange(&host, START);
    laptop.exchange(&host, START);
    pc.set(&github, "password", "two", START + 1);
    pc.exchange(&host, START + 1);
    let _ = pc.vault().sent(&old);
    let notices = pc.vault().take_in(&old, START + 2).unwrap();
    assert!(
        matches!(notices[..], [Notice::WentBack { .. }]),
        "{notices:?}"
    );
}

/// Each takes the other one off the list before it hears of that. Whoever was first stays, and the other one can come back.
#[test]
fn two_computers_that_remove_each_other_arent_lost() {
    let (host, mut pc, mut laptop, recovery) = two();
    let github = pc.login("GitHub", "one", START);
    for _ in 0..2 {
        pc.exchange(&host, START);
        laptop.exchange(&host, START);
    }
    pc.vault()
        .remove_computer("laptop", None, START + 1)
        .unwrap();
    laptop
        .vault()
        .remove_computer("pc", None, START + 2)
        .unwrap();
    pc.exchange(&host, START + 3);
    assert_eq!(laptop.exchange(&host, START + 3), [Notice::Removed]);
    assert_eq!(pc.exchange(&host, START + 4), []);
    assert_eq!(laptop.field(&github, "password").as_deref(), Some("one"));
    let there = laptop.get(&host);
    laptop.enter(&there, Some(&recovery)).unwrap();
    laptop.exchange(&host, START + 5);
    pc.exchange(&host, START + 5);
    laptop.exchange(&host, START + 5);
    assert!(same(&pc, &laptop));
    assert_eq!(pc.vault().computers().unwrap(), ["laptop", "pc"]);
}

/// The new laptop has the name of the one before, and nobody has the paper at hand.
#[test]
fn a_computer_that_takes_a_place_with_a_code_can_say_that_the_other_one_was_lost() {
    let (host, mut pc, mut laptop, _) = two();
    let github = pc.login("GitHub", "one", START);
    laptop
        .vault()
        .note_own_key("ssh-ed25519 AAAAstolen", START)
        .unwrap();
    for _ in 0..2 {
        pc.exchange(&host, START);
        laptop.exchange(&host, START);
    }
    let mut new = Computer::begun("laptop");
    let there = new.get(&host);
    let (asking, files) = new.vault().ask(&there).unwrap();
    pc.vault().take_in(&files, START).unwrap();
    let asks = pc.vault().asking().unwrap();
    assert_eq!(asks[0].code, asking.code);
    pc.vault().allow(&asks[0], START + DAY).unwrap();
    let there = pc.vault().to_send(&files, START + DAY).unwrap().unwrap();
    let came = new.vault().asked(&there, Some(&asking.code)).unwrap();
    assert_eq!(came, Asked::LetIn);
    assert_eq!(new.enter(&there, None).unwrap(), []);
    assert!(new.vault().took_a_place() && !pc.vault().took_a_place());
    new.vault().was_lost(START + 2 * DAY).unwrap();
    let removed = new.vault().removed();
    assert_eq!(removed[0].line.as_deref(), Some("ssh-ed25519 AAAAstolen"));
    assert_eq!(removed[0].knew, [github.as_str()]);
}

/// The clock of the laptop was an hour ahead when somebody changed a password there, and right after that it was gone.
#[test]
fn a_lost_laptop_knew_what_it_has_written_itself_whatever_its_clock_says() {
    let (host, mut pc, mut laptop, _) = two();
    let hour = DAY / 24;
    let github = laptop.login("GitHub", "one", START + hour);
    laptop.exchange(&host, START + hour);
    pc.exchange(&host, START);
    pc.vault().remove_computer("laptop", None, START).unwrap();
    assert_eq!(pc.vault().removed()[0].knew, [github.as_str()]);
    pc.set(&github, "password", "two", START + 1);
    assert!(pc.vault().removed()[0].knew.is_empty());
}
