//! The real `ssh`, `ssh-add`, `ssh-keygen` and `git` with Doma's agent, against real servers on this computer.

mod common;

use common::{Sshd, command, find, keygen, run, text};
use doma_key_programs::fake::{Answer, Desk};
use doma_key_programs::keys::Key;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

struct Place {
    folder: tempfile::TempDir,
    desk: Arc<Desk>,
}

impl Place {
    fn new(answer: impl Fn(&str) -> Answer + Send + Sync + 'static) -> Place {
        let folder = tempfile::tempdir().unwrap();
        fs::write(folder.path().join("authorized"), "").unwrap();
        fs::write(folder.path().join("known"), "").unwrap();
        fs::write(folder.path().join("ssh_config"), "").unwrap();
        let desk = Desk::new(answer);
        desk.agent(&folder.path().join("agent"));
        Place { folder, desk }
    }

    fn path(&self) -> &Path {
        self.folder.path()
    }

    fn add(&self, file: &Path) {
        run(self.with("ssh-add").arg("-q").arg(file));
    }

    fn let_in(&self, line: &str) {
        let authorized = self.path().join("authorized");
        fs::write(
            &authorized,
            fs::read_to_string(&authorized).unwrap() + line + "\n",
        )
        .unwrap();
    }

    fn knows(&self, line: &str) {
        fs::write(self.path().join("known"), line).unwrap();
        *self.desk.known_hosts.lock().unwrap() = line.into();
    }

    fn with(&self, program: &str) -> Command {
        let mut command = command(self.path(), program);
        command.env("SSH_AUTH_SOCK", self.path().join("agent"));
        command
    }

    fn ssh_options(&self) -> Vec<String> {
        let known = self.path().join("known");
        [
            "-F".into(),
            self.path().join("ssh_config").display().to_string(),
        ]
        .into_iter()
        .chain([
            "-o".into(),
            format!("UserKnownHostsFile={}", known.display()),
        ])
        .chain([
            "-o".into(),
            "GlobalKnownHostsFile=/dev/null".into(),
            "-o".into(),
            "BatchMode=yes".into(),
        ])
        .collect()
    }

    fn ssh(&self, server: &Sshd) -> Command {
        let mut ssh = self.with("ssh");
        ssh.args(self.ssh_options())
            .args(["-p", &server.port.to_string(), "127.0.0.1"]);
        ssh
    }

    fn asked(&self) -> Vec<String> {
        self.desk.asked.lock().unwrap().clone()
    }

    fn log(&self) -> Vec<String> {
        self.desk.log.lock().unwrap().clone()
    }

    /// A project with a server for its commits.
    fn project(&self, server: &Sshd) -> PathBuf {
        let there = self.path().join("sam/shop.git");
        run(self
            .with("git")
            .args(["init", "-q", "--bare", "-b", "main"])
            .arg(&there));
        let project = self.path().join("shop");
        run(self
            .with("git")
            .args(["init", "-q", "-b", "main"])
            .arg(&project));
        let url = format!("ssh://127.0.0.1:{}{}", server.port, there.display());
        let ssh = format!("ssh {}", self.ssh_options().join(" "));
        for (name, value) in [
            ("user.name", "Sam"),
            ("user.email", "sam@example.org"),
            ("remote.origin.url", &url),
            ("remote.origin.fetch", "+refs/heads/*:refs/remotes/origin/*"),
            ("core.sshCommand", &ssh),
        ] {
            run(self
                .with("git")
                .arg("-C")
                .arg(&project)
                .args(["config", name, value]));
        }
        project
    }

    fn git(&self, project: &Path, words: &[&str]) -> std::process::Output {
        self.with("git")
            .current_dir(project)
            .args(words)
            .output()
            .unwrap()
    }
}

fn public(file: &Path) -> String {
    fs::read_to_string(file.with_extension("pub")).unwrap()
}

#[test]
fn every_kind_of_key_signs_in_and_comes_back_out() {
    let place = Place::new(|_| Answer::Once);
    let server = Sshd::start(place.path(), "a", "");
    place.knows(&server.known_as(&format!("[127.0.0.1]:{}", server.port)));
    for (name, kind) in [
        ("e", "ed25519"),
        ("r.2048", "rsa"),
        ("s.4096", "rsa"),
        ("p.256", "ecdsa"),
        ("p.384", "ecdsa"),
        ("p.521", "ecdsa"),
    ] {
        // `ssh-add` reads the file, also an old one, so Doma has no code for that.
        let path = keygen(place.path(), name, kind, "");
        let line = fs::read_to_string(format!("{}.pub", path.display())).unwrap();
        fs::write(place.path().join("authorized"), &line).unwrap();
        place.desk.keys.lock().unwrap().clear();
        place.desk.fits.lock().unwrap().clear();
        place.add(&path);
        assert_eq!(run(place.with("ssh-add").arg("-L")).trim(), line.trim());
        assert_eq!(
            run(place.ssh(&server).arg("echo in")).trim(),
            "in",
            "{name}"
        );
        // The way back to a file.
        let out = place.path().join(format!("{name}-out"));
        let file = place.desk.keys.lock().unwrap()[0].file().unwrap();
        fs::write(&out, &**file).unwrap();
        run(Command::new("chmod").arg("600").arg(&out));
        let read = run(place.with("ssh-keygen").args(["-y", "-f"]).arg(&out));
        assert_eq!(
            read.split(' ').nth(1).unwrap().trim(),
            line.split(' ').nth(1).unwrap(),
            "{name}"
        );
    }
    let asked = place.asked();
    assert!(asked[0].contains("wants to run echo in as"), "{asked:?}");
    assert!(
        asked[0].ends_with(&format!("at [127.0.0.1]:{}", server.port)),
        "{asked:?}"
    );
}

#[test]
fn a_key_with_a_passphrase_is_taken_over_by_ssh_add() {
    let place = Place::new(|_| Answer::Once);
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
    assert_eq!(
        place.desk.keys.lock().unwrap()[0].line(),
        public(&path).trim()
    );
}

#[test]
fn of_nine_keys_only_the_right_one_goes_to_a_known_server() {
    let place = Place::new(|_| Answer::Once);
    let server = Sshd::start(place.path(), "a", "MaxAuthTries 6");
    place.knows(&server.known_as(&format!("[127.0.0.1]:{}", server.port)));
    let keys: Vec<Key> = (0..9)
        .map(|n| Key::new(&format!("key {n}")).unwrap())
        .collect();
    place.let_in(&keys[8].line());
    *place.desk.keys.lock().unwrap() = keys;
    let offered = || {
        text(&place.ssh(&server).args(["-v", "true"]).output().unwrap())
            .matches("Offering public key")
            .count()
    };
    // OpenSSH 10.6 and GitHub take all of them, but older servers stop after six.
    assert_eq!(offered(), 9);
    // A server only says no to eight of them, so there is one window.
    assert_eq!(place.asked().len(), 1);

    // The usual way to help oneself: the public key in a file, and nothing else.
    let file = place.path().join("right.pub");
    fs::write(&file, place.desk.keys.lock().unwrap()[8].line()).unwrap();
    let only = ["-o", "IdentitiesOnly=yes", "-i", file.to_str().unwrap()];
    let mut ssh = place.with("ssh");
    ssh.args(place.ssh_options()).args(only).args([
        "-p",
        &server.port.to_string(),
        "127.0.0.1",
        "true",
    ]);
    run(&mut ssh);

    // The agent knows which one fits, before it says which ones it has.
    assert_eq!(offered(), 1);
    assert_eq!(place.asked().len(), 3);
}

#[test]
fn another_computer_can_not_use_the_keys() {
    let place = Place::new(|_| Answer::ForAWhile);
    let first = Sshd::start(place.path(), "first", "AllowAgentForwarding yes");
    let second = Sshd::start(place.path(), "second", "");
    let name = |server: &Sshd| server.known_as(&format!("[127.0.0.1]:{}", server.port));
    place.knows(&(name(&first) + &name(&second)));
    let key = Key::new("PC").unwrap();
    place.let_in(&key.line());
    place.desk.keys.lock().unwrap().push(key);
    let onward = format!(
        "{} {} -p {} 127.0.0.1 echo two",
        find("ssh").display(),
        place.ssh_options().join(" "),
        second.port
    );
    let output = place.ssh(&first).args(["-A", &onward]).output().unwrap();
    assert!(
        !output.status.success() && text(&output).contains("Permission denied"),
        "{}",
        text(&output)
    );
    let log = place.log();
    assert!(
        log.iter()
            .any(|line| line.starts_with("refused, because it came from another computer")),
        "{log:?}"
    );
}

#[test]
fn a_push_is_asked_about_in_plain_words_and_only_once_in_a_while() {
    let place = Place::new(|_| Answer::ForAWhile);
    let server = Sshd::start(place.path(), "a", "");
    // As with GitHub, but for this test only.
    place.knows(&server.known_as(&format!("[127.0.0.1]:{},github.test", server.port)));
    let key = Key::new("PC").unwrap();
    place.let_in(&key.line());
    place.desk.keys.lock().unwrap().push(key);
    let project = place.project(&server);
    let git = |words: &[&str]| {
        let output = place.git(&project, words);
        assert!(output.status.success(), "{words:?}: {}", text(&output));
    };
    git(&["commit", "-q", "--allow-empty", "-m", "One"]);
    git(&["push", "-q", "origin", "main"]);
    git(&["checkout", "-q", "-b", "fix-tray"]);
    for n in 0..3 {
        git(&["commit", "-q", "--allow-empty", "-m", &n.to_string()]);
    }
    git(&["push", "-q", "-u", "origin", "fix-tray"]);
    git(&["commit", "-q", "--allow-empty", "-m", "More"]);
    git(&["push", "-q"]);
    git(&["commit", "-q", "--amend", "--allow-empty", "-m", "Else"]);
    git(&["push", "-q", "--force-with-lease"]);
    git(&["push", "-q", "origin", "main:old"]);
    git(&["push", "-q", "origin", ":old"]);
    git(&["fetch", "-q"]);
    println!("{:#?}", place.log());
    let log = place.log().join("\n");
    assert!(log.contains("push 1 commits to main of "), "{log}");
    assert!(log.contains("push 3 commits to fix-tray of "), "{log}");
    assert!(log.contains(", and replace what is there"), "{log}");
    // This test is what started all of them.
    assert_eq!(place.asked().len(), 1);
}

#[test]
fn what_a_commit_says_is_proven_and_a_lie_is_not_repeated() {
    let place = Place::new(|_| Answer::ForAWhile);
    let server = Sshd::start(place.path(), "a", "");
    let key = Key::new("PC").unwrap();
    let project = place.project(&server);
    let signing = format!("key::{}", key.line());
    let allowed = place.path().join("signers");
    fs::write(&allowed, format!("sam@example.org {}\n", key.line())).unwrap();
    place.desk.keys.lock().unwrap().push(key);
    for (name, value) in [
        ("gpg.format", "ssh"),
        ("user.signingkey", &signing),
        ("commit.gpgSign", "true"),
        ("tag.gpgSign", "true"),
        ("gpg.ssh.allowedSignersFile", allowed.to_str().unwrap()),
    ] {
        run(place
            .with("git")
            .current_dir(&project)
            .args(["config", name, value]));
    }
    run(place.with("git").current_dir(&project).args([
        "commit",
        "-q",
        "--allow-empty",
        "-m",
        "Fix the tray",
        "-m",
        "More.",
    ]));
    run(place
        .with("git")
        .current_dir(&project)
        .args(["tag", "-m", "Out", "v1"]));
    let log = place.log();
    println!("{log:#?}");
    assert!(
        log[0].ends_with("wants to sign the commit \"Fix the tray\" by Sam"),
        "{log:?}"
    );
    assert!(
        log[1].ends_with("wants to sign the tag \"v1\" by Sam"),
        "{log:?}"
    );
    let checked = run(place
        .with("git")
        .current_dir(&project)
        .args(["log", "--format=%G? %GS"]));
    assert_eq!(checked.trim(), "G sam@example.org");

    // Without a file that it could be read from.
    let public = place.path().join("PC.pub");
    fs::write(&public, place.desk.keys.lock().unwrap()[0].line()).unwrap();
    let words = "echo anything | ssh-keygen -Y sign -n git -f \"$1\"";
    let _ = place
        .with("sh")
        .args(["-c", words, "sh"])
        .arg(&public)
        .output()
        .unwrap();
    let log = place.log();
    println!("{log:#?}");
    assert!(
        log.last()
            .unwrap()
            .ends_with("wants to sign something for git"),
        "{log:?}"
    );
}

#[test]
fn a_program_that_names_no_server_or_a_wrong_one_can_not_pretend() {
    use doma_key_programs::wire::{Reader, Writer};
    use std::io::{Read, Write};
    let place = Place::new(|_| Answer::ForAWhile);
    let key = Key::new("PC").unwrap();
    let public = key.public.clone();
    place.desk.keys.lock().unwrap().push(key);
    let mut agent = std::os::unix::net::UnixStream::connect(place.path().join("agent")).unwrap();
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
    assert_eq!(
        say(Writer::default()
            .byte(13)
            .string(&public)
            .string(b"anything")
            .number(0)),
        5
    );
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
    let log = place.log();
    assert_eq!(log.len(), 2, "{log:?}");
    assert!(
        log[0].ends_with("sign in as git at a server that it doesn't name"),
        "{log:?}"
    );
    assert!(
        log[1].ends_with("sign in as git at a server that Doma doesn't know"),
        "{log:?}"
    );
    let _ = Reader::new(b"");
}

/// Cargo has an SSH library of its own, which knows nothing of `session-bind@openssh.com`. So nobody can prove which server it means.
#[test]
#[ignore = "needs a cargo that may use the network"]
fn cargo_gets_a_crate_from_a_private_repository() {
    let place = Place::new(|_| Answer::Once);
    let server = Sshd::start(place.path(), "a", "");
    let known = server.known_as(&format!("[127.0.0.1]:{}", server.port));
    place.knows(&known);
    fs::create_dir(place.path().join(".ssh")).unwrap();
    fs::write(place.path().join(".ssh/known_hosts"), &known).unwrap();
    let key = Key::new("PC").unwrap();
    place.let_in(&key.line());
    place.desk.keys.lock().unwrap().push(key);
    let project = place.project(&server);
    let manifest = "[package]\nname = \"shop\"\nversion = \"1.0.0\"\nedition = \"2024\"\n";
    fs::create_dir(project.join("src")).unwrap();
    fs::write(project.join("src/lib.rs"), "").unwrap();
    fs::write(project.join("Cargo.toml"), manifest).unwrap();
    for words in [
        &["add", "."][..],
        &["commit", "-q", "-m", "One"],
        &["push", "-q", "origin", "main"],
    ] {
        assert!(place.git(&project, words).status.success());
    }
    let user = run(place.with("id").arg("-un"));
    let other = place.path().join("other");
    fs::create_dir_all(other.join("src")).unwrap();
    fs::write(other.join("src/lib.rs"), "").unwrap();
    let there = place.path().join("sam/shop.git");
    let from = format!(
        "ssh://{}@127.0.0.1:{}{}",
        user.trim(),
        server.port,
        there.display()
    );
    let uses = manifest.replace("shop", "other")
        + &format!("[dependencies]\nshop = {{ git = \"{from}\" }}\n");
    fs::write(other.join("Cargo.toml"), uses).unwrap();
    let mut fetch = place.with("cargo");
    let fetched = fetch
        .env("CARGO_HOME", place.path().join("cargo"))
        .env("CARGO_NET_OFFLINE", "false")
        .current_dir(&other)
        .arg("generate-lockfile")
        .output()
        .unwrap();
    println!("{}\n{:#?}", text(&fetched), place.log());
    assert!(fetched.status.success());
    let log = place.log();
    assert!(
        log.last().unwrap().ends_with(&format!(
            "sign in as {} at a server that it doesn't name",
            user.trim()
        )),
        "{log:?}"
    );

    // With Git instead of that library, everything is as with `git fetch`.
    fs::remove_dir_all(place.path().join("cargo")).unwrap();
    let options = place.ssh_options().join(" ");
    let mut fetch = place.with("cargo");
    fetch
        .env("CARGO_HOME", place.path().join("cargo"))
        .env("CARGO_NET_OFFLINE", "false")
        .env("CARGO_NET_GIT_FETCH_WITH_CLI", "true");
    run(fetch
        .env("GIT_SSH_COMMAND", format!("ssh {options}"))
        .current_dir(&other)
        .arg("fetch"));
    println!("{:#?}", place.log());
    assert!(place.log().last().unwrap().contains(" wants to get "));
}

#[test]
fn a_push_to_an_address_with_https_goes_through_the_key() {
    let place = Place::new(|_| Answer::Once);
    let settings = "[url \"git@github.com:\"]\n\tpushInsteadOf = https://github.com/\n";
    fs::write(place.path().join(".gitconfig"), settings).unwrap();
    run(place.with("git").args(["init", "-q", "p"]));
    let git = |words: &[&str]| run(place.with("git").arg("-C").arg("p").args(words));
    git(&["remote", "add", "origin", "https://github.com/sam/shop.git"]);
    assert_eq!(
        git(&["remote", "get-url", "origin"]).trim(),
        "https://github.com/sam/shop.git"
    );
    assert_eq!(
        git(&["remote", "get-url", "--push", "origin"]).trim(),
        "git@github.com:sam/shop.git"
    );
}

/// As many have it in their settings: one key for GitHub, named by its private file. Once Doma Keys has it, only the public one is left.
#[test]
fn settings_that_name_a_private_file_still_work_without_it() {
    let place = Place::new(|_| Answer::ForAWhile);
    let server = Sshd::start(place.path(), "a", "");
    place.knows(&server.known_as(&format!("[127.0.0.1]:{}", server.port)));
    let file = keygen(place.path(), "maple", "ed25519", "");
    place.let_in(&public(&file));
    place
        .desk
        .keys
        .lock()
        .unwrap()
        .push(Key::new("another").unwrap());
    place.add(&file);
    fs::remove_file(&file).unwrap();
    let settings = format!(
        "Host *\n  User {}\n  IdentityFile {}\n  IdentitiesOnly yes\n",
        run(place.with("id").arg("-un")).trim(),
        file.display()
    );
    fs::write(place.path().join("ssh_config"), settings).unwrap();
    let output = place.ssh(&server).args(["-v", "echo in"]).output().unwrap();
    assert!(
        output.status.success() && text(&output).matches("Offering public key").count() == 1,
        "{}",
        text(&output)
    );
    assert!(place.asked()[0].contains("wants to run echo in"));
}

#[test]
fn after_a_no_ssh_says_which_key_it_was_and_the_push_ends() {
    let place = Place::new(|_| Answer::No);
    let server = Sshd::start(place.path(), "a", "");
    place.knows(&server.known_as(&format!("[127.0.0.1]:{}", server.port)));
    let key = Key::new("PC, in Doma Keys").unwrap();
    place.let_in(&key.line());
    place.desk.keys.lock().unwrap().push(key);
    let project = place.project(&server);
    assert!(
        place
            .git(&project, &["commit", "-q", "--allow-empty", "-m", "One"])
            .status
            .success()
    );
    let output = place.git(&project, &["push", "origin", "main"]);
    println!("{}", text(&output));
    assert!(text(&output).contains(
        "signing failed for ED25519 \"PC, in Doma Keys\" from agent: agent refused operation"
    ));
    assert_eq!(place.asked().len(), 1);
}

#[test]
fn a_server_keeps_its_name_also_where_names_are_checksums() {
    use doma_key_programs::hosts::names;
    let place = Place::new(|_| Answer::Once);
    let file = keygen(place.path(), "server", "ed25519", "");
    let known = place.path().join("known");
    fs::write(&known, format!("build.example {}", public(&file))).unwrap();
    run(place.with("ssh-keygen").args(["-H", "-f"]).arg(&known));
    let known = fs::read_to_string(&known).unwrap();
    assert!(known.starts_with("|1|"), "{known}");
    place.add(&file);
    let key = place.desk.keys.lock().unwrap()[0].public.clone();
    assert_eq!(
        names(&key, &known, Some("build.example")),
        ["build.example"]
    );
    // What a program says about itself has to fit the key.
    assert_eq!(names(&key, &known, Some("github.com")), [""; 0]);
}
