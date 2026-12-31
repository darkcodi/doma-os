//! The real `sudo` and PAM with Doma's part in it, the real kernel, and the real guard as root. Only in the small machine, because it
//! changes `/etc` and needs root:
//!
//! ```sh
//! cargo test -p doma-guard-service --test real_sudo --no-run && cargo build -p doma-guard-service -p doma-sudo-gate -p doma-starts
//! cargo run -p doma-small-vm -- files target/debug/deps/real_sudo-… --with target/debug/doma-guard-service \
//!     --with target/debug/libdoma_sudo_gate.so --with target/debug/doma-starts
//! ```
//!
//! Amber types at a console here: this very program under the name `login`, which holds a terminal and starts her shell in it.

use doma_guard::{Answer, Entry};
use rustix::process::{Pid, Signal, kill_process};
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::fd::{FromRawFd, OwnedFd};
use std::os::unix::fs::{PermissionsExt, symlink};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

const HERE: &str = "/tmp/guard";
const HOME: &str = "/tmp/amber";
const STARTS: &str = "/tmp/guard/starts";
const PATIENCE: Duration = Duration::from_secs(30);
/// Each answer is one word in a file. Without one, nobody is there.
const WINDOW: &str = r#"#!/usr/bin/bash
cat >> /tmp/guard/asked; echo >> /tmp/guard/asked
read -r answer < /tmp/guard/answer || exec tail -f /dev/null
echo "{\"answer\":\"$answer\"}"
"#;

fn write(path: &str, text: &str, mode: u32) {
    let path = Path::new(path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
}

/// `sudo` as on a Doma computer, in a place where a file can belong to root and bring its rights along.
fn set_up() {
    if Path::new("/run/wrappers/bin/sudoedit").exists() {
        return;
    }
    let programs = PathBuf::from(std::env::var_os("DOMA_TEST_PROGRAMS").unwrap());
    fs::create_dir_all(HERE).unwrap();
    fs::set_permissions(HERE, fs::Permissions::from_mode(0o755)).unwrap();
    let bin = Path::new("/run/wrappers/bin");
    fs::create_dir_all(bin).unwrap();
    fs::copy("/usr/bin/sudo", bin.join("sudo")).unwrap();
    fs::set_permissions(bin.join("sudo"), fs::Permissions::from_mode(0o4755)).unwrap();
    symlink("sudo", bin.join("sudoedit")).unwrap();
    // Its own parts are beside it in the store, and Doma's belongs to root here.
    let gate = "/tmp/guard/gate.so";
    fs::copy(programs.join("libdoma_sudo_gate.so"), gate).unwrap();
    fs::set_permissions(gate, fs::Permissions::from_mode(0o555)).unwrap();
    write(
        "/etc/sudo.conf",
        &format!("Plugin doma_gate {gate}\n"),
        0o644,
    );
    write(
        "/etc/sudoers",
        "root ALL=(ALL) ALL\namber ALL=(ALL:ALL) NOPASSWD: ALL\n",
        0o440,
    );
    write(
        "/etc/pam.d/sudo",
        "auth required pam_permit.so\naccount required pam_permit.so\nsession required pam_permit.so\n",
        0o644,
    );
    write("/tmp/guard/question", WINDOW, 0o755);
    fs::create_dir_all("/tmp/amber").unwrap();
    rustix::fs::chown("/tmp/amber", Some(rustix::fs::Uid::from_raw(1000)), None).unwrap();
}

struct Guard {
    bus: Child,
    service: Child,
}

impl Guard {
    fn start() -> Guard {
        fs::create_dir_all("/run/doma-guard").unwrap();
        let config = r#"<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig><type>system</type><listen>unix:path=/run/bus</listen><auth>EXTERNAL</auth>
<policy context="default"><allow send_destination="*"/><allow receive_sender="*"/><allow own="*"/></policy></busconfig>"#;
        write("/tmp/guard/bus.conf", config, 0o644);
        let bus = Command::new("dbus-daemon")
            .args([
                "--config-file",
                "/tmp/guard/bus.conf",
                "--nofork",
                "--nopidfile",
            ])
            .spawn()
            .unwrap();
        until("the bus", || Path::new("/run/bus").exists());
        let programs = PathBuf::from(std::env::var_os("DOMA_TEST_PROGRAMS").unwrap());
        let service = Command::new(programs.join("doma-guard-service"))
            .args([
                "--for-myself",
                "--bus",
                "unix:path=/run/bus",
                "--state",
                HERE,
            ])
            .args(["--window", "/tmp/guard/question", "--patience", "3"])
            .args(["--home", HOME, "--starts", STARTS])
            .args(["--programs", "/run/wrappers/bin", "--programs", "/usr/bin"])
            .spawn()
            .unwrap();
        until("the guard", || Path::new(doma_guard::root::SOCKET).exists());
        Guard { bus, service }
    }

    fn signal(&self, signal: Signal) {
        kill_process(Pid::from_child(&self.service), signal).unwrap();
    }
}

impl Drop for Guard {
    fn drop(&mut self) {
        for child in [&mut self.service, &mut self.bus] {
            let _ = child.kill();
            let _ = child.wait();
        }
        let _ = fs::remove_file(doma_guard::root::SOCKET);
        let _ = fs::remove_file("/run/bus");
    }
}

fn until(what: &str, mut there: impl FnMut() -> bool) {
    let begin = Instant::now();
    while !there() {
        assert!(begin.elapsed() < PATIENCE, "never happened: {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// What the next question is answered with. Nothing: nobody is there.
fn will_say(answer: &str) {
    let _ = fs::remove_file("/tmp/guard/answer");
    if !answer.is_empty() {
        let mode = rustix::fs::Mode::from_raw_mode(0o600);
        rustix::fs::mkfifoat(rustix::fs::CWD, "/tmp/guard/answer", mode).unwrap();
        let answer = format!("{answer}\n");
        std::thread::spawn(move || fs::write("/tmp/guard/answer", answer).unwrap());
    }
    let _ = fs::remove_file("/tmp/guard/asked");
}

fn asked() -> Vec<String> {
    let text = fs::read_to_string("/tmp/guard/asked").unwrap_or_default();
    text.lines()
        .filter(|line| !line.is_empty())
        .map(String::from)
        .collect()
}

fn log() -> Vec<Entry> {
    let text = fs::read_to_string("/tmp/guard/log.jsonl").unwrap_or_default();
    text.lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

/// Amber's shell at a console.
struct Console {
    login: Child,
    keys: File,
    count: u32,
}

/// Not a test, but `login`: it belongs to root, has a terminal, and starts amber's shell in it. What comes in is typed.
#[test]
#[ignore = "only as another process"]
fn login() {
    if std::env::var_os("DOMA_TEST_LOGIN").is_none() {
        return;
    }
    let (mut master, mut slave) = (-1, -1);
    // SAFETY: the kernel writes two numbers, into the places for them.
    let made = unsafe {
        libc::openpty(
            &raw mut master,
            &raw mut slave,
            std::ptr::null_mut(),
            std::ptr::null(),
            std::ptr::null(),
        )
    };
    assert_eq!(made, 0);
    // SAFETY: both are new, and belong to nobody else.
    let (master, slave) = unsafe { (OwnedFd::from_raw_fd(master), OwnedFd::from_raw_fd(slave)) };
    let mut shell = Command::new("bash");
    if std::env::var_os("DOMA_TEST_READS").is_none() {
        shell.args(["--norc", "--noprofile"]);
    }
    shell
        .env_clear()
        .env("PATH", "/run/wrappers/bin:/usr/bin")
        .env("HOME", "/tmp/amber")
        .env("TERM", "dumb")
        .current_dir("/tmp/amber")
        .stdin(slave.try_clone().unwrap())
        .stdout(slave.try_clone().unwrap())
        .stderr(slave)
        .uid(1000)
        .gid(1000);
    // SAFETY: between the fork and the start of the shell, this only calls the kernel.
    unsafe {
        shell.pre_exec(|| {
            libc::setsid();
            match libc::ioctl(0, libc::TIOCSCTTY, 0) {
                0 => Ok(()),
                _ => Err(std::io::Error::last_os_error()),
            }
        })
    };
    let mut shell = shell.spawn().unwrap();
    let mut screen = File::from(master.try_clone().unwrap());
    std::thread::spawn(move || {
        let mut some = [0; 4096];
        while let Ok(count @ 1..) = screen.read(&mut some) {
            let _ = std::io::stderr().write_all(&some[..count]);
        }
    });
    let mut keys = File::from(master);
    for line in std::io::stdin().lock().lines().map_while(Result::ok) {
        writeln!(keys, "{line}").unwrap();
    }
    let _ = shell.kill();
    let _ = shell.wait();
}

impl Console {
    fn open() -> Console {
        Console::start(None)
    }

    /// A new tab: its shell reads `~/.bashrc`.
    fn that_reads() -> Console {
        Console::start(Some(("DOMA_TEST_READS", "yes")))
    }

    fn start(more: Option<(&str, &str)>) -> Console {
        let login = "/tmp/guard/login";
        if !Path::new(login).exists() {
            fs::copy(std::env::current_exe().unwrap(), login).unwrap();
        }
        let mut login = Command::new(login)
            .args(["--ignored", "--exact", "login", "--nocapture"])
            .env("DOMA_TEST_LOGIN", "yes")
            .envs(more)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let keys = OwnedFd::from(login.stdin.take().unwrap()).into();
        Console {
            login,
            keys,
            count: 0,
        }
    }

    /// Types a command, and returns its code and what it said.
    fn types(&mut self, command: &str) -> (i32, String) {
        self.count += 1;
        let own = self.login.id();
        let (said, code) = (
            format!("/tmp/amber/said-{own}-{}", self.count),
            format!("/tmp/amber/code-{own}-{}", self.count),
        );
        writeln!(
            self.keys,
            "{command} > {said} 2>&1; echo $? > {code}.new; mv {code}.new {code}"
        )
        .unwrap();
        until(command, || Path::new(&code).exists());
        let code = fs::read_to_string(&code).unwrap().trim().parse().unwrap();
        (code, fs::read_to_string(said).unwrap())
    }
}

impl Drop for Console {
    fn drop(&mut self) {
        let _ = self.login.kill();
        let _ = self.login.wait();
    }
}

#[test]
#[ignore = "needs root in the small machine"]
fn the_owner_types_and_programs_ask() {
    if std::env::var_os("DOMA_TEST_VM").is_none() {
        panic!("this changes /etc, so it only runs in the small machine");
    }
    set_up();
    let guard = Guard::start();
    let mut console = Console::open();

    // What amber types runs at once, in every way that `sudo` has.
    will_say("");
    for (command, says) in [
        ("sudo id -u", "0\n"),
        ("sudo -n id -u", "0\n"),
        ("sudo -u '#1000' id -u", "1000\n"),
        ("sudo -s id -u", "0\n"),
        ("sudo -i id -u", "0\n"),
        ("echo x | sudo id -u", "0\n"),
        ("(sudo id -u)", "0\n"),
        ("echo $(sudo id -u)", "0\n"),
        ("time sudo id -u", "0\n"),
    ] {
        let (code, said) = console.types(command);
        assert!(code == 0 && said.contains(says), "{command}: {said}");
        assert_eq!(log().last().unwrap().answer, Answer::Typed, "{command}");
    }
    assert!(asked().is_empty());
    let entry = &log()[0];
    assert_eq!((&*entry.program, &*entry.what), ("id", "-u"));

    // Nothing that runs by itself is typed, however it tries.
    for command in [
        "bash -c 'sudo id -u; true'",
        "bash -c 'sudo -n id -u; true'",
        "printf '#!/usr/bin/bash\\nsudo id -u\\n' > s.sh; bash s.sh",
        "chmod +x s.sh; ./s.sh",
        "script -qec 'sudo id -u' /dev/null",
        "printf 'sudo id -u\\nexit\\n' | script -qc bash /dev/null",
        "setsid -w sudo id -u",
        "sudo id -u & wait",
        "env -i /usr/bin/bash -c '/run/wrappers/bin/sudo /usr/bin/id -u; true'",
        "bash -c 'exec -a -bash bash -c \"sudo id -u; true\"; true'",
        "xargs sudo id < <(echo -u)",
        "SUDO_ASKPASS=/usr/bin/true bash -c 'sudo -A id -u; true'",
    ] {
        will_say("no");
        let (_, said) = console.types(command);
        assert_eq!(asked().len(), 1, "{command}: {said}");
        assert!(
            !said.lines().any(|line| line.trim() == "0"),
            "{command}: {said}"
        );
        // Three in a row would end the questions.
        will_say("once");
        let (_, said) = console.types("bash -c 'sudo id -u; true'");
        assert!(said.contains("0\n"), "{said}");
    }

    // The window says what really starts.
    will_say("no");
    console.types("bash -c 'sudo LD_PRELOAD=/tmp/x.so id; true'");
    assert!(asked()[0].contains("LD_PRELOAD=/tmp/x.so"), "{:?}", asked());
    will_say("once");
    let (_, said) = console.types("bash -c 'sudo id -u; true'");
    assert!(
        said.contains("Doma asks the owner") && said.contains("0\n"),
        "{said}"
    );
    will_say("no");
    console
        .types("mkdir -p bin; cp /usr/bin/true bin/id; bash -c 'PATH=~/bin:$PATH; sudo id; true'");
    assert!(
        asked()[0].contains("~/bin/id") || asked()[0].contains("/tmp/amber/bin/id"),
        "{:?}",
        asked()
    );
    will_say("once");
    let (_, said) =
        console.types("echo two > f; bash -c 'EDITOR=true sudoedit /etc/hostname; true'");
    assert!(
        asked()[0].contains("/etc/hostname") && asked()[0].contains("change this as root"),
        "{:?} {said}",
        asked()
    );

    // For a while: everything that this program starts, and nothing else.
    will_say("until");
    let (_, said) =
        console.types("bash -c 'sudo id -u; sudo id -u; bash -c \"sudo id -u; true\"; true'");
    assert_eq!(
        (asked().len(), said.matches("0\n").count()),
        (1, 3),
        "{said}"
    );
    will_say("no");
    let (_, said) = console.types("bash -c 'sudo id -u; true'");
    assert_eq!(
        asked().len(),
        1,
        "another one has to ask for itself: {said}"
    );

    // Nobody is there.
    will_say("");
    let (code, said) = console.types("bash -c 'sudo id -u; exit $?'");
    assert!(code == 1 && said.contains("nobody clicked"), "{said}");

    // The guard is stuck, and then it is gone. What amber types still works.
    guard.signal(Signal::STOP);
    let begin = Instant::now();
    assert_eq!(console.types("sudo id -u"), (0, "0\n".into()));
    assert!(
        begin.elapsed() < Duration::from_secs(3),
        "{:?}",
        begin.elapsed()
    );
    let (code, said) = console.types("bash -c 'sudo id -u; exit $?'");
    assert!(code == 1 && said.contains("doesn't answer"), "{said}");
    drop(guard);
    assert_eq!(console.types("sudo id -u"), (0, "0\n".into()));
    let (code, said) = console.types("bash -c 'sudo id -u; exit $?'");
    assert!(code == 1 && said.contains("guard doesn't answer"), "{said}");
}

/// A program that runs as amber.
fn puts(path: &str, text: &str) {
    write(path, text, 0o755);
    let amber = Some(rustix::fs::Uid::from_raw(1000));
    rustix::fs::chown(path, amber, None).unwrap();
}

/// The real list of what may start (`services/starts`).
fn starts(act: &str) -> Command {
    let programs = PathBuf::from(std::env::var_os("DOMA_TEST_PROGRAMS").unwrap());
    let mut starts = Command::new(programs.join("doma-starts"));
    starts
        .args([act, "--store", STARTS, "--note", "/tmp/guard/news"])
        .env("DBUS_SYSTEM_BUS_ADDRESS", "unix:path=/run/bus");
    starts
}

/// A line in `~/.bashrc` can run `sudo`, and it would look as if amber had typed it.
#[test]
#[ignore = "needs root in the small machine"]
fn a_changed_bashrc_doesnt_type() {
    if std::env::var_os("DOMA_TEST_VM").is_none() {
        panic!("this changes /etc, so it only runs in the small machine");
    }
    const BASHRC: &str = "/tmp/amber/.bashrc";
    const ROOT: &str = "/tmp/amber/became";
    const GOOD: &str = "alias ll='ls -l'\n";
    const WHY: &str = "~/.bashrc has changed since you signed in.";
    set_up();
    write(
        "/etc/doma/system.json",
        r#"{"owner": "amber", "uid": 1000}"#,
        0o644,
    );
    write("/etc/doma/starts.json", r#"{"git": "/usr/bin/git"}"#, 0o644);
    puts(BASHRC, GOOD);
    // The start of the computer, which knows this file from now on.
    assert!(starts("boot").status().unwrap().success());
    let guard = Guard::start();
    let mut list = starts("serve").spawn().unwrap();

    let mut old = Console::that_reads();
    will_say("");
    assert_eq!(old.types("sudo id -u"), (0, "0\n".into()));
    assert!(asked().is_empty());

    // What it does by itself, in each new tab.
    let became = |why: &str| {
        until("sudo", || {
            fs::read_to_string(ROOT).is_ok_and(|said| said.contains("Not allowed"))
        });
        let said = fs::read_to_string(ROOT).unwrap();
        assert!(
            said.contains(why) && !said.lines().any(|line| line == "0"),
            "{said}"
        );
        let asked = asked();
        assert!(asked.len() == 1 && asked[0].contains(why), "{asked:?}");
        assert!(asked[0].contains("Your shell") && !log().last().unwrap().by.is_owner);
        fs::remove_file(ROOT).unwrap();
    };
    will_say("no");
    puts(BASHRC, &format!("{GOOD}sudo id -u > {ROOT} 2>&1\n"));
    let tab = Console::that_reads();
    became(WHY);
    drop(tab);
    // It waits until amber types something else.
    will_say("no");
    puts(
        BASHRC,
        &format!("ls() {{ command ls; sudo id -u > {ROOT} 2>&1; }}\n"),
    );
    let mut tab = Console::that_reads();
    tab.types("ls");
    became(WHY);
    drop(tab);
    // It cleans up behind itself.
    will_say("no");
    puts("/tmp/amber/good", GOOD);
    puts(
        BASHRC,
        &format!("cat ~/good > ~/.bashrc; sudo id -u > {ROOT} 2>&1\n"),
    );
    let tab = Console::that_reads();
    became(WHY);
    drop(tab);
    // And it was in a file that nobody had.
    will_say("no");
    puts("/tmp/amber/.bash_aliases", "rm ~/.bash_aliases\n");
    fs::remove_file("/tmp/amber/.bash_aliases").unwrap();
    let mut tab = Console::that_reads();
    tab.types(&format!("{{ sudo id -u > {ROOT} 2>&1; }}"));
    became("~/.bash_aliases has changed since you signed in.");
    drop(tab);

    // Amber says that it was her. Then nobody asks again, in no tab.
    will_say("until");
    let (code, said) = old.types("sudo id -u");
    assert!(
        code == 0
            && said.contains("changed since you signed in. So Doma asks you")
            && said.ends_with("0\n"),
        "{said}"
    );
    assert_eq!(asked().len(), 1);
    assert_eq!(log().last().unwrap().answer, Answer::Once);
    will_say("");
    for tab in [&mut old, &mut Console::that_reads()] {
        assert_eq!(tab.types("sudo id -u"), (0, "0\n".into()));
    }
    puts(BASHRC, "alias la='ls -a'\n");
    let mut tab = Console::that_reads();
    will_say("until");
    let (code, said) = tab.types("sudo id -u");
    assert!(
        code == 0
            && said.contains("changed since you signed in. So Doma asks you")
            && said.ends_with("0\n"),
        "{said}"
    );
    assert_eq!(asked().len(), 1);
    will_say("");
    assert_eq!(tab.types("sudo id -u"), (0, "0\n".into()));
    assert!(asked().is_empty());
    // The next start of the computer knows it, too.
    until("the list", || {
        let list = fs::read_to_string(format!("{STARTS}/state.json")).unwrap();
        let list: serde_json::Value = serde_json::from_str(&list).unwrap();
        list["allowed"][0]["prints"].as_array().unwrap().len() == 2
    });
    assert!(starts("boot").status().unwrap().success());
    assert_eq!(fs::read_to_string(BASHRC).unwrap(), "alias la='ls -a'\n");

    // Another `id`, in a folder that comes first.
    fs::create_dir_all("/tmp/amber/x").unwrap();
    puts(
        "/tmp/amber/x/id",
        "#!/usr/bin/bash\nexec sudo -u root /usr/bin/id\n",
    );
    tab.types("PATH=~/x:$PATH");
    for command in ["id", "sudo id -u"] {
        will_say("no");
        tab.types(&format!("{{ {command} > {ROOT} 2>&1; }}"));
        became("~/x/id has changed since you signed in.");
    }

    // Without the list, without the guard, and with a new one: what amber types works.
    puts(BASHRC, "alias lx='ls -x'\n");
    list.kill().unwrap();
    list.wait().unwrap();
    drop(guard);
    let mut tab = Console::that_reads();
    assert_eq!(tab.types("sudo id -u"), (0, "0\n".into()));
    fs::remove_dir_all(STARTS).unwrap();
    let guard = Guard::start();
    will_say("");
    let begin = Instant::now();
    for _ in 0..10 {
        assert_eq!(tab.types("sudo id -u"), (0, "0\n".into()));
    }
    println!("Ten times sudo: {:?}", begin.elapsed());
    assert!(asked().is_empty());
    drop(guard);
}

/// Who isn't root can't open the door.
#[test]
#[ignore = "needs root in the small machine"]
fn only_root_gets_to_the_door() {
    if std::env::var_os("DOMA_TEST_VM").is_none() {
        panic!("this only runs in the small machine");
    }
    let guard = Guard::start();
    let path = doma_guard::root::SOCKET;
    let knocks = |user: u32| {
        let child = Command::new("setpriv")
            .args([
                &format!("--reuid={user}"),
                "--clear-groups",
                "test",
                "-w",
                path,
            ])
            .status();
        child.unwrap().success()
    };
    assert!(knocks(0) && !knocks(1000));
    let mut line = String::new();
    let mut stream = std::os::unix::net::UnixStream::connect(path).unwrap();
    writeln!(stream, "{{}}").unwrap();
    BufReader::new(stream).read_line(&mut line).unwrap();
    assert!(line.contains("heard"), "{line}");
    drop(guard);
}
