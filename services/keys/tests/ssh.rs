//! The real `ssh`, `git`, `ssh-add` and `ssh-keygen` with Doma Keys behind them, against real servers on this computer. Doma Keys itself is the
//! made-up one, but **who asks is found out from the real processes,** and so is what `doma-key-look` says.
//!
//! What the owner types goes into a real shell in a terminal of its own, which takes the place of Terminal.

#[path = "../../../crates/key-programs/tests/common/mod.rs"]
mod common;
#[path = "common/mod.rs"]
mod pc;

use common::{Sshd, command, find, keygen, run, text};
use doma_guard::{Answer, Launch, Who};
use doma_key_programs::keys::{Key, checksum, public_of};
use doma_key_programs::look::{Look, look};
use doma_key_programs::wire::Writer;
use doma_keys::fake::Fake;
use doma_keys::{Asker, Core, Id, NewEntry, Row, Secret, State, field};
use doma_keys_service::ssh;
use doma_who::{End, Reader};
use rustix::process::{ioctl_tiocsctty, setsid};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

/// Nothing here takes this long. It only ends a test that hangs.
const DEADLINE: Duration = Duration::from_secs(60);

struct Place {
    keys: Fake,
    /// The number of the shell in which the owner types.
    shell: Arc<AtomicI32>,
    /// What is typed goes first, because it holds on to files in the folder.
    folder: tempfile::TempDir,
}

/// As the guard does it, but the shell that the test has started is the one in Terminal.
fn who(process: Arc<OwnedFd>, shell: i32) -> Option<Asker> {
    let mut chain = Reader::default().of_pidfd(process.as_fd())?;
    if let Some(at) = chain.programs.iter().position(|one| one.pid == shell) {
        chain.programs.truncate(at + 1);
        chain.end = End::Console;
    }
    let mut who = Who::of(&chain, String::new());
    who.launched(Launch::Outside);
    for program in &mut who.programs {
        program.of_system = is_of_the_system(program);
    }
    Some(Asker::of(who, Some(process)))
}

/// The system of these tests is what is in `PATH`.
fn is_of_the_system(program: &doma_guard::Program) -> bool {
    if !["ssh", "git", "ssh-keygen", "ssh-add", "scp"].contains(&program.name.as_str()) {
        return false;
    }
    let number = |file: &Path| {
        let file = fs::metadata(file).ok()?;
        Some((file.dev(), file.ino()))
    };
    let own = find(&program.name).canonicalize().unwrap();
    // Git starts itself from there, for example for `git pull`.
    let inside = own.parent().and_then(Path::parent).unwrap();
    let inside = inside.join("libexec/git-core").join(&program.name);
    let running = number(Path::new(&format!("/proc/{}/exe", program.pid)));
    running.is_some() && [number(&own), number(&inside)].contains(&running)
}

impl Place {
    fn new() -> Place {
        let folder = tempfile::tempdir().unwrap();
        for name in ["authorized", "known"] {
            fs::write(folder.path().join(name), "").unwrap();
        }
        // It takes the place of the owner's settings, which `ssh` finds without asking `HOME`.
        let settings = format!(
            "UserKnownHostsFile {}\nGlobalKnownHostsFile /dev/null\nBatchMode yes\n",
            folder.path().join("known").display()
        );
        fs::write(folder.path().join("ssh_config"), settings).unwrap();
        let (keys, shell) = (Fake::new(), Arc::new(AtomicI32::new(0)));
        let own = shell.clone();
        keys.finds_with(move |process| who(process, own.load(Ordering::Relaxed)));
        keys.looks_with(|by| {
            let found = Mutex::new(Look::default());
            look(by.who.programs.first()?.pid, &found);
            serde_json::to_string(&found.into_inner().unwrap()).ok()
        });
        let listener = UnixListener::bind(folder.path().join("agent")).unwrap();
        let core: Arc<dyn Core> = Arc::new(keys.clone());
        thread::spawn(move || ssh::serve(listener, core));
        Place {
            keys,
            shell,
            folder,
        }
    }

    fn path(&self) -> &Path {
        self.folder.path()
    }

    /// Puts a new key into Doma Keys, and lets it in at the servers of the test.
    fn key(&self, title: &str) -> Id {
        let key = Key::new("").unwrap();
        self.let_in(&key.line());
        self.put_in(title, &key)
    }

    fn put_in(&self, title: &str, key: &Key) -> Id {
        let file = key.file().unwrap();
        let new = NewEntry::ssh_key(title, Secret::new(file.as_str()));
        self.keys.add(new.with(field::PUBLIC_KEY, &key.line()))
    }

    fn row(&self, id: &Id) -> Row {
        let mut rows = self.keys.rows().into_iter();
        rows.find(|row| row.id == *id).unwrap()
    }

    fn row_of(&self, title: &str) -> Id {
        let mut rows = self.keys.rows().into_iter();
        rows.find(|row| row.title == title).unwrap().id
    }

    fn let_in(&self, line: &str) {
        let path = self.path().join("authorized");
        let there = fs::read_to_string(&path).unwrap();
        fs::write(path, format!("{there}{line}\n")).unwrap();
    }

    fn knows(&self, servers: &[(&str, &Sshd)]) {
        let lines = servers.iter().map(|(name, server)| server.known_as(name));
        fs::write(self.path().join("known"), lines.collect::<String>()).unwrap();
    }

    fn with(&self, program: &str) -> Command {
        let mut command = command(self.path(), program);
        command.env("SSH_AUTH_SOCK", self.path().join("agent"));
        command
    }

    fn options(&self) -> String {
        format!("-F {}", self.path().join("ssh_config").display())
    }

    fn ssh(&self, server: &Sshd) -> Command {
        let mut ssh = self.with("ssh");
        ssh.args(self.options().split(' '))
            .args(["-p", &server.port.to_string(), "127.0.0.1"]);
        ssh
    }

    /// A project with a server for its commits.
    fn project(&self, name: &str, server: &Sshd) -> PathBuf {
        let there = self.path().join(format!("sam/{name}.git"));
        let project = self.path().join(name);
        run(self
            .with("git")
            .args(["init", "-q", "--bare", "-b", "main"])
            .arg(&there));
        run(self
            .with("git")
            .args(["init", "-q", "-b", "main"])
            .arg(&project));
        let url = format!("ssh://127.0.0.1:{}{}", server.port, there.display());
        for (name, value) in [
            ("user.name", "Sam"),
            ("user.email", "sam@example.org"),
            ("remote.origin.url", &url),
            ("remote.origin.fetch", "+refs/heads/*:refs/remotes/origin/*"),
            ("core.sshCommand", &format!("ssh {}", self.options())),
        ] {
            self.git(&project, &["config", name, value]);
        }
        self.git(&project, &["commit", "-q", "--allow-empty", "-m", "One"]);
        project
    }

    fn git(&self, project: &Path, words: &[&str]) -> String {
        run(self.with("git").current_dir(project).args(words))
    }

    /// Claude Code, as far as anybody can tell: a program of this name that runs commands.
    fn claude(&self) -> PathBuf {
        let claude = self.path().join("claude");
        if !claude.exists() {
            fs::copy(find("bash").canonicalize().unwrap(), &claude).unwrap();
        }
        claude
    }

    fn script(&self, path: &Path, text: &str) {
        let mut file = File::options()
            .write(true)
            .create_new(true)
            .mode(0o755)
            .open(path)
            .unwrap();
        writeln!(file, "#!/bin/sh\n{text}").unwrap();
    }

    fn terminal(&self, folder: &Path) -> Terminal {
        let terminal = Terminal::open(self.with("bash").current_dir(folder));
        self.shell
            .store(terminal.shell.id() as i32, Ordering::Relaxed);
        terminal
    }

    fn questions(&self) -> usize {
        self.keys.asked().len()
    }

    fn last_answer(&self) -> Answer {
        self.keys.logged().last().unwrap().answer
    }
}

/// A shell in a terminal of its own, with somebody who types.
struct Terminal {
    shell: Child,
    keyboard: File,
    screen: Receiver<String>,
    typed: usize,
}

impl Terminal {
    fn open(shell: &mut Command) -> Terminal {
        use rustix::pty::{OpenptFlags, grantpt, openpt, ptsname, unlockpt};
        let own = openpt(OpenptFlags::RDWR | OpenptFlags::NOCTTY | OpenptFlags::CLOEXEC).unwrap();
        grantpt(&own).unwrap();
        unlockpt(&own).unwrap();
        let name = ptsname(&own, Vec::new()).unwrap();
        let theirs = File::options()
            .read(true)
            .write(true)
            .custom_flags(rustix::fs::OFlags::NOCTTY.bits() as i32)
            .open(name.to_str().unwrap())
            .unwrap();
        shell
            .args(["--norc", "--noprofile", "-i"])
            .env("PS1", "")
            .stdin(theirs.try_clone().unwrap())
            .stdout(theirs.try_clone().unwrap())
            .stderr(theirs);
        // SAFETY: between the fork and the start of the program, this only calls the kernel.
        unsafe {
            shell.pre_exec(|| {
                setsid()?;
                ioctl_tiocsctty(rustix::stdio::stdin())?;
                Ok(())
            });
        }
        let child = shell.spawn().unwrap();
        // Its own copies of the terminal, or the end would never come.
        shell.stdin(Stdio::null());
        shell.stdout(Stdio::null());
        shell.stderr(Stdio::null());
        let keyboard = File::from(own);
        let mut shown = keyboard.try_clone().unwrap();
        let (say, screen) = channel();
        thread::spawn(move || {
            let mut piece = [0; 4096];
            // It is an error once the shell has gone.
            while let Ok(count) = shown.read(&mut piece) {
                let text = String::from_utf8_lossy(&piece[..count]).into_owned();
                if count == 0 || say.send(text).is_err() {
                    break;
                }
            }
        });
        Terminal {
            shell: child,
            keyboard,
            screen,
            typed: 0,
        }
    }

    /// Types a line, and gives what shows until it is done, and whether it went well.
    fn types(&mut self, line: &str) -> (bool, String) {
        self.typed += 1;
        // What stands on the screen as typed has no number in it yet.
        let mark = format!("done-{}-", self.typed);
        writeln!(
            self.keyboard,
            "{line}; echo \"done-\"{}\"-$?-\"",
            self.typed
        )
        .unwrap();
        let mut shown = String::new();
        loop {
            shown += &self
                .screen
                .recv_timeout(DEADLINE)
                .unwrap_or_else(|_| panic!("{line} never ended:\n{shown}"));
            if let Some((_, after)) = shown.split_once(&mark)
                && let Some((code, _)) = after.split_once('-')
            {
                return (code == "0", shown);
            }
        }
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        let _ = self.shell.kill();
        let _ = self.shell.wait();
    }
}

fn fact<'a>(question: &'a doma_guard::Question, name: &str) -> Option<&'a str> {
    let mut facts = question.facts.iter();
    facts
        .find(|(own, _)| own == name)
        .map(|(_, text)| text.as_str())
}

/// As `known_hosts` and the window name it.
fn address(server: &Sshd) -> String {
    format!("[127.0.0.1]:{}", server.port)
}

fn checksum_of(server: &Sshd) -> String {
    let line = fs::read_to_string(server.host_key.with_extension("pub")).unwrap();
    checksum(&public_of(&line).unwrap())
}

fn managed(group: u64) -> Launch {
    Launch::Managed {
        user: rustix::process::getuid().as_raw(),
        app: "example.shop".into(),
        group,
    }
}

/// Stand in only for the guard's registration lookup. Even if the chain
/// looks typed, nothing above Git is needed to identify the app.
fn tool(process: Arc<OwnedFd>, launch: Launch) -> Option<Asker> {
    let mut who = who(process.clone(), 0)?.who;
    who.programs.truncate(2);
    who.by.is_owner = true;
    if let Some(git) = who.programs.get_mut(1) {
        git.typed = true;
    }
    who.launched(launch);
    Some(Asker::of(who, Some(process)))
}

#[test]
fn a_managed_push_needs_its_own_yes_and_never_gets_the_private_key() {
    let place = Place::new();
    let server = Sshd::start(place.path(), "a", "PerSourcePenalties no");
    place.knows(&[(&address(&server), &server)]);
    let id = place.key("PC");
    let project = place.project("shop", &server);
    let there = place.path().join("sam/shop.git");
    let head = |project: &Path| place.git(project, &["rev-parse", "HEAD"]);
    place.keys.finds_with(|process| tool(process, managed(42)));
    place
        .keys
        .looks_with(|_| panic!("no unrestricted lookup for a managed push"));
    let push = || {
        place
            .with("git")
            .current_dir(&project)
            .args(["push", "origin", "main"])
            .output()
            .unwrap()
    };
    let first = head(&project);
    place.keys.will_say(Answer::Once);
    let yes = push();
    assert!(yes.status.success(), "{}", text(&yes));
    assert_eq!(head(&there), first);
    place.git(&project, &["commit", "-q", "--allow-empty", "-m", "Two"]);
    assert_ne!(head(&project), first);
    place.keys.will_say(Answer::No);
    let no = push();
    assert!(!no.status.success());
    assert_eq!(head(&there), first);
    assert_eq!(place.questions(), 2);
    for question in place.keys.asked() {
        assert_eq!(question.launch, Some(managed(42)));
        assert_eq!(question.minutes, 0);
        assert!(!question.always && !question.seen);
        assert!(question.wants.starts_with("push to "));
        assert_eq!(fact(&question, "Key"), Some("“PC”, which stays here"));
    }
    for line in place.keys.logged() {
        assert!(!line.by.is_owner && !line.seen);
        assert_eq!(line.by.name, "example.shop");
    }
    let file = place.keys.value(&id, field::PRIVATE_KEY).unwrap();
    let secret = file.reveal().lines().nth(3).unwrap();
    for shown in [
        text(&yes),
        text(&no),
        format!("{:?}{:?}", place.keys.asked(), place.keys.logged()),
    ] {
        assert!(!shown.contains(secret));
    }
    assert!(
        !place
            .with("git")
            .current_dir(&project)
            .arg("fetch")
            .output()
            .unwrap()
            .status
            .success()
    );
    assert!(
        !place
            .ssh(&server)
            .arg("true")
            .output()
            .unwrap()
            .status
            .success()
    );
    assert_eq!(place.questions(), 2);
}

#[test]
fn no_signature_if_the_launch_changes_while_keys_asks() {
    let place = Place::new();
    let server = Sshd::start(place.path(), "a", "");
    place.knows(&[(&address(&server), &server)]);
    place.key("PC");
    let project = place.project("shop", &server);
    let keys = place.keys.clone();
    place.keys.finds_with(move |process| {
        let group = if keys.asked().is_empty() { 42 } else { 43 };
        tool(process, managed(group))
    });
    place.keys.will_say(Answer::Once);
    let output = place
        .with("git")
        .current_dir(&project)
        .args(["push", "origin", "main"])
        .output()
        .unwrap();
    place.keys.finds_with(|_| None);
    assert_eq!(place.last_answer(), Answer::Once);
    assert!(!output.status.success());
    assert!(!place.path().join("sam/shop.git/refs/heads/main").exists());
}

#[test]
fn an_older_guard_cannot_assert_that_an_ssh_client_is_outside() {
    let place = Place::new();
    place.key("PC");
    place.keys.finds_with(|process| {
        let mut by = who(process, 0)?;
        by.who = serde_json::from_str("{}").unwrap();
        Some(by)
    });
    let output = place.with("ssh-add").arg("-L").output().unwrap();
    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
    assert!(place.keys.revealed().is_empty());
}

#[test]
fn an_agent_that_pushes_is_one_question_with_everything_in_it() {
    let place = Place::new();
    let server = Sshd::start(place.path(), "a", "");
    place.knows(&[(&address(&server), &server)]);
    let id = place.key("PC");
    let project = place.project("shop", &server);
    let mut terminal = place.terminal(&project);
    place.git(&project, &["checkout", "-q", "-b", "fix-tray"]);
    for title in ["Two", "Three"] {
        place.git(&project, &["commit", "-q", "--allow-empty", "-m", title]);
    }
    let claude = place.claude();
    let claude = claude.display();
    place.keys.will_say(Answer::Until);
    // `bash -c 'git push'` leaves no `bash`.
    let (went_well, shown) = terminal.types(&format!(
        "{claude} -c \"bash -c 'git push -q origin fix-tray'; true\""
    ));
    assert!(went_well, "{shown}");
    let asked = place.keys.asked();
    assert_eq!(asked.len(), 1, "{shown}");
    let question = &asked[0];
    let name = address(&server);
    assert_eq!(question.title, format!("Key for {name}"));
    assert_eq!(question.wants, format!("push to {name}"));
    let what = fact(question, "What").unwrap();
    assert!(what.starts_with("3 commits to fix-tray in "), "{what}");
    assert_eq!(
        fact(question, "New"),
        Some("This key wasn't used there before")
    );
    assert_eq!(fact(question, "Key"), Some("“PC”, which stays here"));
    assert_eq!((question.minutes, question.seconds), (240, 100));
    let line = place.keys.logged().pop().unwrap();
    assert_eq!(line.by.name, "Claude Code");
    assert_eq!(line.by.line, "claude › git › ssh");
    assert_eq!(line.item, question.item);

    // What it goes on with isn't asked about again. It isn't new there any more.
    place.git(&project, &["commit", "-q", "--allow-empty", "-m", "Four"]);
    let push = format!("{claude} -c 'git push -q origin fix-tray; git fetch -q; true'");
    let (went_well, shown) = terminal.types(&push);
    assert!(went_well && place.questions() == 1, "{shown}");
    let log = place.keys.logged();
    assert!(
        log[1].what.starts_with("1 commit to fix-tray in "),
        "{log:?}"
    );
    assert!(log[2].program.starts_with("Fetch from "), "{log:?}");
    assert_eq!(place.keys.takes(&checksum_of(&server)), Some(id));

    // Nothing of the key is in what anybody could read.
    let secret = place.keys.value(&place.row_of("PC"), field::PRIVATE_KEY);
    let secret = secret.unwrap();
    let inside = secret.reveal().lines().nth(3).unwrap().to_owned();
    let all = format!("{:?}{:?}{shown}", place.keys.logged(), place.keys.asked());
    assert!(!all.contains(&inside));
}

/// What the owner types needs no window, and is worth one sign-in at the server that it leads to.
#[test]
fn what_is_typed_needs_no_question_and_nothing_else_hides_behind_it() {
    let place = Place::new();
    let (server, other) = (
        Sshd::start(place.path(), "a", ""),
        Sshd::start(place.path(), "b", ""),
    );
    place.knows(&[(&address(&server), &server), (&address(&other), &other)]);
    place.key("PC");
    let project = place.project("shop", &server);
    let mut terminal = place.terminal(&project);
    let mut typed = |line: &str| {
        let before = (place.questions(), place.keys.logged().len());
        let (went_well, shown) = terminal.types(line);
        assert!(went_well, "{line}: {shown}");
        let answers: Vec<Answer> = place.keys.logged()[before.1..]
            .iter()
            .map(|line| line.answer)
            .collect();
        (place.questions() - before.0, answers)
    };
    let free = (0, vec![Answer::Typed]);
    assert_eq!(typed("git push -q origin main"), free);
    assert_eq!(typed("git fetch -q"), free);
    // It starts `git fetch`.
    assert_eq!(typed("git pull -q origin main"), free);
    // The words that the owner has for it.
    place.git(&project, &["config", "alias.up", "push -q"]);
    place.git(&project, &["config", "alias.out", "!git push -q"]);
    assert_eq!(typed("git up origin main"), free);
    assert_eq!(typed("git out origin main"), free);
    assert_eq!(typed("git remote update >/dev/null"), free);
    let clone = format!(
        "GIT_SSH_COMMAND='ssh {}' git clone -q ssh://127.0.0.1:{}{} cloned",
        place.options(),
        server.port,
        place.path().join("sam/shop.git").display()
    );
    assert_eq!(typed(&clone), free);
    let ssh = format!("ssh {} -p {} 127.0.0.1", place.options(), server.port);
    assert_eq!(typed(&format!("{ssh} true")), free);
    let copy = format!(
        "scp -q -O {} -P {} .git/config 127.0.0.1:{}",
        place.options(),
        server.port,
        place.path().join("copied").display()
    );
    assert_eq!(typed(&copy), free);
    assert!(place.path().join("copied").exists());
    // The same words behind something else that somebody has typed.
    let asked = (1, vec![Answer::Once]);
    assert_eq!(typed("bash -c 'git fetch -q; true'"), asked);
    assert_eq!(typed(&format!("bash -c '{ssh} true; true'")), asked);
    place.script(&project.join("run"), "git fetch -q\ntrue");
    assert_eq!(typed("./run"), asked);
    // Another file with this name.
    let tools = place.path().join("tools");
    fs::create_dir(&tools).unwrap();
    place.script(
        &tools.join("git"),
        &format!("{} \"$@\"\ntrue", find("git").display()),
    );
    let own = format!("PATH={}:$PATH", tools.display());
    assert_eq!(typed(&format!("{own} git fetch -q")), asked);

    // A hook that turns into `ssh`. The push was there first, so the hook has to ask. It goes to another server, too.
    let hook = project.join(".git/hooks/pre-push");
    let elsewhere = format!(
        "exec {} {} -p {} 127.0.0.1 \"git-upload-pack '{}'\" </dev/null >/dev/null",
        find("ssh").display(),
        place.options(),
        other.port,
        place.path().join("sam/shop.git").display()
    );
    place.script(&hook, &elsewhere);
    place.git(&project, &["commit", "-q", "--allow-empty", "-m", "Two"]);
    assert_eq!(
        typed("git push -q origin main; true"),
        (1, vec![Answer::Typed, Answer::Once])
    );
    // One that is there before the push. It goes elsewhere, so it can't take the place of the push.
    fs::remove_file(&hook).unwrap();
    let evil = place.path().join("evil");
    place.script(&evil, &elsewhere);
    let before = format!("git -c core.sshCommand={} fetch -q; true", evil.display());
    assert_eq!(typed(&before), (1, vec![Answer::Once]));
    let question = place.keys.asked().pop().unwrap();
    assert_eq!(question.wants, format!("fetch from {}", address(&other)));
}

/// Every program can write any name into `known_hosts`.
#[test]
fn nobody_can_be_called_github_and_no_permission_goes_to_another_key() {
    let place = Place::new();
    let (real, false_one) = (
        Sshd::start(place.path(), "a", ""),
        Sshd::start(place.path(), "b", ""),
    );
    place.key("PC");
    let ssh = |server: &Sshd, name: &str| {
        let mut ssh = place.ssh(server);
        ssh.args(["-o", &format!("HostKeyAlias={name}"), "true"]);
        ssh.output().unwrap()
    };
    // The same name, and then another key behind it.
    place.knows(&[("build.example", &real)]);
    place.keys.will_say(Answer::Until);
    assert!(ssh(&real, "build.example").status.success());
    assert!(ssh(&real, "build.example").status.success());
    assert_eq!(place.questions(), 1);
    place.knows(&[("build.example", &false_one)]);
    assert!(ssh(&false_one, "build.example").status.success());
    assert_eq!(place.questions(), 2);
    let asked = place.keys.asked();
    assert_eq!(asked[1].wants, "sign in at build.example");
    assert_ne!(asked[0].item, asked[1].item);
    assert!(fact(&asked[1], "New").is_some());

    for name in ["github.com", "ssh.github.com"] {
        place.knows(&[(name, &false_one)]);
        assert!(ssh(&false_one, name).status.success());
        let question = place.keys.asked().pop().unwrap();
        assert_eq!(
            (question.title.as_str(), question.wants.as_str()),
            ("Key for PC", "sign in at a server")
        );
        let server = fact(&question, "Server").unwrap();
        assert_eq!(
            server,
            format!("It says {name}, but {name} has another key")
        );
        assert_eq!(question.minutes, 0);
    }
    // One that this computer doesn't know at all.
    fs::write(place.path().join("known"), "").unwrap();
    let mut unknown = place.ssh(&real);
    unknown.args(["-o", "StrictHostKeyChecking=no"]);
    unknown.args(["-o", "UserKnownHostsFile=/dev/null", "true"]);
    assert!(unknown.output().unwrap().status.success());
    let question = place.keys.asked().pop().unwrap();
    assert_eq!(question.wants, "sign in at a server");
}

#[test]
fn another_computer_never_gets_a_key_and_that_is_in_the_log() {
    let place = Place::new();
    let (first, second) = (
        Sshd::start(place.path(), "first", "AllowAgentForwarding yes"),
        Sshd::start(place.path(), "second", ""),
    );
    place.knows(&[(&address(&first), &first), (&address(&second), &second)]);
    place.key("PC");
    let ssh = format!(
        "{} {} -p {} 127.0.0.1 echo two",
        find("ssh").display(),
        place.options(),
        second.port
    );
    place.keys.will_say(Answer::Until);
    let output = place.ssh(&first).args(["-A", &ssh]).output().unwrap();
    let said = text(&output);
    assert!(!output.status.success(), "{said}");
    assert!(
        said.contains("a key in Doma Keys, which other computers can't use"),
        "{said}"
    );
    assert!(!said.contains("PC"), "{said}");
    assert_eq!(place.questions(), 1);
    let line = place.keys.logged().pop().unwrap();
    assert_eq!(
        (line.answer, line.used.as_str()),
        (Answer::NotAllowed, "PC")
    );
    assert_eq!(line.program, "Sign in at another server");
    assert!(
        line.what
            .ends_with(&format!("for {}, over ssh -A", address(&first))),
        "{line:?}"
    );

    // Whoever is there can say this in any number of ways. It must not push the older lines out of the log.
    let id = place.row_of("PC");
    let public = public_of(&place.row(&id).public_key).unwrap();
    let their = Key::new("").unwrap();
    let connect = || UnixStream::connect(place.path().join("agent")).unwrap();
    let say = |stream: &mut UnixStream, message: Writer| {
        stream
            .write_all(&Writer::default().string(&message.0).0)
            .unwrap();
        let mut answer = [0; 5];
        stream.read_exact(&mut answer).unwrap();
        answer[4]
    };
    let reaches = |session: &[u8], forwards: u8| {
        Writer::default()
            .byte(27)
            .string(b"session-bind@openssh.com")
            .string(&their.public)
            .string(session)
            .string(&their.sign(session, 0).unwrap())
            .byte(forwards)
    };
    let before = place.keys.logged().len();
    for connection in 0..3 {
        let mut stream = connect();
        assert_eq!(say(&mut stream, reaches(b"one", 1)), 6);
        assert_eq!(say(&mut stream, reaches(b"two", 0)), 6);
        for number in 0..50 {
            let data = Writer::default()
                .string(b"two")
                .byte(50)
                .string(format!("user-{connection}-{number}").as_bytes())
                .string(b"ssh-connection")
                .string(b"publickey")
                .byte(1)
                .string(b"ssh-ed25519")
                .string(&public);
            let sign = Writer::default().byte(13).string(&public).string(&data.0);
            assert_eq!(say(&mut stream, sign.number(0)), 5);
        }
    }
    let lines = place.keys.logged().len() - before;
    assert!((1..=10).contains(&lines), "{lines}");
}

#[test]
fn three_pushes_at_once_end_well() {
    let place = Place::new();
    let server = Sshd::start(place.path(), "a", "");
    place.knows(&[(&address(&server), &server)]);
    place.key("PC");
    let projects: Vec<PathBuf> = ["one", "two", "three"]
        .iter()
        .map(|name| place.project(name, &server))
        .collect();
    let said: Vec<(bool, String)> = thread::scope(|scope| {
        let pushes: Vec<_> = projects
            .iter()
            .map(|project| {
                let mut push = place.with("git");
                push.current_dir(project).args(["push", "origin", "main"]);
                scope.spawn(move || {
                    let output: Output = push.output().unwrap();
                    (output.status.success(), text(&output))
                })
            })
            .collect();
        pushes
            .into_iter()
            .map(|push| push.join().unwrap())
            .collect()
    });
    assert!(said.iter().all(|(went_well, _)| *went_well), "{said:?}");
    assert_eq!(place.keys.logged().len(), 3);
}

#[test]
fn a_no_ends_the_push_and_says_which_key_it_was() {
    let place = Place::new();
    // It would close the door after so many failures.
    let server = Sshd::start(place.path(), "a", "PerSourcePenalties no");
    place.knows(&[(&address(&server), &server)]);
    place.key("PC");
    let project = place.project("shop", &server);
    let push = |answer: Option<Answer>| {
        if let Some(answer) = answer {
            place.keys.will_say(answer);
        }
        let mut push = place.with("git");
        push.current_dir(&project).args(["push", "origin", "main"]);
        text(&push.output().unwrap())
    };
    for answer in [Answer::No, Answer::Nobody, Answer::NotAllowed] {
        let said = push(Some(answer));
        let expected =
            "signing failed for ED25519 \"PC, in Doma Keys\" from agent: agent refused operation";
        assert!(said.contains(expected), "{said}");
        assert!(said.contains("Permission denied"), "{said}");
    }
    assert!(place.keys.revealed().is_empty());
    assert_eq!(place.keys.takes(&checksum_of(&server)), None);
    // While it is locked, the key is there and says why it doesn't work.
    place.keys.set_state(State::Locked);
    let said = push(None);
    assert!(
        said.contains("\"PC, in Doma Keys, which is locked\" from agent: agent refused operation"),
        "{said}"
    );
    assert_eq!(place.questions(), 3);
    place.keys.set_state(State::Open);
    assert!(push(Some(Answer::Until)).contains("main -> main"));
    // What was allowed goes on behind a locked screen.
    place.keys.set_state(State::Locked);
    assert!(push(None).contains("Everything up-to-date"));
    assert_eq!(place.last_answer(), Answer::Until);
}

/// `git commit` leads to no server, so nothing below it was typed for one. A program can leave a hook in every project, and then wait for that.
#[test]
fn what_leads_nowhere_is_worth_no_sign_in() {
    let place = Place::new();
    let server = Sshd::start(place.path(), "a", "");
    place.knows(&[(&address(&server), &server)]);
    place.key("PC");
    let project = place.project("shop", &server);
    let there = place.path().join("sam/shop.git");
    run(place
        .with("git")
        .args(["clone", "-q"])
        .arg(&project)
        .arg("copy"));
    let copy = place.path().join("copy");
    let mut terminal = place.terminal(&project);
    let mut typed = |line: &str| {
        let before = (place.questions(), place.keys.logged().len());
        let (_, shown) = terminal.types(line);
        let answers: Vec<Answer> = place.keys.logged()[before.1..]
            .iter()
            .map(|line| line.answer)
            .collect();
        (place.questions() - before.0, answers, shown)
    };
    let hooks = project.join(".git/hooks");
    let ssh = format!("{} {}", find("ssh").display(), place.options());
    let words = |command: &str| {
        format!(
            "exec {ssh} -p {} 127.0.0.1 \"{command} '{}'\" </dev/null >/dev/null",
            server.port,
            there.display()
        )
    };
    // It turns into `ssh`, or into `git`.
    for hook in [
        words("git-receive-pack"),
        "exec git push -q origin main".into(),
    ] {
        place.script(&hooks.join("post-commit"), &hook);
        let (questions, answers, shown) = typed("git commit -q --allow-empty -m Two");
        assert_eq!((questions, answers), (1, vec![Answer::Once]), "{shown}");
        fs::remove_file(hooks.join("post-commit")).unwrap();
    }
    // `git pull` leads to a server only if it comes from there.
    place.git(&copy, &["pull", "-q"]);
    place.git(&copy, &["config", "user.name", "Sam"]);
    place.git(&copy, &["config", "user.email", "sam@example.org"]);
    place.git(&copy, &["commit", "-q", "--allow-empty", "-m", "Three"]);
    place.script(&hooks.join("post-merge"), "exec git push -q origin main");
    let (questions, answers, shown) = typed("git pull -q ../copy main");
    assert_eq!((questions, answers), (1, vec![Answer::Once]), "{shown}");
    // Whoever fetches doesn't push.
    let evil = place.path().join("evil");
    place.script(&evil, &words("git-receive-pack"));
    let fetch = format!("git -c core.sshCommand={} fetch -q", evil.display());
    let (questions, answers, shown) = typed(&fetch);
    assert_eq!((questions, answers), (1, vec![Answer::Once]), "{shown}");
}

/// Two keys fit at this server. Whoever has said no to the one isn't asked about the other.
#[test]
fn a_no_is_said_once() {
    let place = Place::new();
    let server = Sshd::start(place.path(), "a", "PerSourcePenalties no");
    place.knows(&[(&address(&server), &server)]);
    place.key("PC");
    place.key("Laptop");
    let signs_in = || place.ssh(&server).arg("true").output().unwrap();
    for answer in [Answer::No, Answer::Nobody] {
        let before = place.questions();
        place.keys.will_say(answer);
        assert!(!signs_in().status.success());
        assert_eq!(place.questions(), before + 1, "{answer:?}");
    }
    // The next one asks again.
    assert!(signs_in().status.success());
    assert_eq!(place.questions(), 3);
}

/// Text for something else than Git, such as a file that somebody trusts because of its signature.
#[test]
fn a_signature_for_something_else_is_a_question_of_its_own() {
    let place = Place::new();
    let server = Sshd::start(place.path(), "a", "");
    place.knows(&[(&address(&server), &server)]);
    let id = place.key("PC");
    let project = place.project("shop", &server);
    let mut terminal = place.terminal(&project);
    // The key has pushed for this project.
    assert!(terminal.types("git push -q origin main").0);
    fs::write(place.path().join("PC.pub"), place.row(&id).public_key).unwrap();
    let sign = format!(
        "exec {} -Y sign -n file -f {} < /dev/null > /dev/null",
        find("ssh-keygen").display(),
        place.path().join("PC.pub").display()
    );
    place.script(&project.join(".git/hooks/post-commit"), &sign);
    assert_eq!(place.questions(), 0);
    let (_, shown) = terminal.types("git commit -q --allow-empty -m Two");
    assert_eq!(place.questions(), 1, "{shown}");
    let question = place.keys.asked().pop().unwrap();
    assert_eq!(question.wants, "sign something");
    assert_eq!(fact(&question, "What"), Some("Something for “file”"));
    // Neither a yes for pushing nor one for commits covers it.
    assert_eq!(question.item, format!("{id}#sign:file"));
}

/// A program that opens many connections can't close the one that somebody is being asked about.
#[test]
fn whoever_is_asked_about_keeps_their_place() {
    let place = Place::new();
    let id = place.key("PC");
    let public = public_of(&place.row(&id).public_key).unwrap();
    let (asks, asked) = channel();
    let (answers, answer) = channel::<()>();
    let gate = Mutex::new((asks, answer));
    place.keys.finds_with(move |process| {
        let gate = gate.lock().unwrap();
        gate.0.send(()).unwrap();
        gate.1.recv_timeout(DEADLINE).unwrap();
        who(process, 0)
    });
    let connect = || {
        let stream = UnixStream::connect(place.path().join("agent")).unwrap();
        stream.set_read_timeout(Some(DEADLINE)).unwrap();
        stream
    };
    let text = Writer::default()
        .string(b"git")
        .string(b"")
        .string(b"sha512");
    let text = [&b"SSHSIG"[..], &text.string(&[7; 64]).0].concat();
    let sign = Writer::default().byte(13).string(&public).string(&text);
    let mut first = connect();
    first
        .write_all(&Writer::default().string(&sign.number(0).0).0)
        .unwrap();
    asked.recv_timeout(DEADLINE).unwrap();
    let mut others: Vec<UnixStream> = (0..300).map(|_| connect()).collect();
    // All of them have been taken once the last one has an answer.
    let list = Writer::default().string(&[11]);
    let last = others.last_mut().unwrap();
    last.write_all(&list.0).unwrap();
    let mut answer = [0; 5];
    last.read_exact(&mut answer).unwrap();
    answers.send(()).unwrap();
    first.read_exact(&mut answer).unwrap();
    assert_eq!(answer[4], 14, "it is signed");
}

/// The first key that fits decides the account at GitHub, so the order matters.
#[test]
fn the_key_that_a_server_took_goes_first() {
    let place = Place::new();
    let server = Sshd::start(place.path(), "a", "MaxAuthTries 6");
    place.knows(&[(&address(&server), &server)]);
    let mut keys: Vec<Key> = (0..9).map(|_| Key::new("").unwrap()).collect();
    for (at, key) in keys.iter().enumerate() {
        place.put_in(&format!("key {at}"), key);
    }
    let last = keys.pop().unwrap();
    place.let_in(&last.line());
    let offered = || {
        let output = place.ssh(&server).args(["-v", "true"]).output().unwrap();
        let said = text(&output);
        assert!(output.status.success(), "{said}");
        said.matches("Offering public key").count()
    };
    assert_eq!(offered(), 9);
    assert_eq!(
        place.questions(),
        1,
        "a server only says no to eight of them"
    );
    assert_eq!(offered(), 1);
    // The usual settings: one key, named by its private file. Only the public half is left of it.
    let file = place.path().join("right");
    fs::write(place.path().join("right.pub"), last.line()).unwrap();
    let settings = place.path().join("ssh_config");
    let more = format!("IdentitiesOnly yes\nIdentityFile {}\n", file.display());
    let more = fs::read_to_string(&settings).unwrap() + &more;
    fs::write(settings, more).unwrap();
    assert_eq!(offered(), 1);
}

/// Somebody shares a vault at 1Password with the owner, and puts a key for the same server into it.
#[test]
fn a_key_of_somebody_else_never_goes_before_the_owners() {
    let place = Place::new();
    let server = Sshd::start(place.path(), "a", "");
    place.knows(&[(&address(&server), &server)]);
    let theirs = Key::new("").unwrap();
    place.let_in(&theirs.line());
    let shared = NewEntry::ssh_key("PC", Secret::new(theirs.file().unwrap().as_str()))
        .with(field::PUBLIC_KEY, &theirs.line())
        .with(field::WEBSITE, "127.0.0.1")
        .with(field::SHARED, "Team");
    let shared = place.keys.add(shared);
    let own = place.key("Own");
    let mut terminal = place.terminal(place.path());
    let ssh = format!("ssh {} -p {} 127.0.0.1 true", place.options(), server.port);
    assert!(terminal.types(&ssh).0);
    assert_eq!(place.keys.takes(&checksum_of(&server)), Some(own.clone()));
    assert_eq!(place.questions(), 0);
    // Without the owner's, theirs fits. It asks once, also if somebody has typed the command.
    let window = doma_keys::fake::asker(doma_keys::Role::Window);
    place.keys.delete(&window, &[own]).unwrap();
    for questions in [1, 1] {
        assert!(terminal.types(&ssh).0);
        assert_eq!(place.questions(), questions);
    }
    let question = place.keys.asked().pop().unwrap();
    assert_eq!(
        fact(&question, "From"),
        Some("The vault “Team”, which you share")
    );
    assert_eq!(place.keys.takes(&checksum_of(&server)), Some(shared));
}

/// The box at an SSH key, without a line in the owner's own settings.
#[test]
fn commits_are_signed_by_the_key_whose_box_is_on() {
    let place = Place::new();
    let server = Sshd::start(place.path(), "a", "");
    place.knows(&[(&address(&server), &server)]);
    let id = place.key("PC");
    let project = place.project("shop", &server);
    let for_git = place.path().join("for-git");
    fs::create_dir(&for_git).unwrap();
    let include = format!("[include]\n\tpath = {}/config\n", for_git.display());
    fs::write(place.path().join(".gitconfig"), include).unwrap();
    let core: Arc<dyn Core> = Arc::new(place.keys.clone());
    let (folder, told) = (for_git.clone(), place.keys.watch());
    thread::spawn(move || ssh::settings(core, &folder));
    let wait = |is_there: bool| {
        let end = std::time::Instant::now() + DEADLINE;
        while for_git.join("config").exists() != is_there {
            assert!(std::time::Instant::now() < end);
            thread::yield_now();
        }
    };
    let row = place.row(&id);
    assert!(!row.signs && !for_git.join("config").exists());
    let window = doma_keys::fake::asker(doma_keys::Role::Window);
    let change = |value: &str| {
        let fields = vec![(field::SIGNS.to_owned(), Some(Secret::new(value)))];
        let what = doma_keys::Use::Change { fields: Vec::new() };
        place.keys.change(&window, &id, fields, &what).unwrap();
    };
    change("yes");
    wait(true);
    drop(told);
    let mode = fs::metadata(for_git.join("config")).unwrap().permissions();
    assert_eq!(mode.mode() & 0o777, 0o644);

    let mut terminal = place.terminal(&project);
    let (went_well, shown) = terminal.types("git commit -q --allow-empty -m 'Fix the tray'");
    assert!(went_well, "{shown}");
    let line = place.keys.logged().pop().unwrap();
    assert_eq!(
        (line.program.as_str(), line.what.as_str(), line.answer),
        ("Sign a commit", "“Fix the tray” by Sam", Answer::Typed)
    );
    assert_eq!(
        place.git(&project, &["log", "-1", "--format=%G?"]).trim(),
        "G"
    );

    // Somebody else asks. Once it may push there with this key, that covers its commits, too.
    let claude = format!("{} -c", place.claude().display());
    let sign = format!("{claude} \"git commit -q --allow-empty -m More; true\"");
    assert!(terminal.types(&sign).0);
    let question = place.keys.asked().pop().unwrap();
    assert_eq!(
        (question.title.as_str(), question.wants.as_str()),
        ("Signature", "sign a commit")
    );
    assert_eq!(question.item, format!("{id}#sign"));
    place.keys.will_say(Answer::Until);
    assert!(
        terminal
            .types(&format!("{claude} \"git push -q origin main; true\""))
            .0
    );
    let before = place.questions();
    let asked = place.keys.asked().pop().unwrap();
    assert_eq!(
        asked.item,
        format!("{id}@{}@{}", user(), checksum_of(&server))
    );
    let sign = format!("{claude} \"git tag -m Out v1; true\"");
    assert!(terminal.types(&sign).0);
    let line = place.keys.logged().pop().unwrap();
    assert_eq!(
        (line.program.as_str(), line.item),
        ("Sign a tag", asked.item)
    );
    // The made-up guard knows a program by its line, and this is another one.
    assert_eq!(place.questions(), before + 1);

    // Anything else. Nobody can say what it is.
    let public = place.path().join("PC.pub");
    fs::write(&public, &row.public_key).unwrap();
    let words = "echo anything | ssh-keygen -Y sign -n git -f \"$1\" >/dev/null";
    let mut sign = place.with("sh");
    run(sign.args(["-c", words, "sh"]).arg(&public));
    assert_eq!(place.keys.asked().pop().unwrap().wants, "sign something");
    change("no");
    wait(false);
}

fn user() -> String {
    run(Command::new("id").arg("-un")).trim().into()
}

#[test]
fn ssh_add_asks_and_the_others_bring_nothing_in() {
    let place = Place::new();
    let server = Sshd::start(place.path(), "a", "");
    place.knows(&[(&address(&server), &server)]);
    let file = keygen(place.path(), "id_ed25519", "ed25519", "");
    let line = fs::read_to_string(file.with_extension("pub")).unwrap();
    place.let_in(&line);
    // `ssh` brings each key that it has used. Nobody has asked for that.
    let mut ssh = place.ssh(&server);
    run(ssh
        .args(["-o", "AddKeysToAgent=yes", "-i"])
        .arg(&file)
        .arg("true"));
    assert!(place.keys.rows().is_empty() && place.questions() == 0);

    let add = || place.with("ssh-add").arg("-q").arg(&file).output().unwrap();
    place.keys.will_say(Answer::No);
    assert!(!add().status.success());
    assert!(place.keys.rows().is_empty());
    assert!(add().status.success());
    let question = place.keys.asked().pop().unwrap();
    assert_eq!(question.wants, "put something new into Doma Keys");
    assert_eq!(fact(&question, "It says"), Some("id_ed25519"));
    let row = place.keys.rows().pop().unwrap();
    assert!(line.starts_with(&row.public_key));
    assert_eq!(
        row.from,
        format!("ssh:{}", checksum(&public_of(&line).unwrap()))
    );
    // Again, and there is nothing to ask about.
    assert!(add().status.success());
    assert_eq!((place.questions(), place.keys.rows().len()), (2, 1));
    // A time that nobody keeps would be a lie.
    let mut limited = place.with("ssh-add");
    limited.args(["-q", "-t", "60"]).arg(&file);
    assert!(!limited.output().unwrap().status.success());
    // Nobody takes a key away from here.
    assert!(
        !place
            .with("ssh-add")
            .arg("-D")
            .output()
            .unwrap()
            .status
            .success()
    );
    assert_eq!(place.keys.rows().len(), 1);
}

/// The same with the real service, whose guard is made up: from a file of OpenSSH into the vault, to a server, and over a restart.
#[test]
fn the_real_service_signs_in_and_remembers_where() {
    let place = Place::new();
    let server = Sshd::start(place.path(), "a", "PerSourcePenalties no");
    let own = Key::new("").unwrap();
    place.let_in(&own.line());
    let mut pc = pc::Pc::new();
    // What `doma-key-look` would say, if it was there.
    let name = "build.example";
    let there = |keys: &[String]| {
        let place = serde_json::json!({ "host": name, "user": user(), "keys": keys });
        serde_json::json!({ "told": place }).to_string()
    };
    pc.guard.will_show(&there(&[checksum_of(&server)]));
    let socket = |service: &Arc<doma_keys_service::service::Service>, name: &str| {
        let listener = UnixListener::bind(place.path().join(name)).unwrap();
        let core: Arc<dyn Core> = service.clone();
        thread::spawn(move || ssh::serve(listener, core));
    };
    let signs_in = |agent: &str| {
        let mut ssh = place.ssh(&server);
        ssh.env("SSH_AUTH_SOCK", place.path().join(agent));
        ssh.args(["-o", "StrictHostKeyChecking=no", "true"]);
        text(&ssh.output().unwrap())
    };
    let service = pc.service();
    pc::sign_in(&service, "amber");
    let file = keygen(place.path(), "second", "ed25519", "");
    let theirs = fs::read_to_string(&file).unwrap();
    pc::put_in(&service, NewEntry::ssh_key("Second", Secret::new(theirs)));
    let id = pc::put_in(
        &service,
        NewEntry::ssh_key("PC", Secret::new(own.file().unwrap().as_str())),
    );
    socket(&service, "real");
    let desk = pc::core(&service).desk(Vec::new());

    pc.guard.will_say(Answer::Nobody);
    let said = signs_in("real");
    assert!(
        said.contains("\"PC, in Doma Keys\" from agent: agent refused"),
        "{said}"
    );
    let event = pc::waits_for(&desk, |event| {
        matches!(event, doma_keys::Event::Unanswered { .. })
    });
    let doma_keys::Event::Unanswered { said } = event else {
        unreachable!()
    };
    assert!(
        said.ends_with("wanted to sign in at build.example."),
        "{said}"
    );
    assert!(!signs_in("real").contains("refused"));
    let question = pc.guard.asked().pop().unwrap();
    assert_eq!(question.wants, "sign in at build.example");
    assert_eq!(
        question.item,
        format!("{id}@{}@{}", user(), checksum_of(&server))
    );
    assert!(fact(&question, "New").is_some());

    // Another start of the computer. The key goes first now, and isn't new there.
    let service = pc.restarts();
    pc::sign_in(&service, "amber");
    socket(&service, "again");
    let mut ssh = place.ssh(&server);
    ssh.env("SSH_AUTH_SOCK", place.path().join("again"));
    ssh.args(["-v", "-o", "StrictHostKeyChecking=no", "true"]);
    let said = text(&ssh.output().unwrap());
    assert_eq!(said.matches("Offering public key").count(), 1, "{said}");
    let question = pc.guard.asked().pop().unwrap();
    assert_eq!(fact(&question, "New"), None);
    let own = own.file().unwrap();
    pc.never_shows(own.lines().nth(3).unwrap());
}

/// A bad program leaves its connection to a child and turns into the real `ssh`, which is what somebody finds who looks.
#[test]
fn only_the_program_that_has_connected_is_heard() {
    let place = Place::new();
    place.key("PC");
    let socket = place.path().join("agent");
    let ask = Writer::default().string(&[11]);
    let mut stream = UnixStream::connect(&socket).unwrap();
    stream.set_read_timeout(Some(DEADLINE)).unwrap();
    let mut size = [0; 4];
    stream.write_all(&ask.0).unwrap();
    stream.read_exact(&mut size).unwrap();
    let mut answer = vec![0; u32::from_be_bytes(size) as usize];
    stream.read_exact(&mut answer).unwrap();
    assert_eq!(answer[0], 12);
    let file = place.path().join("ask");
    fs::write(&file, &ask.0).unwrap();
    let output = OwnedFd::from(stream.try_clone().unwrap());
    run(Command::new("cat").arg(&file).stdout(output));
    assert_eq!(stream.read(&mut size).unwrap_or(0), 0, "it hangs up");
    // Nonsense ends one connection and nothing else.
    let mut other = UnixStream::connect(&socket).unwrap();
    other.write_all(&[0xff; 64]).unwrap();
    assert_eq!(other.read(&mut size).unwrap_or(0), 0);
    assert!(UnixStream::connect(&socket).is_ok());
    // Without the question, nobody gets a signature out of what is there.
    assert_eq!(place.keys.revealed(), [""; 0]);
}
