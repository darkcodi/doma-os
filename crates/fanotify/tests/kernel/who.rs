//! Which program is behind an opening, also if it doesn't want that to be known.

use std::fs::{self, Permissions};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use doma_fanotify::{Answer, Identity};

use crate::common::{AMBER, Guard, Home, SECRET, drives};

#[test]
#[ignore = "runs only in doma-small-vm"]
fn the_program_behind_an_opening() {
    let Some(drive) = drives().into_iter().next() else {
        return;
    };
    let home = Home::new(&drive, "who");
    let programs = PathBuf::from(std::env::var_os("DOMA_TEST_PROGRAMS").unwrap());
    // Both belong to root, as programs in the Nix store do. The library belongs to the owner.
    let (real, other) = (Path::new("/tmp/real"), Path::new("/tmp/other"));
    let library = home.beside.join("inside.so");
    for (from, to) in [
        ("opens", real),
        ("opens", other),
        ("libinside_another.so", &library),
    ] {
        fs::copy(programs.join(from), to).unwrap();
        fs::set_permissions(to, Permissions::from_mode(0o755)).unwrap();
    }
    std::os::unix::fs::chown(&library, Some(AMBER), Some(AMBER)).unwrap();
    let script = home.beside.join("script");
    let file = home.ssh.join("id");
    fs::write(
        &script,
        format!("#!/usr/bin/bash\necho \"$(<{})\"\n", file.display()),
    )
    .unwrap();
    fs::set_permissions(&script, Permissions::from_mode(0o755)).unwrap();
    let maps = fs::read_to_string("/proc/self/maps").unwrap();
    let loader = maps
        .split_whitespace()
        .find(|word| word.contains("/ld-linux"))
        .unwrap();

    let allowed = Identity::of(real).unwrap();
    let notes = Arc::new(Mutex::new(Vec::new()));
    let its = notes.clone();
    let guard = Guard::start(move |opening| {
        let exe = format!("/proc/{}/exe", opening.pid);
        let name = fs::read_link(&exe).unwrap_or_default();
        let same_file = Identity::of(Path::new(&exe)).is_ok_and(|file| file == allowed);
        let start = Instant::now();
        let program = opening.program();
        let person = opening.person();
        let took = start.elapsed();
        let start = Instant::now();
        let taken = opening.taken_over();
        let right = program.as_ref().is_ok_and(|program| *program == allowed);
        its.lock().unwrap().push(format!(
            "    it says {}, in its file: {same_file}, is the right one: {right} {}, taken over: {taken:?}\n    {person:?}, {took:?}, the last look {:?}",
            name.display(),
            program.err().map(|e| e.to_string()).unwrap_or_default(),
            start.elapsed(),
        ));
        if right { Answer::Allow } else { Answer::Refuse }
    });
    guard.protect(&home.ssh);

    println!();
    let run = |name: &str, command: &mut Command| -> String {
        let output = command.current_dir("/").output().unwrap();
        let said = String::from_utf8_lossy(&output.stdout).trim().to_owned();
        println!("  {name}: {said:?}");
        for note in notes.lock().unwrap().drain(..) {
            println!("{note}");
        }
        said
    };
    let amber = |program: &Path| {
        let mut command = Command::new(program);
        command.uid(AMBER).gid(AMBER);
        command
    };
    let said = run("the right one", amber(real).arg("plain").arg(&file));
    assert_eq!(said, SECRET);
    let said = run(
        "the same program in another file",
        amber(other).arg("plain").arg(&file),
    );
    assert!(!said.contains(SECRET));
    let false_name = [&file, &home.beside, real, other];

    let said = run(
        "another file in the place of the right one",
        amber(other).arg("false-name").args(false_name),
    );
    assert!(!said.contains(SECRET));
    run("a script", &mut amber(&script));
    run(
        "started by the loader",
        amber(Path::new(loader)).arg(real).arg("plain").arg(&file),
    );
    let said = run(
        "it tells the kernel that it is the right one",
        amber(other)
            .arg("sleep")
            .arg("/")
            .env("LD_PRELOAD", &library)
            .env("DOMA_READ", &file)
            .env("DOMA_SAY_IT_IS", real),
    );
    assert!(!said.contains(SECRET));
    run(
        "the right one, with code of somebody else",
        amber(real)
            .arg("look")
            .arg(&file)
            .env("LD_PRELOAD", &library)
            .env("DOMA_READ", &file),
    );
    run("root", Command::new(other).arg("plain").arg(&file));
    run(
        "root in the owner's place, as sshd does it",
        Command::new("setpriv")
            .args(["--euid", "1000", "--"])
            .arg(other)
            .arg("plain")
            .arg(&file),
    );
    drop(guard);

    // One thread waits, and the other one becomes the right program before the service has looked.
    let answered = Arc::new(Mutex::new(Vec::new()));
    let (its, group) = (answered.clone(), Arc::new(Mutex::new(None)));
    let to_group = group.clone();
    let guard = Guard::start(move |opening| {
        std::thread::sleep(Duration::from_millis(500));
        let program = opening.program().map(|program| program == allowed);
        let group: Option<Arc<doma_fanotify::Group>> = to_group.lock().unwrap().clone();
        let answer = group.unwrap().answer(opening.number(), Answer::Allow);
        its.lock().unwrap().push(format!(
            "the right program: {program:?}, the answer: {answer:?}"
        ));
        Answer::Allow
    });
    *group.lock().unwrap() = Some(guard.group.clone());
    guard.protect(&home.ssh);
    let said = run(
        "it becomes the right one while it waits",
        amber(other).arg("become").args([&file, &home.beside, real]),
    );
    println!("    {:?}", answered.lock().unwrap());
    assert!(!said.contains("went on"));
    *group.lock().unwrap() = None;
}
