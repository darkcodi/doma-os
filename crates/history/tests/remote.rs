//! The owner's repository on another computer (docs/DESIGN.md, "Your changes" and "Control Panel").

mod common;

use common::{Computer, Shared, git};
use doma_history::{BeforePush, Cancel, Error, Options, Outgoing, Pushed, Repository};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[test]
fn push_and_look() {
    let shared = Shared::new();
    let desktop = Computer::with_profile("desktop");
    desktop.edit("doma.toml", "printing = true", "printing = false");
    desktop.commit("No printing");
    assert_eq!(
        desktop.repository.unpushed().unwrap(),
        ["No printing", "Start"]
    );
    assert_eq!(desktop.push(&shared), Pushed::Done { versions: 2 });
    assert!(desktop.repository.unpushed().unwrap().is_empty());
    assert_eq!(desktop.push(&shared), Pushed::Done { versions: 0 });
    assert_eq!(shared.git(&["rev-parse", "main"]), desktop.head());

    let thinkpad = Computer::joining("thinkpad", &shared);
    assert_eq!(thinkpad.files(), desktop.files());
    assert_eq!(thinkpad.head(), desktop.head());
    assert!(thinkpad.uncommitted().is_empty());
    assert!(thinkpad.look(&shared).is_empty());

    desktop.edit("doma.toml", "printing = false", "printing = true");
    desktop.commit("Printing");
    desktop.push(&shared);
    let before = thinkpad.files();
    assert_eq!(thinkpad.look(&shared), [("desktop".into(), 1)]);
    assert_eq!(thinkpad.files(), before, "looking changes nothing");
    let without_network = thinkpad.repository.incoming_from().unwrap();
    assert_eq!(without_network.len(), 1);

    // Newer versions there: get the changes first. Nothing is overwritten.
    thinkpad.edit("doma.toml", "Animation studio", "Studio");
    thinkpad.commit("Name");
    let there = shared.git(&["rev-parse", "main"]);
    assert_eq!(thinkpad.push(&shared), Pushed::NeedsChanges);
    assert_eq!(shared.git(&["rev-parse", "main"]), there);
}

#[test]
fn a_new_computer_keeps_what_it_has() {
    let shared = Shared::new();
    let desktop = Computer::with_profile("desktop");
    desktop.push(&shared);
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("doma");
    std::fs::create_dir(&folder).unwrap();
    std::fs::write(folder.join("doma.toml"), "mine").unwrap();
    let options = Options::default();
    let joined = Repository::join(&folder, &shared.address(), options, &Cancel::new()).unwrap();
    assert_eq!(std::fs::read(folder.join("doma.toml")).unwrap(), b"mine");
    assert!(folder.join("assets/default.jpg").exists());
    assert_eq!(joined.uncommitted().unwrap().len(), 1);

    // An empty repository, and one from before Doma with another branch.
    let empty = Shared::new();
    let first = Computer::joining("first", &empty);
    assert!(first.versions().is_empty());
    let old = Shared::new();
    desktop.git(&["push", "--quiet", &old.address(), "main:refs/heads/master"]);
    let joined = Computer::joining("second", &old);
    assert_eq!(joined.head(), desktop.head());
    assert_eq!(joined.git(&["branch", "--show-current"]), "master");
}

#[test]
fn large_files_are_named_before_a_push() {
    let shared = Shared::new();
    let computer = Computer::with_profile("desktop");
    computer.write("assets/huge.jpg", vec![7; 11_000_000]);
    computer.commit("Huge");
    let found = computer.repository.large_files(10_000_000).unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(
        (found[0].path.as_str(), found[0].size),
        ("assets/huge.jpg", 11_000_000)
    );
    // A warning, not a refusal.
    assert_eq!(computer.push(&shared), Pushed::Done { versions: 2 });
    assert!(
        computer
            .repository
            .large_files(10_000_000)
            .unwrap()
            .is_empty()
    );
}

/// Whoever uses this crate can look at what leaves, and keep it here.
#[test]
fn somebody_looks_before_a_push() {
    let shared = Shared::new();
    let computer = Computer::with_profile("desktop");
    let seen = Arc::new(Mutex::new(Vec::new()));
    let (looks, says) = (
        seen.clone(),
        Arc::new(Mutex::new(Err("A key is in it.".to_string()))),
    );
    let answer = says.clone();
    let options = Options {
        computer: Some(computer.name.clone()),
        before_push: Some(BeforePush(Arc::new(move |push: &Outgoing<'_>| {
            assert!(push.folder.join("HEAD").exists());
            let there = push.there.map(String::from);
            looks
                .lock()
                .unwrap()
                .push((push.address.to_string(), push.newest.to_string(), there));
            answer.lock().unwrap().clone()
        }))),
        ..Options::default()
    };
    let repository = Repository::open(&computer.folder(), options).unwrap();
    let push = || repository.push(&shared.address(), &Cancel::new());
    let first = computer.head();
    assert!(matches!(push(), Err(Error::Held(why)) if why == "A key is in it."));
    assert_eq!(repository.unpushed().unwrap().len(), 1);
    *says.lock().unwrap() = Ok(());
    assert_eq!(push().unwrap(), Pushed::Done { versions: 1 });
    // Nothing is new, so nobody has to look.
    assert_eq!(push().unwrap(), Pushed::Done { versions: 0 });
    computer.write("notes.txt", b"new".to_vec());
    computer.commit("Notes");
    push().unwrap();
    let (address, second) = (shared.address(), computer.head());
    let own = |newest: &str, there: Option<&str>| {
        (address.clone(), newest.to_string(), there.map(String::from))
    };
    assert_eq!(
        *seen.lock().unwrap(),
        [
            own(&first, None),
            own(&first, None),
            own(&second, Some(&first))
        ]
    );
}

#[test]
fn whoever_waits_hears_that_it_was_cancelled() {
    use std::io::Read;
    let cancel = Cancel::new();
    let mut waits = std::fs::File::from(cancel.closes().unwrap());
    cancel.cancel();
    assert_eq!(waits.read(&mut [0]).unwrap(), 0);
    let mut late = std::fs::File::from(cancel.closes().unwrap());
    assert_eq!(late.read(&mut [0]).unwrap(), 0);
}

#[test]
fn a_refusal_there_says_why() {
    let shared = Shared::new();
    let computer = Computer::with_profile("desktop");
    let hook = shared.0.path().join("hooks/update");
    std::fs::create_dir_all(hook.parent().unwrap()).unwrap();
    std::fs::write(&hook, "#!/bin/sh\necho 'Too large.' >&2\nexit 1\n").unwrap();
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    let refused = computer.repository.push(&shared.address(), &Cancel::new());
    assert!(
        matches!(&refused, Err(Error::PushRefused(why)) if why == "hook declined"),
        "{refused:?}"
    );
    assert_eq!(computer.repository.unpushed().unwrap().len(), 1);
}

#[test]
fn addresses_never_run_a_program() {
    let computer = Computer::with_profile("desktop");
    let trap = computer.dir.path().join("trapped");
    let touch = format!("touch {}", trap.display());
    for address in [
        format!("ext::sh -c '{touch}'"),
        format!("--upload-pack={touch}"),
        format!("ssh://-oProxyCommand={touch}/x"),
        format!("-oProxyCommand={touch}:x"),
    ] {
        let looked = computer.repository.look(&address, &Cancel::new());
        assert!(
            matches!(looked, Err(Error::BadAddress(_))),
            "{address}: {looked:?}"
        );
        assert!(computer.repository.push(&address, &Cancel::new()).is_err());
    }
    assert!(!trap.exists());
    let gone = computer
        .repository
        .look("/nowhere/doma.git", &Cancel::new());
    assert!(matches!(gone, Err(Error::NoRepository(_))), "{gone:?}");
}

/// A program that stands in for ssh.
fn script(folder: &Path, name: &str, text: &str) -> PathBuf {
    let path = folder.join(name);
    std::fs::write(&path, format!("#!/bin/sh\n{text}\n")).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path
}

fn with_ssh(computer: &Computer, ssh: PathBuf, key: PathBuf) -> Repository {
    let options = Options {
        computer: Some(computer.name.clone()),
        ssh,
        key: Some(key),
        known_hosts: Some(computer.dir.path().join("known hosts")),
        ..Options::default()
    };
    Repository::open(&computer.folder(), options).unwrap()
}

#[test]
fn errors_of_the_network_say_what_helps() {
    let computer = Computer::with_profile("desktop");
    let key = computer.dir.path().join("key");
    let missing = with_ssh(&computer, "ssh".into(), key.clone());
    let looked = missing.look("git@example.org:doma.git", &Cancel::new());
    assert!(matches!(looked, Err(Error::NoKey(path)) if path == key));
    std::fs::write(&key, "").unwrap();
    for (says, words) in [
        (
            "git@example.org: Permission denied (publickey).",
            "Add this computer's SSH key",
        ),
        ("Host key verification failed.", "ssh-keygen -R example.org"),
        (
            "ssh: Could not resolve hostname example.org: Name or service not known",
            "Check your network",
        ),
        (
            "ERROR: Repository not found.",
            "There is no repository at git@example.org:doma.git",
        ),
    ] {
        let ssh = script(
            computer.dir.path(),
            "ssh",
            &format!("echo '{says}' >&2; exit 255"),
        );
        let looked =
            with_ssh(&computer, ssh, key.clone()).look("git@example.org:doma.git", &Cancel::new());
        let error = looked.unwrap_err().to_string();
        assert!(error.contains(words), "{says}: {error}");
    }
}

#[test]
fn a_push_can_be_cancelled_and_blocks_nobody() {
    let computer = Computer::with_profile("desktop");
    let key = computer.dir.path().join("key");
    std::fs::write(&key, "").unwrap();
    let started = computer.dir.path().join("started");
    // A server that takes the connection and never says a word.
    let pipe = computer.dir.path().join("pipe");
    assert!(
        Command::new("mkfifo")
            .arg(&pipe)
            .status()
            .unwrap()
            .success()
    );
    let ssh = script(
        computer.dir.path(),
        "ssh",
        &format!(
            "echo started > '{}'\nread nothing < '{}'",
            started.display(),
            pipe.display()
        ),
    );
    let repository = with_ssh(&computer, ssh, key);
    assert!(
        Command::new("mkfifo")
            .arg(&started)
            .status()
            .unwrap()
            .success()
    );
    let cancel = Cancel::new();
    let begun = Instant::now();
    std::thread::scope(|scope| {
        let push = scope.spawn(|| repository.push("git@example.org:doma.git", &cancel));
        // Returns when the stand-in has started.
        std::fs::read_to_string(&started).unwrap();
        repository.uncommitted().unwrap();
        repository.versions(0).unwrap();
        cancel.cancel();
        assert!(matches!(push.join().unwrap(), Err(Error::Cancelled)));
    });
    assert!(begun.elapsed() < Duration::from_secs(20));
    let cancelled = repository.push("git@example.org:doma.git", &cancel);
    assert!(
        matches!(cancelled, Err(Error::Cancelled)),
        "it stays cancelled"
    );
}

/// A real ssh that talks to a real sshd through a pipe, with keys made for this test. No port is opened.
#[test]
fn the_owners_key_opens_the_repository_without_a_question() {
    let sshd = ["/usr/sbin/sshd", "/usr/bin/sshd"]
        .iter()
        .map(Path::new)
        .find(|p| p.exists());
    let Some(sshd) = sshd else {
        eprintln!("there is no sshd here, so this test shows nothing");
        return;
    };
    let shared = Shared::new();
    let computer = Computer::with_profile("desktop");
    let dir = computer.dir.path();
    let make_key = |name: &str| {
        let path = dir.join(name);
        let made = Command::new("ssh-keygen")
            .args(["-q", "-t", "ed25519", "-N", "", "-C", name, "-f"])
            .arg(&path)
            .status()
            .unwrap();
        assert!(made.success());
        path
    };
    let (key, stranger) = (make_key("doma key"), make_key("stranger"));
    let config = |host_key: &str| {
        let config = dir.join(format!("{host_key}.config"));
        let allowed = dir.join("allowed");
        std::fs::copy(dir.join("doma key.pub"), &allowed).unwrap();
        std::fs::write(
            &config,
            format!(
                "HostKey {}\nAuthorizedKeysFile {}\nStrictModes no\nUsePAM no\nPidFile none\n\
                 PasswordAuthentication no\nKbdInteractiveAuthentication no\nLogLevel QUIET\n",
                make_key(host_key).display(),
                allowed.display()
            ),
        )
        .unwrap();
        config
    };
    let ssh_to = |config: &Path| {
        let proxy = format!("{} -i -f {}", sshd.display(), config.display());
        script(
            dir,
            "ssh",
            &format!("exec ssh -F /dev/null -o 'ProxyCommand={proxy}' \"$@\""),
        )
    };
    let user = std::env::var("USER").unwrap_or_else(|_| "nobody".into());
    let address = format!("ssh://{user}@doma.test{}", shared.address());

    let ssh = ssh_to(&config("host"));
    let refused = with_ssh(&computer, ssh.clone(), stranger).push(&address, &Cancel::new());
    assert!(
        matches!(&refused, Err(Error::NotLetIn { host }) if host == "doma.test"),
        "{refused:?}"
    );
    let repository = with_ssh(&computer, ssh, key.clone());
    let pushed = repository.push(&address, &Cancel::new()).unwrap();
    assert_eq!(pushed, Pushed::Done { versions: 1 });
    assert_eq!(
        git(shared.0.path(), &["rev-parse", "main"]),
        computer.head()
    );

    // Somebody else answers under the same name.
    let ssh = ssh_to(&config("other"));
    let looked = with_ssh(&computer, ssh, key).look(&address, &Cancel::new());
    assert!(
        matches!(looked, Err(Error::OtherHostKey { .. })),
        "{looked:?}"
    );
}
