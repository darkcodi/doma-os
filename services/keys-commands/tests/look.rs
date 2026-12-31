//! What `doma-key-look` prints about a real `git push`, and that nobody waits for it longer than for a window.

#[path = "../../../crates/key-programs/tests/common/mod.rs"]
mod common;

use common::{command, find, run};
use doma_key_programs::look::Look;
use doma_who::Reader;
use std::fs;
use std::net::{TcpListener, TcpStream};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

const DEADLINE: Duration = Duration::from_secs(60);

/// A push that has reached a server which says nothing.
struct Push {
    git: Child,
    ssh: i32,
    _server: (TcpListener, TcpStream),
}

impl Drop for Push {
    fn drop(&mut self) {
        let ssh = rustix::process::Pid::from_raw(self.ssh).unwrap();
        let _ = rustix::process::kill_process(ssh, rustix::process::Signal::TERM);
        let _ = self.git.kill();
        let _ = self.git.wait();
    }
}

fn push(home: &Path) -> Push {
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = server.local_addr().unwrap().port();
    let known = home.join("known");
    let key = "AAAAC3NzaC1lZDI1NTE5AAAAIOMqqnkVzrm0SdG6UOoqKLsabgH5C9okWi0dh2l9GKJl";
    fs::write(
        &known,
        format!("[build.example]:{port} ssh-ed25519 {key}\n@revoked [build.example]:{port} ssh-ed25519 {key}\n"),
    )
    .unwrap();
    let settings = home.join("ssh_config");
    let text = format!(
        "Host build\n  HostName 127.0.0.1\n  HostKeyAlias [build.example]:{port}\n  Port {port}\n  User sam\n\
         Host *\n  UserKnownHostsFile {}\n  GlobalKnownHostsFile /dev/null\n",
        known.display()
    );
    fs::write(&settings, text).unwrap();
    let shop = home.join("shop");
    let git = |words: &[&str]| {
        run(command(home, "git")
            .args(["-C", shop.to_str().unwrap()])
            .args(words))
    };
    fs::create_dir(&shop).unwrap();
    git(&["init", "-q", "-b", "main"]);
    let ssh = format!("ssh -F '{}'", settings.display());
    for (name, value) in [
        ("user.name", "Sam"),
        ("user.email", "sam@example.org"),
        ("core.sshCommand", &ssh),
        ("remote.origin.url", "build:sam/shop.git"),
        ("alias.up", "push --force-with-lease"),
        // Nothing of the project runs.
        ("core.fsmonitor", "touch ran"),
    ] {
        git(&["config", name, value]);
    }
    for title in ["One", "Two"] {
        git(&[
            "-c",
            "core.fsmonitor=false",
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            title,
        ]);
    }
    let mut push = command(home, "git");
    push.current_dir(&shop).args(["up", "origin", "main:next"]);
    let git = push
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    // It has connected, so it is `ssh` by now, and waits for the server.
    let (connection, _) = server.accept().unwrap();
    let reader = Reader::default();
    // For a name of the owner's own, Git starts itself once more.
    let mut ssh = git.id() as i32;
    while let Some(child) = reader.children(ssh).first() {
        ssh = *child;
    }
    Push {
        git,
        ssh,
        _server: (server, connection),
    }
}

fn look(pid: i32, path: Option<&Path>) -> (Look, Duration) {
    let begin = Instant::now();
    let mut look = Command::new(env!("CARGO_BIN_EXE_doma-key-look"));
    if let Some(path) = path {
        let rest = std::env::var("PATH").unwrap();
        look.env("PATH", format!("{}:{rest}", path.display()));
    }
    let said = run(look.arg(pid.to_string()));
    assert_eq!(said.lines().count(), 1, "{said}");
    (Look::read(&said), begin.elapsed())
}

#[test]
fn a_push_is_taken_apart_with_the_settings_of_the_project() {
    let home = tempfile::tempdir().unwrap();
    let push = push(home.path());
    let (found, _) = look(push.ssh, None);
    let told = found.told.unwrap();
    assert!(told.host.starts_with("[build.example]:"), "{told:?}");
    assert_eq!(told.user, "sam");
    assert_eq!(
        told.keys,
        ["SHA256:+DiY3wvvV6TuJJhbpZisF/zLDA0zPMSvHdkr4UvCOqU"],
        "a revoked line counts for nothing"
    );
    assert_eq!(found.meant, [told]);
    let said = found.push.unwrap();
    assert_eq!((said.to, said.commits), (vec!["next".to_owned()], Some(2)));
    assert!(said.is_forced, "`git up` is `push --force-with-lease`");
    assert!(!home.path().join("shop/ran").exists());
    // Another program, and none at all.
    let me = std::process::id() as i32;
    assert_eq!(look(me, None).0, Look::default());
    assert_eq!(look(i32::MAX, None).0, Look::default());
}

/// A repository can have millions of commits, and somebody waits for the window.
#[test]
fn it_never_takes_long_and_leaves_nothing_behind() {
    let home = tempfile::tempdir().unwrap();
    let push = push(home.path());
    let tools = home.path().join("tools");
    fs::create_dir(&tools).unwrap();
    let slow = tools.join("git");
    let number = home.path().join("number");
    let text = format!(
        "#!/bin/sh\necho $$ > '{}'\nexec {} -f /dev/null\n",
        number.display(),
        find("tail").display()
    );
    fs::write(&slow, text).unwrap();
    fs::set_permissions(&slow, fs::Permissions::from_mode(0o755)).unwrap();
    let (found, took) = look(push.ssh, Some(&tools));
    assert!(took < Duration::from_secs(10), "{took:?}");
    assert!(found.told.is_some() && found.push.is_none());
    let number = fs::read_to_string(number).unwrap();
    let running = PathBuf::from(format!("/proc/{}/cmdline", number.trim()));
    let end = Instant::now() + DEADLINE;
    while fs::read(&running).is_ok_and(|words| !words.is_empty()) {
        assert!(Instant::now() < end, "it still runs");
        std::thread::yield_now();
    }
}
