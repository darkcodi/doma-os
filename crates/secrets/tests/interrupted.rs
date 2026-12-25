//! A write that is interrupted halfway. The programs in here are really killed in the middle of a write: the kernel
//! ends a process that makes a file longer than its limit allows.

mod common;

use common::*;
use doma_secrets::{Access, For, Opened, RecoveryKey, Replace, Secrets};
use rustix::process::{Resource, Rlimit, setrlimit};
use std::os::unix::process::ExitStatusExt;
use std::path::PathBuf;
use std::process::{Command, Output};

const SIGXFSZ: i32 = 25;

/// Runs one step in a process of its own that can't make a file longer than `limit` bytes. `shell` starts it.
fn child(step: &str, computer: &Computer, limit: u64, shell: &str) -> Output {
    Command::new("sh")
        .args(["-c", shell, "sh"])
        .arg(std::env::current_exe().unwrap())
        .args(["--exact", "the_program_that_is_killed", "--nocapture"])
        .env("DOMA_TEST_STEP", step)
        .env("DOMA_TEST_REPO", computer.repo())
        .env("DOMA_TEST_KEY", computer.key())
        .env("DOMA_TEST_HOME", computer.home())
        .env("DOMA_TEST_LIMIT", limit.to_string())
        .output()
        .unwrap()
}

/// The same, and the kernel kills it in the middle of the write that goes beyond.
fn killed_while(step: &str, computer: &Computer, limit: u64) {
    let output = child(step, computer, limit, "exec \"$@\"");
    assert_eq!(
        output.status.signal(),
        Some(SIGXFSZ),
        "{step}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// Does nothing unless it is started by [`child`].
#[test]
fn the_program_that_is_killed() {
    let Ok(step) = std::env::var("DOMA_TEST_STEP") else {
        return;
    };
    let path = |name: &str| PathBuf::from(std::env::var_os(name).unwrap());
    let mut secrets = Secrets::open(&path("DOMA_TEST_REPO"), &path("DOMA_TEST_KEY")).unwrap();
    let request = secrets.asking().unwrap();
    let words = std::fs::read_to_string(path("DOMA_TEST_HOME").join("words"));
    let limit = |bytes| Rlimit {
        current: Some(bytes),
        maximum: Some(bytes),
    };
    setrlimit(Resource::Core, limit(0)).unwrap();
    let bytes = std::env::var("DOMA_TEST_LIMIT").unwrap().parse().unwrap();
    setrlimit(Resource::Fsize, limit(bytes)).unwrap();
    let home = path("DOMA_TEST_HOME");
    let error = match step.as_str() {
        "allow" => secrets.allow(&request[0]).err(),
        "recover" => secrets
            .recover("new", &RecoveryKey::parse(&words.unwrap()).unwrap())
            .err(),
        "remove" => secrets.remove_computer("old").err(),
        "encrypt" => secrets.encrypt_file(&home, "~/b-large", &For::All).err(),
        "open" => secrets.open_file(&home, "~/b-large", Replace::Always).err(),
        _ => unreachable!(),
    };
    println!("{}", error.unwrap());
}

const NAMES: [&str; 3] = ["~/a-small", "~/b-large", "~/c-small"];

fn content(name: &str) -> Vec<u8> {
    let length = if name.contains("large") { 300_000 } else { 100 };
    name.bytes().cycle().take(length).collect()
}

/// A desktop with three files, an old computer that can read them, and a new one that asks.
fn world() -> (Host, Computer, Computer, Computer) {
    let (host, desktop, old, new, _) = world_with_recovery();
    (host, desktop, old, new)
}

fn world_with_recovery() -> (Host, Computer, Computer, Computer, RecoveryKey) {
    let mut host = Host::default();
    let (mut desktop, recovery) = Computer::first("desktop");
    desktop.push(&mut host);
    let mut old = Computer::new("old");
    desktop.let_in(&mut old, &mut host);
    for name in NAMES {
        desktop.write(name, content(name));
        desktop
            .secrets
            .encrypt_file(&desktop.home(), name, &For::All)
            .unwrap();
    }
    desktop.push(&mut host);
    let mut new = Computer::new("new");
    new.get_changes(&host);
    new.secrets.ask("new").unwrap();
    new.push(&mut host);
    desktop.get_changes(&host);
    (host, desktop, old, new, recovery)
}

/// Which of the three files a computer can open, by its key alone. Fails if one is damaged.
fn opens(computer: &Computer, repository: &Files) -> Vec<bool> {
    NAMES
        .iter()
        .map(|name| {
            let path = format!("secrets/home/{}.age", &name[2..]);
            match computer.secrets.decrypt(&path, &repository[&path]) {
                Ok(found) => {
                    assert!(*found == content(name));
                    true
                }
                Err(doma_secrets::Error::NotAllowed(_)) => false,
                Err(error) => panic!("{error}"),
            }
        })
        .collect()
}

/// Nothing that a crash left behind is among these files.
fn tidy(files: &Files) {
    assert!(!files.keys().any(|name| name.contains(".doma-draft-")));
}

#[test]
fn letting_a_computer_in() {
    let (_, mut desktop, old, new) = world();
    killed_while("allow", &desktop, 100_000);
    let half = desktop.repository();
    tidy(&half);
    // Every file is whole. The first one is done, and the large one is still the old one.
    assert_eq!(opens(&desktop, &half), [true; 3]);
    assert_eq!(opens(&old, &half), [true; 3]);
    assert_eq!(opens(&new, &half), [true, false, false]);

    // After the restart, Doma knows what is missing without being told, and does it.
    desktop.restart();
    let missing = ["secrets/home/b-large.age", "secrets/home/c-small.age"];
    assert_eq!(desktop.secrets.unfinished().unwrap(), missing);
    assert_eq!(desktop.secrets.refresh().unwrap().renewed, missing);
    assert!(desktop.secrets.unfinished().unwrap().is_empty());
    assert!(desktop.secrets.refresh().unwrap().renewed.is_empty());
    assert_eq!(opens(&new, &desktop.repository()), [true; 3]);
}

#[test]
fn using_the_recovery_key() {
    let (_, desktop, old, mut new, recovery) = world_with_recovery();
    new.write("~/words", recovery.words().as_bytes());
    killed_while("recover", &new, 100_000);
    let half = new.repository();
    tidy(&half);
    assert_eq!(opens(&new, &half), [true, false, false]);
    for computer in [&desktop, &old] {
        assert_eq!(opens(computer, &half), [true; 3]);
    }

    // It doesn't think that everything is in order: without the recovery key, nobody here could open the rest.
    new.restart();
    assert!(matches!(
        new.secrets.access().unwrap(),
        Access::Asking { .. }
    ));
    assert!(new.secrets.unfinished().is_err());
    let renewed = new.secrets.recover("new", &recovery).unwrap();
    assert_eq!(renewed.renewed.len(), 2);
    assert!(renewed.locked.is_empty());
    assert_eq!(opens(&new, &new.repository()), [true; 3]);
    assert!(new.secrets.unfinished().unwrap().is_empty());
}

#[test]
fn removing_a_computer() {
    let (_, mut desktop, old, _) = world();
    killed_while("remove", &desktop, 100_000);
    let half = desktop.repository();
    tidy(&half);
    assert_eq!(opens(&desktop, &half), [true; 3]);
    assert_eq!(opens(&old, &half), [false, true, true]);
    desktop.restart();
    assert_eq!(desktop.secrets.unfinished().unwrap().len(), 2);
    desktop.secrets.refresh().unwrap();
    assert_eq!(opens(&old, &desktop.repository()), [false; 3]);
    assert_eq!(opens(&desktop, &desktop.repository()), [true; 3]);
}

#[test]
fn writing_the_list_itself() {
    let (_, mut desktop, old, new) = world();
    let before = desktop.repository();
    killed_while("allow", &desktop, 1_000);
    assert_eq!(desktop.repository(), before, "nothing has happened");
    desktop.restart();
    assert!(desktop.secrets.unfinished().unwrap().is_empty());
    assert_eq!(desktop.secrets.computers().unwrap(), ["desktop", "old"]);
    let request = desktop.request();
    desktop.secrets.allow(&request).unwrap();
    for computer in [&desktop, &old, &new] {
        assert_eq!(opens(computer, &desktop.repository()), [true; 3]);
    }
}

#[test]
fn encrypting_a_file() {
    let (_, desktop, ..) = world();
    let before = desktop.repository();
    desktop.write("~/b-large", vec![1; 200_000]);
    killed_while("encrypt", &desktop, 100_000);
    assert_eq!(desktop.repository(), before);
}

#[test]
fn opening_a_file_in_the_home_folder() {
    let (_, desktop, ..) = world();
    desktop.write("~/b-large", "what was here before");
    let before = files(&desktop.home());
    killed_while("open", &desktop, 100_000);
    assert_eq!(files(&desktop.home()), before);
    // Nothing of the secret is anywhere in the home folder.
    std::fs::remove_file(desktop.home().join("b-large")).unwrap();
    killed_while("open", &desktop, 100_000);
    assert!(!desktop.home().join("b-large").exists());
    tidy(&files(&desktop.home()));
    let opened = desktop
        .secrets
        .open_file(&desktop.home(), "~/b-large", Replace::Never);
    assert_eq!(opened.unwrap(), Opened::Written);
    assert!(desktop.read("~/b-large") == content("~/b-large"));
}

#[test]
fn a_file_that_a_crash_left_in_the_repository_goes() {
    let (_, desktop, ..) = world();
    desktop.put("secrets/home/.doma-draft-0123456789abcdef", b"half");
    assert!(desktop.secrets.unfinished().unwrap().is_empty());
    desktop.secrets.refresh().unwrap();
    tidy(&desktop.repository());
}

#[test]
fn a_full_disk_is_an_error_and_not_a_loss() {
    let (_, desktop, ..) = world();
    desktop.write("~/b-large", vec![1; 200_000]);
    let before = desktop.repository();
    // With the signal ignored, a write beyond the limit fails like one to a full disk.
    let output = child("encrypt", &desktop, 100_000, "trap '' XFSZ; exec \"$@\"");
    let said = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "{said}");
    assert!(said.contains("b-large.age: File too large"), "{said}");
    assert_eq!(desktop.repository(), before);

    // Letting a computer in stops at the same place, and goes on when there is space again.
    let output = child("allow", &desktop, 100_000, "trap '' XFSZ; exec \"$@\"");
    assert!(String::from_utf8_lossy(&output.stdout).contains("File too large"));
    tidy(&desktop.repository());
    assert_eq!(desktop.secrets.unfinished().unwrap().len(), 2);
    assert_eq!(desktop.secrets.refresh().unwrap().renewed.len(), 2);
}
