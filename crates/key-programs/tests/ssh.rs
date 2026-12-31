//! The language of the SSH agent with the real `ssh`, `ssh-add` and `ssh-keygen`, against real servers on this computer. What Doma Keys makes of
//! it, such as questions, is in `services/keys/tests/ssh.rs`.

mod common;

use common::{Sshd, command, find, keygen, run, text};
use doma_key_programs::agent::{Asked, Server, Store, Talk, Use};
use doma_key_programs::keys::{Key, checksum, kind_of, public_of, tidy};
use doma_key_programs::wire::Writer;
use doma_keys::{Kind, NewEntry, Secret, field};
use std::fs;
use std::io::{Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};

/// Says yes to everybody, and keeps in mind what they wanted.
#[derive(Default)]
struct Keys {
    keys: Mutex<Vec<Key>>,
    asked: Mutex<Vec<(Use, usize)>>,
}

impl Store for Keys {
    fn keys(&self, _: Option<&Server>, _: &[Server]) -> Vec<(Vec<u8>, String)> {
        let keys = self.keys.lock().unwrap();
        let keys = keys
            .iter()
            .map(|key| (key.public.clone(), key.comment.clone()));
        keys.collect()
    }

    fn allow(&self, asked: &Asked) -> Option<Key> {
        let asks = (asked.what.clone(), asked.through.len());
        self.asked.lock().unwrap().push(asks);
        let keys = self.keys.lock().unwrap();
        keys.iter().find(|key| key.public == asked.key).cloned()
    }

    fn keep(&self, key: Key) -> bool {
        self.keys.lock().unwrap().push(key);
        true
    }
}

struct Place {
    folder: tempfile::TempDir,
    keys: Arc<Keys>,
}

impl Place {
    fn new() -> Place {
        let folder = tempfile::tempdir().unwrap();
        for name in ["authorized", "known", "ssh_config"] {
            fs::write(folder.path().join(name), "").unwrap();
        }
        let keys = Arc::new(Keys::default());
        let listener = UnixListener::bind(folder.path().join("agent")).unwrap();
        let store = keys.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let store = store.clone();
                std::thread::spawn(move || Talk::default().run(stream, &*store));
            }
        });
        Place { folder, keys }
    }

    fn path(&self) -> &Path {
        self.folder.path()
    }

    fn with(&self, program: &str) -> Command {
        let mut command = command(self.path(), program);
        command.env("SSH_AUTH_SOCK", self.path().join("agent"));
        command
    }

    fn add(&self, file: &Path) {
        run(self.with("ssh-add").arg("-q").arg(file));
    }

    fn ssh(&self, server: &Sshd) -> Command {
        let mut ssh = self.with("ssh");
        let known = self.path().join("known");
        ssh.arg("-F")
            .arg(self.path().join("ssh_config"))
            .arg("-o")
            .arg(format!("UserKnownHostsFile={}", known.display()))
            .args(["-o", "GlobalKnownHostsFile=/dev/null"])
            .args(["-o", "BatchMode=yes"])
            .args(["-p", &server.port.to_string(), "127.0.0.1"]);
        ssh
    }
}

fn public(file: &Path) -> String {
    fs::read_to_string(format!("{}.pub", file.display())).unwrap()
}

/// `ssh-keygen` 10.6 makes one that holds against a quantum computer, and older ones don't know it.
fn new_kind(folder: &Path, name: &str) -> Option<PathBuf> {
    let path = folder.join(name);
    let mut make = Command::new("ssh-keygen");
    make.args(["-q", "-t", "mldsa44-ed25519", "-N", "", "-C", name, "-f"]);
    let made = make.arg(&path).output().unwrap().status.success();
    if !made {
        eprintln!("this ssh-keygen has no mldsa44-ed25519");
    }
    made.then_some(path)
}

#[test]
fn every_kind_of_key_signs_in_and_comes_back_out() {
    let place = Place::new();
    let server = Sshd::start(place.path(), "a", "");
    let known = server.known_as(&format!("[127.0.0.1]:{}", server.port));
    fs::write(place.path().join("known"), known).unwrap();
    let mut files: Vec<PathBuf> = [
        ("e", "ed25519"),
        ("r.2048", "rsa"),
        ("s.4096", "rsa"),
        ("p.256", "ecdsa"),
        ("p.384", "ecdsa"),
        ("p.521", "ecdsa"),
    ]
    .iter()
    .map(|(name, kind)| keygen(place.path(), name, kind, ""))
    .collect();
    files.extend(new_kind(place.path(), "both"));
    let mut kinds = Vec::new();
    for path in files {
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        // `ssh-add` reads the file, also an old one, so Doma has no code for that.
        let line = public(&path);
        fs::write(place.path().join("authorized"), &line).unwrap();
        place.keys.keys.lock().unwrap().clear();
        place.add(&path);
        assert_eq!(run(place.with("ssh-add").arg("-L")).trim(), line.trim());
        assert_eq!(
            run(place.ssh(&server).arg("echo in")).trim(),
            "in",
            "{name}"
        );
        let key = place.keys.keys.lock().unwrap()[0].clone();
        kinds.push(kind_of(&key.public));
        assert_eq!(public_of(&line).as_ref(), Some(&key.public));
        assert!(line.starts_with(&key.line()), "{name}");
        let shown = run(place.with("ssh-keygen").arg("-lf").arg(&path));
        assert!(shown.contains(&checksum(&key.public)), "{shown}");

        // The way back to a file, and the same key always has the same text.
        let out = place.path().join(format!("{name}-out"));
        let file = key.file().unwrap();
        fs::write(&out, &**file).unwrap();
        run(Command::new("chmod").arg("600").arg(&out));
        let read = run(place.with("ssh-keygen").args(["-y", "-f"]).arg(&out));
        assert_eq!(read.trim(), key.line(), "{name}");
        let back = Key::from_file(&file).unwrap();
        assert_eq!(back.public, key.public);
        assert_eq!(back.file().unwrap(), file);
        // Written by OpenSSH, with a name and a random number in it.
        let theirs = fs::read_to_string(&path).unwrap();
        assert_eq!(Key::from_file(&theirs).unwrap().file().unwrap(), file);
    }
    assert_eq!(
        kinds[..6],
        [
            "Ed25519",
            "RSA, 2048 bits",
            "RSA, 4096 bits",
            "ECDSA, 256 bits",
            "ECDSA, 384 bits",
            "ECDSA, 521 bits"
        ]
    );
}

/// GitLab has such a key, and `ssh` 10.6 asks for it first. Without it, nobody would know that it is GitLab.
#[test]
fn a_server_with_a_newer_kind_of_key_proves_who_it_is() {
    let place = Place::new();
    let Some(host_key) = new_kind(place.path(), "newer") else {
        return;
    };
    let server = Sshd::start(
        place.path(),
        "a",
        &format!("HostKey {}", host_key.display()),
    );
    let line = public(&host_key);
    fs::write(
        place.path().join("known"),
        format!("[127.0.0.1]:{} {line}", server.port),
    )
    .unwrap();
    let key = Key::new("PC").unwrap();
    fs::write(place.path().join("authorized"), key.line()).unwrap();
    place.keys.keys.lock().unwrap().push(key);
    run(place.ssh(&server).arg("true"));
    let asked = place.keys.asked.lock().unwrap();
    let Use::SignIn { server, .. } = &asked[0].0 else {
        panic!("{asked:?}");
    };
    assert_eq!(server.as_ref(), public_of(&line).as_ref());
}

#[test]
fn a_key_with_a_passphrase_is_taken_over_by_ssh_add() {
    let place = Place::new();
    let path = keygen(place.path(), "locked", "ed25519", "a long word");
    let ask = place.path().join("ask");
    fs::write(&ask, "#!/bin/sh\necho a long word\n").unwrap();
    run(Command::new("chmod").arg("700").arg(&ask));
    run(place
        .with("ssh-add")
        .env("SSH_ASKPASS", &ask)
        .env("SSH_ASKPASS_REQUIRE", "force")
        .arg("-q")
        .arg(&path));
    let keys = place.keys.keys.lock().unwrap();
    assert!(public(&path).starts_with(&keys[0].line()));
    assert!(Key::from_file(&fs::read_to_string(&path).unwrap()).is_none());
}

/// Whatever comes along as the public half, the origin and the form of the file: an entry is about the private key in it.
#[test]
fn an_entry_says_what_its_key_says() {
    let folder = tempfile::tempdir().unwrap();
    let file = keygen(folder.path(), "one", "ed25519", "");
    let theirs = fs::read_to_string(&file).unwrap();
    let other = Key::new("other").unwrap();
    let mut entry = NewEntry::ssh_key("One", Secret::new(theirs.as_str()))
        .with(field::PUBLIC_KEY, &other.line());
    tidy(&mut entry).unwrap();
    let key = Key::from_file(&theirs).unwrap();
    assert_eq!(entry.plain(field::PUBLIC_KEY), key.line());
    assert_eq!(entry.plain(field::FROM), key.origin());
    assert_eq!(entry.plain(field::TITLE), "One");
    let same = entry.clone();
    tidy(&mut entry).unwrap();
    assert_eq!(entry, same);
    for broken in [
        "made-up private key",
        &theirs.replace("b3Bl", "c3Bl"),
        &theirs[..theirs.len() / 2],
    ] {
        let mut entry = NewEntry::ssh_key("One", Secret::new(broken));
        let error = tidy(&mut entry).unwrap_err();
        assert!(!error.contains("made-up"), "{error}");
    }
    let mut token = NewEntry::new(Kind::Token, "x");
    tidy(&mut token).unwrap();
}

/// `ssh-add` can be any program.
#[test]
fn a_key_with_numbers_of_any_length_costs_nothing() {
    use doma_key_programs::wire::Reader;
    let begin = std::time::Instant::now();
    for length in [0, 1, 2101, 60_000] {
        let number = vec![0xff; length];
        let parts = (0..6).fold(Writer::default().string(b"ssh-rsa"), |all, _| {
            all.string(&number)
        });
        let whole = parts.string(b"name").0;
        assert!(Key::read(&mut Reader::new(&whole)).is_none(), "{length}");
    }
    assert!(begin.elapsed().as_secs() < 20);
}

#[test]
fn another_computer_is_told_from_this_one() {
    let place = Place::new();
    let first = Sshd::start(place.path(), "first", "AllowAgentForwarding yes");
    let second = Sshd::start(place.path(), "second", "");
    let name = |server: &Sshd| server.known_as(&format!("[127.0.0.1]:{}", server.port));
    fs::write(place.path().join("known"), name(&first) + &name(&second)).unwrap();
    let key = Key::new("PC").unwrap();
    fs::write(place.path().join("authorized"), key.line()).unwrap();
    place.keys.keys.lock().unwrap().push(key);
    let onward = format!(
        "{} -F none -o UserKnownHostsFile={} -o BatchMode=yes -p {} 127.0.0.1 echo two",
        find("ssh").display(),
        place.path().join("known").display(),
        second.port
    );
    let output = place.ssh(&first).args(["-A", &onward]).output().unwrap();
    assert!(output.status.success(), "{}", text(&output));
    let asked = place.keys.asked.lock().unwrap();
    let through: Vec<usize> = asked.iter().map(|(_, through)| *through).collect();
    assert_eq!(through, [0, 1]);
}

#[test]
fn a_program_that_names_no_server_or_a_wrong_one_can_not_pretend() {
    let place = Place::new();
    let key = Key::new("PC").unwrap();
    let public = key.public.clone();
    place.keys.keys.lock().unwrap().push(key);
    let mut agent = UnixStream::connect(place.path().join("agent")).unwrap();
    let mut say = |message: Writer| {
        agent
            .write_all(&Writer::default().string(&message.0).0)
            .unwrap();
        let mut size = [0; 4];
        agent.read_exact(&mut size).unwrap();
        let mut answer = vec![0; u32::from_be_bytes(size) as usize];
        agent.read_exact(&mut answer).unwrap();
        answer[0]
    };
    let request = |session: &[u8]| {
        let data = Writer::default()
            .string(session)
            .byte(50)
            .string(b"git")
            .string(b"ssh-connection")
            .string(b"publickey");
        let data = data.byte(1).string(b"ssh-ed25519").string(&public);
        Writer::default()
            .byte(13)
            .string(&public)
            .string(&data.0)
            .number(0)
    };
    // Something that nobody can explain.
    let anything = Writer::default().byte(13).string(&public);
    assert_eq!(say(anything.string(b"anything").number(0)), 5);
    // Nothing at all, and what comes from a newer one.
    assert_eq!(say(Writer::default()), 5);
    assert_eq!(say(Writer::default().byte(99)), 5);
    assert_eq!(say(request(b"one")), 14);
    let server = Key::new("server").unwrap();
    let reached = |session: &[u8], signed: &[u8]| {
        let bind = Writer::default()
            .byte(27)
            .string(b"session-bind@openssh.com")
            .string(&server.public);
        bind.string(session)
            .string(&server.sign(signed, 0).unwrap())
            .byte(0)
    };
    assert_eq!(say(reached(b"one", b"two")), 5);
    assert_eq!(say(reached(b"one", b"one")), 6);
    assert_eq!(say(request(b"two")), 5);
    assert_eq!(say(request(b"one")), 14);
    // There is no second server after one that doesn't forward.
    assert_eq!(say(reached(b"two", b"two")), 5);
    let asked = place.keys.asked.lock().unwrap();
    let servers: Vec<bool> = asked
        .iter()
        .map(|(what, _)| matches!(what, Use::SignIn { server: Some(_), user } if user == "git"))
        .collect();
    assert_eq!(servers, [false, true]);
}

#[test]
fn a_push_to_an_address_with_https_goes_through_the_key() {
    let place = Place::new();
    let settings = "[url \"git@github.com:\"]\n\tpushInsteadOf = https://github.com/\n";
    fs::write(place.path().join(".gitconfig"), settings).unwrap();
    run(place.with("git").args(["init", "-q", "p"]));
    let git = |words: &[&str]| run(place.with("git").arg("-C").arg("p").args(words));
    git(&["remote", "add", "origin", "https://github.com/sam/shop.git"]);
    assert_eq!(
        git(&["remote", "get-url", "--push", "origin"]).trim(),
        "git@github.com:sam/shop.git"
    );
}
