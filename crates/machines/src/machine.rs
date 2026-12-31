//! One machine: its power, the shell that `testing/test-instrumentation.nix` of NixOS starts in it, and QEMU around it.

use crate::keys::key;
use crate::lines::{Lines, Silence};
use crate::picture::Picture;
use crate::run::{self, log};
use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use doma_preview::qemu::{Control, Trouble, ready};
use regex::Regex;
use rustix::process::{Pid, PidfdFlags, Signal, kill_process_group, pidfd_open};
use serde_json::{Value, json};
use std::cell::{Cell, RefCell, RefMut};
use std::io::{Write, pipe};
use std::os::unix::net::{UnixListener, UnixStream};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::rc::Rc;
use std::sync::Arc;
use std::thread::sleep;
use std::time::{Duration, Instant};
use std::{fs, io};

/// For everything that says nothing else. A whole test has five minutes, and whoever waited too long should say for what.
const LONG: Duration = Duration::from_secs(4 * 60);
/// How long QEMU may take for an answer on a busy computer.
const ANSWER: Duration = Duration::from_secs(60);
/// What the shell of the machine says once it is there.
const SHELL_IS_THERE: &str = "Spawning backdoor root shell...";
/// How often a test may start each machine. That takes about ten seconds each time, and a whole test less than a minute.
const MOST_STARTS: u32 = 3;
/// Fits into the buffer between QEMU and this program, and into one word for the kernel.
const PIECE: usize = 32 * 1024;

/// Clones are the same machine.
#[derive(Clone)]
pub struct Machine(Rc<Inside>);

struct Inside {
    name: String,
    /// Starts QEMU with everything that NixOS knows about this machine.
    script: PathBuf,
    /// For its disks, sockets and the memory of its firmware. They stay while it is off.
    folder: PathBuf,
    pictures: PathBuf,
    running: RefCell<Option<Running>>,
    connected: Cell<bool>,
    /// How often it was switched on, or has restarted.
    starts: Cell<u32>,
}

struct Running {
    process: Child,
    shell: UnixStream,
    answers: Arc<Lines>,
    console: Arc<Lines>,
    control: Control,
}

impl PartialEq for Machine {
    fn eq(&self, other: &Machine) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

impl std::fmt::Debug for Machine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.name())
    }
}

/// A word for the shell, whatever is in it.
pub fn quote(word: &str) -> String {
    let plain = |c: char| c.is_ascii_alphanumeric() || "@%+=:,./-_".contains(c);
    match !word.is_empty() && word.chars().all(plain) {
        true => word.into(),
        false => format!("'{}'", word.replace('\'', r#"'"'"'"#)),
    }
}

// --- Power
impl Machine {
    pub(crate) fn new(
        name: &str,
        script: &Path,
        all: &Path,
        pictures: &Path,
    ) -> io::Result<Machine> {
        let folder = all.join(format!("machine-{name}"));
        fs::create_dir_all(&folder)?;
        Ok(Machine(Rc::new(Inside {
            name: name.into(),
            script: script.into(),
            folder,
            pictures: pictures.into(),
            running: RefCell::default(),
            connected: Cell::new(false),
            starts: Cell::new(0),
        })))
    }

    pub fn name(&self) -> &str {
        &self.0.name
    }

    pub fn is_on(&self) -> bool {
        self.0.running.borrow().is_some()
    }

    /// Switches it on, and doesn't wait for anything in it. When its system restarts, it stays off.
    pub fn start(&self) {
        self.switch_on(false);
    }

    /// The same for a test in which its system restarts by itself.
    pub fn start_and_let_it_restart(&self) {
        self.switch_on(true);
    }

    fn switch_on(&self, restarts: bool) {
        if self.is_on() {
            return;
        }
        self.log("is switched on");
        self.count_starts(1);
        let folder = &self.0.folder;
        let listen = |name: &str| {
            let path = folder.join(name);
            _ = fs::remove_file(&path);
            UnixListener::bind(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
        };
        let (shell, control) = (listen("shell"), listen("control"));
        let socket = |name: &str| format!("socket,id={name},path={}", folder.join(name).display());
        let (says, everything) = pipe().expect("no pipe");
        let mut command = Command::new(&self.0.script);
        command
            .args([
                "-chardev",
                &socket("control"),
                "-mon",
                "chardev=control,mode=control",
            ])
            .args(["-chardev", &socket("shell"), "-device", "virtio-serial"])
            // This is /dev/hvc0 inside.
            .args([
                "-device",
                "virtconsole,chardev=shell",
                "-device",
                "virtio-rng-pci",
            ])
            .args(["-serial", "stdio", "-nographic"])
            .args((!restarts).then_some("-no-reboot"))
            .current_dir(folder)
            .env("TMPDIR", folder)
            .env("USE_TMPDIR", "1")
            .env("SHARED_DIR", folder.with_file_name("shared"))
            .env("NIX_EFI_VARS", folder.join("firmware.fd"))
            .envs(run::environment())
            // Open and silent, because it is the console's keyboard.
            .stdin(Stdio::piped())
            .stderr(everything.try_clone().expect("no pipe"))
            .stdout(everything)
            // So that everything it starts can be ended together with it.
            .process_group(0);
        let mut process = command
            .spawn()
            .unwrap_or_else(|error| panic!("{}: {error}", self.0.script.display()));
        // It holds the other end of the pipe.
        drop(command);
        let name = self.0.name.clone();
        let console = Lines::listen(says, move |line| {
            if !line.is_empty() {
                println!("{name} # {line}");
            }
        });
        run::remember_console(&self.0.name, &console);

        let mut accept = |listener: UnixListener| loop {
            if ready(&listener, Some(Instant::now() + Duration::from_secs(1))) {
                break listener.accept().expect("QEMU doesn't connect").0;
            }
            if let Ok(Some(status)) = process.try_wait() {
                panic!("{}: QEMU doesn't start, {status}", self.0.name);
            }
        };
        let (control, shell) = (accept(control), accept(shell));
        let control = Control::open(control, Instant::now() + ANSWER)
            .unwrap_or_else(|trouble| panic!("{}: {trouble}", self.0.name));
        let answers = Lines::listen(shell.try_clone().expect("no second end"), |_| ());
        self.0.connected.set(false);
        *self.0.running.borrow_mut() = Some(Running {
            process,
            shell,
            answers,
            console,
            control,
        });
    }

    /// Turns the system off, and waits until it has.
    pub fn shutdown(&self) {
        if self.is_on() {
            self.tell("poweroff");
            self.wait_for_shutdown(LONG);
        }
    }

    /// The power fails.
    pub fn crash(&self) {
        if self.is_on() {
            self.log("the power fails");
            // It may be gone before it can answer.
            _ = self
                .running()
                .control
                .call("quit", json!({}), None, Instant::now() + ANSWER);
            self.wait_for_shutdown(ANSWER);
        }
    }

    /// Waits until it is off. Somebody else does that.
    pub fn wait_for_shutdown(&self, patience: Duration) {
        if !self.is_on() {
            return;
        }
        let deadline = Instant::now() + patience;
        let end = {
            let running = self.running();
            pidfd_open(Pid::from_child(&running.process), PidfdFlags::empty())
        };
        // Without a process, there is nothing to wait for.
        if let Ok(end) = end {
            assert!(
                ready(&end, Some(deadline)),
                "{} is still on after {} seconds",
                self.0.name,
                patience.as_secs()
            );
        }
        self.count_restarts();
        self.pull_the_plug();
        self.log("is off");
    }

    /// Ends whatever still runs of it. At the end of a test, nobody asks its system first.
    pub(crate) fn pull_the_plug(&self) {
        if let Some(mut running) = self.0.running.take() {
            _ = kill_process_group(Pid::from_child(&running.process), Signal::KILL);
            _ = running.process.wait();
        }
        self.0.connected.set(false);
    }

    /// Presses Ctrl+Alt+Delete. Only for a machine that may restart.
    pub fn reboot(&self) {
        self.send_key("ctrl-alt-delete");
        self.0.connected.set(false);
    }

    /// Waits until its system takes commands. Everything that needs that does it by itself.
    pub fn connect(&self) {
        if self.0.connected.get() {
            return;
        }
        self.start();
        let begin = Instant::now();
        let deadline = begin + Duration::from_secs(300);
        while !self
            .answer(Some(deadline), "to start")
            .contains(SHELL_IS_THERE)
        {}
        self.0.connected.set(true);
        self.count_restarts();
        self.log(&format!(
            "takes commands after {:.1} s",
            begin.elapsed().as_secs_f32()
        ));
    }

    /// The same after its system has gone down by itself, and comes up again.
    pub fn reconnect(&self) {
        self.0.connected.set(false);
        self.connect();
    }

    /// Adds every time that its system has restarted by itself. QEMU says so, also when nobody has waited for that.
    pub(crate) fn count_restarts(&self) {
        let restarts = match &mut *self.0.running.borrow_mut() {
            Some(Running { control, .. }) => {
                while !control.is_closed() && ready(control.socket(), Some(Instant::now())) {
                    control.listen();
                }
                restarts(&control.events.drain(..).collect::<Vec<_>>())
            }
            None => 0,
        };
        self.count_starts(restarts);
    }

    fn count_starts(&self, more: u32) {
        let starts = self.0.starts.get() + more;
        self.0.starts.set(starts);
        if let Some(problem) = too_many(starts) {
            panic!("{} {problem}", self.0.name);
        }
    }

    fn running(&self) -> RefMut<'_, Running> {
        RefMut::map(self.0.running.borrow_mut(), |running| match running {
            Some(running) => running,
            None => panic!("{} is off", self.0.name),
        })
    }
}

// --- Commands, as root
impl Machine {
    /// Runs a command, for up to a quarter of an hour. Returns its result and what it printed.
    pub fn execute(&self, command: &str) -> (i32, String) {
        self.execute_within(command, Some(LONG))
    }

    /// What it prints, unless the machine is off or has never answered.
    pub fn say_if_there(&self, command: &str) -> Option<String> {
        let there = self.is_on() && self.0.connected.get();
        there.then(|| self.execute_within(command, Some(ANSWER)).1)
    }

    fn execute_within(&self, command: &str, patience: Option<Duration>) -> (i32, String) {
        self.connect();
        let limit = patience.map(|patience| format!("timeout {} ", patience.as_secs_f32()));
        // The machine ends the command itself. Its answer may need a moment more.
        let deadline = patience.map(|patience| Instant::now() + patience + ANSWER);
        let ask = |line: &str| {
            self.tell(line);
            self.answer(deadline, command)
        };
        let limited = format!("{}{}", limit.unwrap_or_default(), strict(command));
        let (result, printed) = through_a_shell(&limited, "/run/answer-for-the-test", ask)
            .unwrap_or_else(|problem| panic!("{}: {problem}: {command:.200}", self.0.name));
        (result, String::from_utf8_lossy(&printed).into_owned())
    }

    /// Goes on without an answer. After that, only [`reconnect`](Machine::reconnect) makes sense: it is for what takes the
    /// system down.
    pub fn send_command(&self, command: &str) {
        self.connect();
        self.log(&format!("is told: {command}"));
        self.tell(&strict(command));
    }

    /// Returns what the command printed.
    pub fn succeed(&self, command: impl AsRef<str>) -> String {
        self.must(command.as_ref(), None, true)
    }

    pub fn succeed_within(&self, command: impl AsRef<str>, patience: Duration) -> String {
        self.must(command.as_ref(), Some(patience), true)
    }

    /// The command must fail, and not because its program is missing or never ends. Returns what it printed.
    pub fn fail(&self, command: impl AsRef<str>) -> String {
        self.must(command.as_ref(), None, false)
    }

    pub fn fail_within(&self, command: impl AsRef<str>, patience: Duration) -> String {
        self.must(command.as_ref(), Some(patience), false)
    }

    fn must(&self, command: &str, patience: Option<Duration>, succeed: bool) -> String {
        let how = if succeed { "must succeed" } else { "must fail" };
        self.log(&format!("{how}: {command}"));
        let begin = Instant::now();
        let (result, printed) = self.execute_within(command, patience);
        self.log_time(begin);
        assert!(
            (result == 0) == succeed,
            "{}: this {how}, and it ended with {result}: {command}\n{printed}",
            self.0.name
        );
        // What `timeout` and a shell say in place of the program. That would prove nothing about a no.
        assert!(
            succeed || !matches!(result, 124 | 126 | 127),
            "{}: this didn't get as far as to fail, and ended with {result}: {command}\n{printed}",
            self.0.name
        );
        printed
    }

    /// Tries again and again, for up to a quarter of an hour.
    pub fn wait_until_succeeds(&self, command: impl AsRef<str>) -> String {
        self.wait_until_succeeds_within(command, LONG)
    }

    pub fn wait_until_succeeds_within(
        &self,
        command: impl AsRef<str>,
        patience: Duration,
    ) -> String {
        self.wait_until(command.as_ref(), patience, true)
    }

    pub fn wait_until_fails(&self, command: impl AsRef<str>) -> String {
        self.wait_until_fails_within(command, LONG)
    }

    pub fn wait_until_fails_within(&self, command: impl AsRef<str>, patience: Duration) -> String {
        self.wait_until(command.as_ref(), patience, false)
    }

    fn wait_until(&self, command: &str, patience: Duration, succeeds: bool) -> String {
        let how = if succeeds { "succeeds" } else { "fails" };
        self.log(&format!("waits until this {how}: {command}"));
        self.connect();
        let begin = Instant::now();
        loop {
            let (result, printed) = self.execute_within(command, Some(patience));
            if (result == 0) == succeeds {
                self.log_time(begin);
                return printed;
            }
            assert!(
                begin.elapsed() < patience,
                "{}: after {} seconds, this never {how}: {command}\n{printed}",
                self.0.name,
                patience.as_secs()
            );
            sleep(Duration::from_millis(500));
        }
    }

    /// Waits until a unit of systemd is active. It is a mistake if it has failed, or if nobody is about to start it.
    pub fn wait_for_unit(&self, unit: &str) {
        self.log(&format!("waits for {unit}"));
        self.connect();
        let begin = Instant::now();
        let state = || {
            self.execute(&format!("systemctl show -P ActiveState {unit}"))
                .1
                .trim()
                .to_owned()
        };
        loop {
            match state().as_str() {
                "active" => return self.log_time(begin),
                "failed" => panic!(
                    "{}: {unit} has failed\n{}",
                    self.0.name,
                    self.status_of(unit)
                ),
                // It may have started while we asked for the jobs.
                "inactive"
                    if self
                        .execute("systemctl list-jobs --full")
                        .1
                        .contains("No jobs")
                        && state() == "inactive" =>
                {
                    panic!(
                        "{}: nobody starts {unit}\n{}",
                        self.0.name,
                        self.status_of(unit)
                    )
                }
                other => assert!(
                    begin.elapsed() < LONG,
                    "{}: {unit} is still {other}",
                    self.0.name
                ),
            }
            sleep(Duration::from_millis(500));
        }
    }

    fn status_of(&self, unit: &str) -> String {
        self.execute(&format!("systemctl status --no-pager --full {unit}"))
            .1
    }

    pub fn wait_for_file(&self, path: &str, patience: Duration) {
        self.wait_until_succeeds_within(format!("test -e {}", quote(path)), patience);
    }

    /// Waits until the console with this number shows something like this.
    pub fn wait_until_tty_matches(&self, tty: u32, expression: &str) {
        self.log(&format!("waits for {expression} on the console {tty}"));
        let wanted = Regex::new(expression).unwrap_or_else(|error| panic!("{error}"));
        let read =
            format!("fold -w$(stty -F /dev/tty{tty} size | awk '{{print $2}}') /dev/vcs{tty}");
        self.connect();
        let begin = Instant::now();
        loop {
            let (_, text) = self.execute(&read);
            if wanted.is_match(&text) {
                return self.log_time(begin);
            }
            assert!(
                begin.elapsed() < LONG,
                "{}: {expression} never came, but\n{text}",
                self.0.name
            );
            sleep(Duration::from_millis(500));
        }
    }

    /// Waits for a line with this text on the serial console, where the kernel and the journal write. A line only counts
    /// once, and so do those before it: the same call again waits for the next one.
    pub fn wait_for_console_text(&self, text: &str, patience: Duration) {
        self.log(&format!("waits for this on its console: {text}"));
        let console = self.running().console.clone();
        let deadline = Instant::now() + patience;
        loop {
            match console.next(Some(deadline)) {
                Ok(line) if line.contains(text) => return,
                Ok(_) => {}
                Err(why) => panic!("{}: its console never said {text} ({why:?})", self.0.name),
            }
        }
    }

    /// Copies a file into the machine. Folders on the way are made.
    pub fn copy_to(&self, from: &Path, to: &str) {
        let content = fs::read(from).unwrap_or_else(|error| panic!("{}: {error}", from.display()));
        self.write_file(to, &content);
    }

    /// Makes a file in the machine.
    pub fn write_file(&self, path: &str, content: &[u8]) {
        let path = quote(path);
        self.succeed(format!("mkdir -p \"$(dirname {path})\" && : > {path}"));
        // Three bytes are four letters, so each piece stands for itself.
        for piece in content.chunks(PIECE / 4 * 3) {
            let (result, printed) = self.execute(&format!(
                "echo {} | base64 -d >> {path}",
                BASE64_STANDARD.encode(piece)
            ));
            assert_eq!(result, 0, "{}: {path}: {printed}", self.0.name);
        }
    }

    /// Copies a file out of the machine, to the pictures.
    pub fn copy_from(&self, from: &str, name: &str) {
        let content = self.succeed(format!("base64 -w 0 {}", quote(from)));
        let content = BASE64_STANDARD
            .decode(content)
            .unwrap_or_else(|error| panic!("{from}: {error}"));
        let to = self.0.pictures.join(name);
        fs::write(&to, content).unwrap_or_else(|error| panic!("{}: {error}", to.display()));
    }

    fn tell(&self, line: &str) {
        let sent = (&self.running().shell).write_all(format!("{line}\n").as_bytes());
        sent.unwrap_or_else(|error| {
            panic!("{}: its shell is gone ({error}): {line:.200}", self.0.name)
        });
    }

    fn answer(&self, deadline: Option<Instant>, to: &str) -> String {
        let answers = self.running().answers.clone();
        answers.next(deadline).unwrap_or_else(|why| match why {
            Silence::Over => panic!("{} went off instead of an answer: {to:.200}", self.0.name),
            Silence::TooLate => panic!("{} doesn't answer: {to:.200}", self.0.name),
        })
    }
}

/// What to say about a machine that a test has started so many times.
fn too_many(starts: u32) -> Option<String> {
    (starts > MOST_STARTS).then(|| {
        format!(
            "has started {starts} times. A test may start each machine {MOST_STARTS} times, so that it takes less than a minute \
             (docs/TESTING.md). Leave something out, or make a second test of it."
        )
    })
}

/// How many of these events of QEMU are a restart that the system in it has asked for.
fn restarts(events: &[Value]) -> u32 {
    let is_one = |event: &&Value| event["event"] == "RESET" && event["data"]["guest"] == true;
    events.iter().filter(is_one).count() as u32
}

/// The command in a shell of its own, which stops at the first mistake.
fn strict(command: &str) -> String {
    format!(
        "bash -c {}",
        quote(&format!("set -euo pipefail; {command}"))
    )
}

/// Runs a command in a shell. `ask` gives it a line, and returns the line that comes back. The result is that of the command,
/// and what it printed.
///
/// That waits in a file, and comes over in small pieces: QEMU throws away what a console says faster than anybody reads it.
fn through_a_shell(
    command: &str,
    file: &str,
    ask: impl Fn(&str) -> String,
) -> Result<(i32, Vec<u8>), String> {
    let said = ask(&format!(
        "{command} | base64 -w 0 > {file}; echo \"${{PIPESTATUS[0]}} $(stat -c %s {file})\""
    ));
    let (result, length) = said
        .split_once(' ')
        .and_then(|(result, length)| Some((result.parse().ok()?, length.parse::<usize>().ok()?)))
        .ok_or_else(|| format!("{said:?} is no result"))?;
    let mut printed = String::new();
    while printed.len() < length {
        let done = printed.len() / PIECE;
        let piece = ask(&format!(
            "dd if={file} bs={PIECE} skip={done} count=1 status=none; echo"
        ));
        let wanted = PIECE.min(length - printed.len());
        if piece.len() != wanted {
            return Err(format!("{} of {wanted} letters came", piece.len()));
        }
        printed += &piece;
    }
    let printed = BASE64_STANDARD
        .decode(printed)
        .map_err(|error| error.to_string())?;
    Ok((result, printed))
}

// --- In front of it
impl Machine {
    /// A command for QEMU (QMP).
    pub fn qemu(&self, command: &str, arguments: Value) -> Result<Value, Trouble> {
        let deadline = Instant::now() + ANSWER;
        self.running()
            .control
            .call(command, arguments, None, deadline)
    }

    /// Presses keys at the same time, by QEMU's names, such as `ctrl-alt-f1`, `ret`, `down` or `meta_l-q`.
    pub fn send_key(&self, keys: &str) {
        self.log(&format!("key {keys}"));
        self.press(keys);
    }

    /// Types a text, one letter after the other.
    pub fn send_chars(&self, text: impl AsRef<str>) {
        self.log(&format!("types {:?}", text.as_ref()));
        for letter in text.as_ref().chars() {
            self.press(&key(letter));
        }
    }

    fn press(&self, keys: &str) {
        // QEMU holds each of them for a tenth of a second, one after the other.
        let answer = self.qemu(
            "human-monitor-command",
            json!({"command-line": format!("sendkey {keys}")}),
        );
        assert!(
            answer.as_ref().is_ok_and(|text| text == ""),
            "{}: {keys}: {answer:?}",
            self.0.name
        );
        sleep(Duration::from_millis(10));
    }

    /// What its mouse and keyboard report, as QEMU has it (`input-send-event`).
    pub fn send_input(&self, events: &[Value]) {
        let answer = self.qemu("input-send-event", json!({"events": events}));
        answer.unwrap_or_else(|trouble| panic!("{}: {trouble}", self.0.name));
    }

    /// What is on its display. `None` if there is no display any more, because it went off.
    pub fn try_pixels(&self) -> Option<Picture> {
        if !self.is_on() {
            return None;
        }
        let path = self.0.folder.join("display.ppm");
        self.qemu("screendump", json!({"filename": path})).ok()?;
        let picture = Picture::from_ppm(&fs::read(&path).ok()?);
        _ = fs::remove_file(path);
        picture
    }

    pub fn pixels(&self) -> Picture {
        self.try_pixels()
            .unwrap_or_else(|| panic!("{} shows nothing", self.0.name))
    }

    /// Keeps a picture of its display, as `NAME.png` in the result of the test.
    pub fn screenshot(&self, name: &str) {
        self.log(&format!("picture {name}"));
        self.save(&self.pixels(), name);
    }

    /// The same with a picture from before.
    pub fn save(&self, picture: &Picture, name: &str) {
        let path = self.0.pictures.join(format!("{name}.png"));
        image::save_buffer(
            &path,
            &picture.bytes,
            picture.width as u32,
            picture.height as u32,
            image::ColorType::Rgb8,
        )
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    }

    pub fn log(&self, what: &str) {
        log(&format!("{}: {what}", self.0.name));
    }

    /// Only when it is worth a line.
    fn log_time(&self, begin: Instant) {
        let took = begin.elapsed().as_secs_f32();
        if took > 1.0 {
            self.log(&format!("that took {took:.1} s"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shell_gets_every_word_as_it_is() {
        assert_eq!(quote("/etc/os-release"), "/etc/os-release");
        for word in ["", "two words", "it's $HOME", "new\nline"] {
            let echo = Command::new("sh")
                .args(["-c", &format!("printf %s {}", quote(word))])
                .output();
            assert_eq!(String::from_utf8(echo.unwrap().stdout).unwrap(), word);
        }
    }

    #[test]
    fn a_fourth_start_is_a_mistake() {
        let folder =
            std::env::temp_dir().join(format!("doma-machines-starts-{}", std::process::id()));
        let machine = Machine::new("harbor", Path::new("/none"), &folder, &folder).unwrap();
        machine.count_starts(1);
        // Restarts say so themselves. What the test does to the machine from outside is counted where it happens.
        let events = [
            json!({"event": "RESET", "data": {"guest": true, "reason": "guest-reset"}}),
            json!({"event": "RESET", "data": {"guest": false, "reason": "host-qmp-system-reset"}}),
            json!({"event": "SHUTDOWN", "data": {"guest": true, "reason": "guest-shutdown"}}),
            json!({"event": "RESET", "data": {"guest": true, "reason": "guest-reset"}}),
        ];
        machine.count_starts(restarts(&events));
        assert_eq!(machine.0.starts.get(), 3);
        assert_eq!(too_many(3), None);
        let said = too_many(4).unwrap();
        assert!(said.starts_with("has started 4 times."), "{said}");
        fs::remove_dir_all(folder).unwrap();
    }

    /// As in a machine, in a shell of this computer.
    #[test]
    fn a_command_comes_back_with_its_result() {
        let file = std::env::temp_dir().join(format!("doma-machines-{}", std::process::id()));
        let mut shell = Command::new("bash")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let answers = Lines::listen(shell.stdout.take().unwrap(), |_| ());
        let keyboard = shell.stdin.take().unwrap();
        let run = |command: &str| {
            let ask = |line: &str| {
                (&keyboard)
                    .write_all(format!("{line}\n").as_bytes())
                    .unwrap();
                answers.next(Some(Instant::now() + ANSWER)).unwrap()
            };
            let file = file.display().to_string();
            let (result, printed) = through_a_shell(&strict(command), &file, ask).unwrap();
            (result, String::from_utf8(printed).unwrap())
        };
        assert_eq!(
            run("echo one; echo 'two  words'"),
            (0, "one\ntwo  words\n".into())
        );
        assert_eq!(
            run("echo before; false; echo after"),
            (1, "before\n".into())
        );
        assert_eq!(run("false | true"), (1, String::new()));
        let numbers: String = (1..=20_000).map(|number| format!("{number}\n")).collect();
        assert_eq!(run("seq 20000"), (0, numbers));
        drop(keyboard);
        shell.wait().unwrap();
        fs::remove_file(file).unwrap();
    }
}
