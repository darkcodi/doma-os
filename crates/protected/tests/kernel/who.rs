//! Which program is it, also if it says that it is another one, or if somebody else is in it?

use std::fs::{self, Permissions};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::{PermissionsExt, chown};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Command, Stdio};
use std::time::Duration;

use doma_protected::{AllowedBy, Doubt, Hook, Protection, Reach, running_for};

use crate::common::{AMBER, Home, SECRET, drives, program};

const REAL: &str = "/tmp/real";
const OTHER: &str = "/tmp/other";

fn said(command: &mut Command) -> String {
    let output = command
        .uid(AMBER)
        .gid(AMBER)
        .current_dir("/")
        .output()
        .unwrap();
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

fn command(program: &str, way: &str, file: &Path) -> Command {
    let mut command = Command::new(program);
    command.arg(way).arg(file);
    command
}

/// Two programs, and a library that somebody else has made.
fn files(home: &Home) -> PathBuf {
    let library = home.beside.join("inside.so");
    for (from, to) in [
        ("opens", Path::new(REAL)),
        ("opens", Path::new(OTHER)),
        ("libinside_another.so", &library),
    ] {
        fs::copy(program(from), to).unwrap();
        fs::set_permissions(to, Permissions::from_mode(0o755)).unwrap();
    }
    // It belongs to root, too: everybody can have Nix build something and put it into its store.
    library
}

/// The folders with everything that this program has loaded, which is as much as `opens` needs, and the one with `REAL`.
fn code() -> Vec<PathBuf> {
    let maps = fs::read_to_string("/proc/self/maps").unwrap();
    let files = maps
        .split_whitespace()
        .filter(|word| word.contains("/lib") && word.starts_with('/'));
    let mut folders: Vec<PathBuf> = files
        .map(|file| Path::new(file).parent().unwrap().into())
        .collect();
    folders.push("/tmp".into());
    folders.sort();
    folders.dedup();
    folders
}

#[test]
#[ignore = "runs only in doma-small-vm"]
fn only_the_right_program() {
    let Some(drive) = drives().into_iter().next() else {
        return;
    };
    let home = Home::new(&drive, "who");
    let library = files(&home);
    let file = home.ssh.join("id");
    let script = home.beside.join("script");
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

    let mut protection = Protection::start().unwrap();
    protection.protect(&home.ssh, 1, false).unwrap();
    protection
        .protect(&home.beside.join("inside.so"), 2, false)
        .unwrap();
    protection
        .unprotect(&home.beside.join("inside.so"))
        .unwrap();
    for folder in code() {
        protection.know_code(&folder).unwrap();
    }
    protection.allow(Path::new(REAL), 1, None, true).unwrap();
    let mut refusals = protection.refusals().unwrap();
    let mut accesses = protection.accesses().unwrap();
    println!();
    // Of the last file that was refused.
    let doubt = std::cell::Cell::new(Doubt::None);
    let mut look = |name: &str, command: &mut Command| {
        let said = said(command);
        let notes = refusals.read();
        let note = notes
            .first()
            .map(|note| (note.what, note.processes[0].name.clone(), note.file.clone()));
        println!("  {name}: {said:?} {note:?}");
        let of_file = notes.iter().rfind(|note| note.what == Hook::Open);
        doubt.set(of_file.map_or(Doubt::None, |note| note.doubt));
        (
            said,
            notes
                .into_iter()
                .map(|note| note.what)
                .collect::<Vec<Hook>>(),
        )
    };
    assert_eq!(
        look("the right one", &mut command(REAL, "plain", &file)),
        (SECRET.into(), vec![])
    );
    let allowed = accesses.read();
    assert_eq!(allowed.len(), 1);
    assert_eq!(allowed[0].by, AllowedBy::Program);
    assert_eq!(allowed[0].note.what, Hook::Open);
    assert_eq!(allowed[0].note.program, Path::new(REAL));
    assert_eq!(allowed[0].note.file, file);
    assert_eq!(accesses.missed().unwrap(), 0);
    let refused = |(said, notes): (String, Vec<Hook>)| {
        assert!(!said.contains(SECRET));
        assert!(notes.contains(&Hook::Open), "{notes:?}");
    };
    refused(look(
        "the same program in another file",
        &mut command(OTHER, "plain", &file),
    ));
    assert!(accesses.read().is_empty());
    assert_eq!(doubt.get(), Doubt::None);
    let places = [&*home.beside, Path::new(REAL), Path::new(OTHER)];
    refused(look(
        "in the place of the right one",
        command(OTHER, "false-name", &file).args(places),
    ));
    refused(look("a script", &mut Command::new(&script)));
    refused(look(
        "started by the loader",
        Command::new(loader).arg(REAL).arg("plain").arg(&file),
    ));
    let mut lies = command(OTHER, "look", &file);
    lies.env("LD_PRELOAD", &library)
        .env("DOMA_READ", &file)
        .env("DOMA_SAY_IT_IS", REAL);
    refused(look(
        "it tells the kernel that it is the right one",
        &mut lies,
    ));
    refused(look(
        "the right one, in a room",
        &mut command(REAL, "covered-in-room", &file),
    ));
    assert_eq!(doubt.get(), Doubt::Room);

    // It runs with the library, but as an ordinary program. That library reads the file in its name.
    let mut foreign = command(REAL, "look", &file);
    foreign.env("LD_PRELOAD", &library).env("DOMA_READ", &file);
    let (answer, notes) = look("the right one, with code of somebody else", &mut foreign);
    assert_eq!(answer, "no");
    assert!(notes.contains(&Hook::LoadCode) && notes.contains(&Hook::Open));
    assert_eq!(doubt.get(), Doubt::Code);
    // It has nothing of that left once it is started without it, also in the same process.
    let again = format!("unset LD_PRELOAD; exec {REAL} plain {}", file.display());
    let mut later = Command::new(REAL);
    later
        .args(["turns-into", "/usr/bin/bash", "-c", &again])
        .env("LD_PRELOAD", &library);
    let (answer, notes) = look("started again without it", &mut later);
    assert_eq!((&*answer, notes.contains(&Hook::Open)), (SECRET, false));
    let (answer, notes) = look(
        "the right one, started by a debugger",
        command(OTHER, "trace", &file).arg(REAL),
    );
    assert_eq!(
        (&*answer, notes.contains(&Hook::StartControlled)),
        ("it runs", true)
    );
    let (answer, notes) = look(
        "the right one, which a debugger starts and lets go on",
        command(OTHER, "traced-reads", &file).arg(REAL),
    );
    assert!(
        !answer.contains(SECRET) && notes.contains(&Hook::Open),
        "{answer} {notes:?}"
    );
    assert_eq!(doubt.get(), Doubt::Controlled);
    let (answer, notes) = look(
        "the right one, and then a debugger",
        command(OTHER, "attach", &file).arg(REAL),
    );
    assert_eq!(
        (
            answer.contains("Operation not permitted"),
            notes.iter().all(|note| *note == Hook::Control)
        ),
        (true, true)
    );
    // Everybody else can still be controlled, and use such a library.
    assert_eq!(
        look(
            "a debugger for another one",
            command(OTHER, "trace", &file).arg(OTHER)
        )
        .0,
        "it runs"
    );
    // `sshd` reads the owner's `authorized_keys` like this.
    let mut root = Command::new("setpriv");
    root.args(["--euid", "1000", "--", OTHER, "plain"])
        .arg(&file);
    let output = root.output().unwrap();
    assert_eq!(String::from_utf8_lossy(&output.stdout), SECRET);
}

#[test]
#[ignore = "runs only in doma-small-vm"]
fn one_thing_for_one_program_and_for_some_time() {
    let Some(drive) = drives().into_iter().next() else {
        return;
    };
    let home = Home::new(&drive, "time");
    files(&home);
    let (first, second) = (home.ssh.join("id"), home.ssh.join("below/id"));
    let mut protection = Protection::start().unwrap();
    protection.protect(&home.ssh, 1, false).unwrap();
    // What is further inside comes first.
    protection
        .protect(&home.ssh.join("below"), 2, false)
        .unwrap();
    let reads = |program: &str, file: &Path| said(&mut command(program, "plain", file)) == SECRET;
    protection.allow(Path::new(REAL), 1, None, false).unwrap();
    protection.allow(Path::new(OTHER), 2, None, false).unwrap();
    assert_eq!([reads(REAL, &first), reads(REAL, &second)], [true, false]);
    assert_eq!([reads(OTHER, &first), reads(OTHER, &second)], [false, true]);

    let soon = running_for() + Duration::from_millis(1500);
    protection
        .allow(Path::new(OTHER), 1, Some(soon), false)
        .unwrap();
    assert!(reads(OTHER, &first));
    std::thread::sleep(soon.saturating_sub(running_for()));
    assert!(!reads(OTHER, &first));
    protection.take_back(Path::new(REAL), 1).unwrap();
    assert!(!reads(REAL, &first));

    // Programs that the owner can change aren't taken.
    let own = home.beside.join("own");
    fs::copy(REAL, &own).unwrap();
    chown(&own, Some(AMBER), None).unwrap();
    assert!(protection.allow(&own, 1, None, false).is_err());
}

/// Somebody at a terminal, who starts one program after the other.
struct Shell {
    child: Child,
    said: BufReader<ChildStdout>,
}

impl Shell {
    fn start() -> Shell {
        let mut child = Command::new("bash")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .uid(AMBER)
            .gid(AMBER)
            .spawn()
            .unwrap();
        let said = BufReader::new(child.stdout.take().unwrap());
        Shell { child, said }
    }

    /// `opens` is started by another shell in this one, as a build does it.
    fn reads(&mut self, file: &Path) -> bool {
        let line = format!("(bash -c '{OTHER} plain {} | cat'; echo)\n", file.display());
        let input = self.child.stdin.as_mut().unwrap();
        input.write_all(line.as_bytes()).unwrap();
        let mut said = String::new();
        self.said.read_line(&mut said).unwrap();
        if !said.contains(SECRET) {
            self.said.read_line(&mut String::new()).unwrap();
        }
        said.contains(SECRET)
    }
}

impl Drop for Shell {
    fn drop(&mut self) {
        _ = self.child.kill();
        _ = self.child.wait();
    }
}

/// The room has to read the requested path before even an allowed helper can start.
#[test]
#[ignore = "runs only in doma-small-vm"]
fn a_room_can_inspect_only_its_own_starts() {
    let Some(drive) = drives().into_iter().next() else {
        return;
    };
    let home = Home::new(&drive, "supervisor");
    files(&home);
    let mut protection = Protection::start().unwrap();
    for folder in code() {
        protection.know_code(&folder).unwrap();
    }
    protection.guard(Path::new(REAL), true).unwrap();
    let mut notes = protection.refusals().unwrap();
    let start = || {
        let mut child = command(REAL, "supervise", Path::new(OTHER))
            .uid(AMBER)
            .gid(AMBER)
            .current_dir("/")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let said = BufReader::new(child.stdout.take().unwrap());
        Shell { child, said }
    };
    let check = |room: &mut Shell, attempt: &str, expected: &str| {
        writeln!(room.child.stdin.as_mut().unwrap(), "{attempt}").unwrap();
        let mut said = String::new();
        room.said.read_line(&mut said).unwrap();
        assert_eq!(said.trim(), expected, "{attempt}");
    };
    let (mut first, mut second) = (start(), start());
    check(&mut first, "read", "refused");
    let note = notes
        .read()
        .into_iter()
        .find(|note| note.what == Hook::Control)
        .unwrap();
    let room = &note.processes[0];
    assert_eq!(room.id, first.child.id() as i32);
    protection
        .allow_process(room, 1, None, Reach::Family)
        .unwrap();
    check(&mut first, "read", "refused");
    let mut later = room.clone();
    later.since += 1;
    protection.supervise(&later, Path::new(REAL)).unwrap();
    check(&mut first, "read", "refused");
    protection.supervise(room, Path::new(OTHER)).unwrap();
    check(&mut first, "read", "refused");
    protection.supervise(room, Path::new(REAL)).unwrap();
    check(&mut first, "read", "read");
    check(&mut first, "write", "refused");
    check(&mut first, "trace", "refused");
    check(&mut second, "read", "refused");
    protection.stop_supervising(room).unwrap();
    check(&mut first, "read", "refused");
    protection.supervise(room, Path::new(REAL)).unwrap();
    check(&mut first, "read", "read");
    check(&mut first, "allow", "0");
    let other = notes
        .read()
        .into_iter()
        .find(|note| note.what == Hook::Control && note.processes[0].id == second.child.id() as i32)
        .unwrap();
    protection
        .supervise(&other.processes[0], Path::new(REAL))
        .unwrap();
    check(&mut second, "read", "read");
    check(&mut second, "deny", "42");
}

#[test]
#[ignore = "runs only in doma-small-vm"]
fn a_process_and_everything_that_it_starts() {
    let Some(drive) = drives().into_iter().next() else {
        return;
    };
    let home = Home::new(&drive, "family");
    files(&home);
    let (file, other) = (home.ssh.join("id"), home.ssh.join("below/id"));
    let mut protection = Protection::start().unwrap();
    protection.protect(&home.ssh, 1, false).unwrap();
    protection
        .protect(&home.ssh.join("below"), 2, false)
        .unwrap();
    let (mut first, mut second) = (Shell::start(), Shell::start());
    assert_eq!([first.reads(&file), second.reads(&file)], [false, false]);
    let notes = protection.refusals().unwrap().read();
    let id = first.child.id() as i32;
    let process = notes[0].processes.iter().find(|one| one.id == id).unwrap();
    assert_eq!(process.name, "bash");

    let soon = running_for() + Duration::from_millis(1500);
    protection
        .allow_process(process, 1, Some(soon), Reach::Family)
        .unwrap();
    let mut accesses = protection.accesses().unwrap();
    assert_eq!([first.reads(&file), second.reads(&file)], [true, false]);
    assert!(!first.reads(&other));
    let allowed = accesses.read();
    assert_eq!(allowed.len(), 1);
    assert_eq!(allowed[0].by, AllowedBy::Process);
    assert_eq!(allowed[0].note.file, file);
    assert!(allowed[0].note.processes.contains(process));
    std::thread::sleep(soon.saturating_sub(running_for()));
    assert!(!first.reads(&file));
    protection
        .allow_process(process, 1, Some(soon * 1000), Reach::Family)
        .unwrap();
    assert!(first.reads(&file));
    protection.take_back_process(process, 1).unwrap();
    assert!(!first.reads(&file));
    // The same number and another beginning is somebody else.
    let mut later = process.clone();
    later.since += 1;
    protection
        .allow_process(&later, 1, Some(soon * 1000), Reach::Family)
        .unwrap();
    assert!(!first.reads(&file));
}

/// Many programs have ended before anybody looks for them, and then this is all that is known.
#[test]
#[ignore = "runs only in doma-small-vm"]
fn a_note_has_the_file_of_the_program() {
    let Some(drive) = drives().into_iter().next() else {
        return;
    };
    let home = Home::new(&drive, "note");
    // A program in a folder of the owner's, as a build script is.
    let own = home.beside.join("build-script-build");
    fs::copy(program("opens"), &own).unwrap();
    fs::set_permissions(&own, Permissions::from_mode(0o755)).unwrap();
    let mut protection = Protection::start().unwrap();
    protection.protect(&home.ssh, 1, false).unwrap();
    let mut refusals = protection.refusals().unwrap();
    for file in [&program("opens"), &own] {
        said(command(file.to_str().unwrap(), "plain", &home.ssh.join("id")).uid(AMBER));
        let note = refusals.read().pop().unwrap();
        println!("  {:?} {:?}", note.program, note.processes[0].name);
        assert_eq!(note.program, *file);
    }
}
