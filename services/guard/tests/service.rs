//! The real service on a bus of its own, with a stand-in for the window. Nobody is root here, so whoever runs the tests may ask.
//! `crates/small-vm` has the real `sudo`, and `vm-guard` the real window.

use doma_guard::root::{Request, ask};
use doma_guard::{Answer, Entry, Guard, Kind, Question, Verdict};
use rustix::process::{Pid, Signal, kill_process};
use std::fs;
use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::Duration;

#[path = "../../../crates/fakes/tests/common/ends.rs"]
mod ends;
use ends::{Bus, Gate, Temporary};

/// Nothing here takes this long. It only ends a test that hangs.
const DEADLINE: Duration = Duration::from_secs(60);

/// Says what it was asked, waits, and gives the answer that the test wants.
const WINDOW: &str = r#"#!/bin/sh
here=${0%/*}
{ echo "$1"; cat; } > "$here/new" && mv "$here/new" "$here/asked"
read -r answer < "$here/window" || exit 1
echo "{\"answer\":\"$answer\"}"
"#;

struct Computer {
    folder: Temporary,
    service: Child,
    window: Gate,
    guard: Guard,
    _bus: Bus,
}

impl Drop for Computer {
    fn drop(&mut self) {
        let _ = self.service.kill();
        let _ = self.service.wait();
    }
}

impl Computer {
    async fn new(more: &[&str]) -> Computer {
        let folder = Temporary::new();
        let root = folder.path();
        let config = format!(
            r#"<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <type>session</type>
  <listen>unix:path={}/bus</listen>
  <auth>EXTERNAL</auth>
  <policy context="default">
    <allow send_destination="*" eavesdrop="true"/>
    <allow eavesdrop="true"/>
    <allow own="*"/>
  </policy>
</busconfig>"#,
            root.display()
        );
        fs::write(root.join("bus.conf"), config).unwrap();
        fs::write(root.join("question"), WINDOW).unwrap();
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(root.join("question"), fs::Permissions::from_mode(0o755)).unwrap();
        let window = Gate::at(root.join("window"));
        let bus = Bus::start(&root.join("bus.conf"), |_| {});
        let builder = zbus::connection::Builder::address(bus.address.as_str());
        let connection = builder.build().await.unwrap();
        let known = zbus::fdo::DBusProxy::new(&connection).await.unwrap();
        let name = doma_bus::GUARD.bus;
        let mut came = known
            .receive_name_owner_changed_with_args(&[(0, name)])
            .await
            .unwrap();
        let service = Command::new(env!("CARGO_BIN_EXE_doma-guard-service"))
            .args(["--for-myself", "--bus", &bus.address])
            .arg("--socket")
            .arg(root.join("root.sock"))
            .arg("--state")
            .arg(root)
            .arg("--window")
            .arg(root.join("question"))
            .args(more)
            .spawn()
            .unwrap();
        soon("the service", futures_util::StreamExt::next(&mut came)).await;
        Computer {
            folder,
            service,
            window,
            guard: Guard::on(&connection).await.unwrap(),
            _bus: bus,
        }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.folder.path().join(name)
    }

    /// A program that wants to be root, as a process of its own.
    fn wants_root(&self, words: &[&str]) -> Asking {
        let mut program = Command::new(std::env::current_exe().unwrap());
        program
            .args(["--exact", "acts", "--nocapture"])
            .env("DOMA_TEST_SOCKET", self.path("root.sock"))
            .env("DOMA_TEST_WORDS", words.join(" "))
            .stdout(Stdio::piped());
        Asking(program.spawn().unwrap())
    }

    /// Waits for the window, and returns its kind and the question.
    async fn shows(&self) -> (String, serde_json::Value) {
        soon("the window", self.window.reached()).await;
        let text = fs::read_to_string(self.path("asked")).unwrap();
        let (kind, question) = text.split_once('\n').unwrap();
        (kind.into(), serde_json::from_str(question).unwrap())
    }

    fn clicks(&self, answer: &str) {
        fs::write(self.path("window"), format!("{answer}\n")).unwrap();
    }

    async fn log(&self) -> Vec<Entry> {
        self.guard.log(None).await.unwrap()
    }
}

async fn soon<T>(what: &str, wait: impl Future<Output = T>) -> T {
    let done = tokio::time::timeout(DEADLINE, wait).await;
    done.unwrap_or_else(|_| panic!("never happened: {what}"))
}

struct Asking(Child);

impl Asking {
    /// What it was told, or what went wrong.
    async fn answer(mut self) -> Result<Verdict, String> {
        let said = self.0.stdout.take().unwrap();
        let read = tokio::task::spawn_blocking(move || {
            let mut lines = BufReader::new(said).lines().map(Result::unwrap);
            lines.find_map(|line| Some(line.split_once("verdict ")?.1.to_owned()))
        });
        let line = soon("an answer", read).await.unwrap().unwrap();
        let _ = self.0.wait();
        serde_json::from_str(&line).map_err(|_| line)
    }

    fn kill(&mut self) {
        self.0.kill().unwrap();
        self.0.wait().unwrap();
    }
}

/// Not a test, but what another process does: the hook of `sudo`.
#[test]
fn acts() {
    let Some(socket) = std::env::var_os("DOMA_TEST_SOCKET") else {
        return;
    };
    let words = std::env::var("DOMA_TEST_WORDS").unwrap();
    let words: Vec<String> = words.split(' ').map(String::from).collect();
    let request = Request {
        file: format!("/run/current-system/sw/bin/{}", words[0]),
        words,
        folder: "/".into(),
        ..Request::default()
    };
    match ask(socket.as_ref(), &request, Duration::from_secs(20), || {}) {
        Ok(verdict) => println!("\nverdict {}", serde_json::to_string(&verdict).unwrap()),
        Err(trouble) => println!("\nverdict trouble: {trouble}"),
    }
}

#[tokio::test]
async fn a_program_gets_root_after_a_click() {
    let computer = Computer::new(&[]).await;
    for (click, answer) in [("once", Answer::Once), ("no", Answer::No)] {
        let asking = computer.wants_root(&["systemctl", "restart", "tailscaled"]);
        let (kind, shown) = computer.shows().await;
        assert_eq!(kind, "root");
        assert_eq!(shown["question"]["command"], "systemctl restart tailscaled");
        assert_ne!(shown["by"]["name"], "");
        computer.clicks(click);
        assert_eq!(asking.answer().await.unwrap().answer, answer);
    }
    let log = computer.log().await;
    let lines: Vec<_> = log
        .iter()
        .map(|line| (&*line.program, &*line.what, line.answer))
        .collect();
    let what = ("systemctl", "restart tailscaled");
    assert_eq!(
        lines,
        [(what.0, what.1, Answer::No), (what.0, what.1, Answer::Once)]
    );
}

#[tokio::test]
async fn a_permission_lasts_until_somebody_takes_it_back() {
    let computer = Computer::new(&[]).await;
    let asking = computer.wants_root(&["id"]);
    computer.shows().await;
    computer.clicks("until");
    let verdict = asking.answer().await.unwrap();
    assert!(verdict.answer == Answer::Until && verdict.until.is_some());
    // No window for the next one, or this would never end.
    let next = computer.wants_root(&["id"]).answer().await.unwrap();
    assert_eq!(next, verdict);

    let allowed = computer.guard.allowed().await.unwrap();
    assert_eq!((allowed.len(), allowed[0].kind), (1, Kind::Root));
    let mut news = computer
        .guard
        .proxy()
        .receive_guard_changed()
        .await
        .unwrap();
    computer.guard.take_back(allowed[0].id).await.unwrap();
    soon("news", futures_util::StreamExt::next(&mut news)).await;
    assert!(computer.guard.allowed().await.unwrap().is_empty());
    let asking = computer.wants_root(&["id"]);
    computer.shows().await;
    computer.clicks("no");
    assert_eq!(asking.answer().await.unwrap().answer, Answer::No);
}

#[tokio::test]
async fn whoever_goes_takes_the_window_along() {
    let computer = Computer::new(&[]).await;
    let mut asking = computer.wants_root(&["id"]);
    computer.shows().await;
    asking.kill();
    soon("the end of the window", computer.window.left()).await;
    // The next one has its turn.
    let asking = computer.wants_root(&["uname"]);
    assert_eq!(computer.shows().await.1["question"]["command"], "uname");
    computer.clicks("once");
    assert_eq!(asking.answer().await.unwrap().answer, Answer::Once);
}

#[tokio::test]
async fn a_question_that_nobody_answers_is_a_no() {
    let computer = Computer::new(&["--patience", "1"]).await;
    let answer = computer.wants_root(&["id"]).answer().await.unwrap();
    assert_eq!(answer.answer, Answer::Nobody);
    assert_eq!(computer.log().await[0].answer, Answer::Nobody);
}

#[tokio::test]
async fn whoever_hears_no_three_times_isnt_asked_about_for_a_while() {
    let computer = Computer::new(&[]).await;
    for _ in 0..3 {
        let asking = computer.wants_root(&["id"]);
        computer.shows().await;
        computer.clicks("no");
        assert_eq!(asking.answer().await.unwrap().answer, Answer::No);
    }
    let answer = computer.wants_root(&["id"]).answer().await.unwrap();
    assert_eq!(answer.answer, Answer::NotAllowed);
}

#[tokio::test]
async fn a_key_is_asked_about_over_the_bus() {
    let computer = Computer::new(&[]).await;
    let question = Question {
        kind: Kind::Key,
        title: "Key for GitHub".into(),
        wants: "push to GitHub".into(),
        item: "0f3a".into(),
        minutes: 240,
        what: "3 commits".into(),
        ..Question::default()
    };
    let me = doma_who::hold(std::process::id() as i32).unwrap();
    let asks = |question: Question| {
        let (guard, me) = (computer.guard.clone(), me.try_clone().unwrap());
        tokio::spawn(async move { guard.ask(&question, &me).await.unwrap().answer })
    };
    let answer = asks(question.clone());
    let (kind, shown) = computer.shows().await;
    assert_eq!(
        (&*kind, &shown["question"]["wants"]),
        ("key", &"push to GitHub".into())
    );
    computer.clicks("until");
    assert_eq!(answer.await.unwrap(), Answer::Until);
    assert_eq!(asks(question.clone()).await.unwrap(), Answer::Until);
    // It was only for that key, and not for root.
    let other = Question {
        item: "77".into(),
        ..question
    };
    let answer = asks(other);
    computer.shows().await;
    computer.clicks("no");
    assert_eq!(answer.await.unwrap(), Answer::No);
    let root = computer.wants_root(&["id"]);
    computer.shows().await;
    computer.clicks("no");
    assert_eq!(root.answer().await.unwrap().answer, Answer::No);
}

#[tokio::test]
async fn nonsense_is_refused_and_ends_nothing() {
    use std::io::Write;
    let computer = Computer::new(&[]).await;
    for nonsense in ["\n", "{\n", "[1,2]\n"] {
        let mut stream =
            std::os::unix::net::UnixStream::connect(computer.path("root.sock")).unwrap();
        stream.write_all(nonsense.as_bytes()).unwrap();
        let mut line = String::new();
        BufReader::new(stream).read_line(&mut line).unwrap();
        assert_eq!(line, "", "no answer is no yes");
    }
    let proxy = computer.guard.proxy();
    assert!(proxy.write("{").await.is_err());
    assert_eq!(proxy.log("from a newer program").await.unwrap(), "[]");
    assert!(proxy.write(&"x".repeat(1 << 20)).await.is_err());
    assert!(computer.log().await.is_empty());
}

/// A window that ends by itself has answered nothing.
#[tokio::test]
async fn a_window_that_breaks_is_a_no() {
    let computer = Computer::new(&[]).await;
    let asking = computer.wants_root(&["id"]);
    computer.shows().await;
    computer.clicks("");
    let answer = asking.answer().await.unwrap().answer;
    assert!(!answer.is_yes(), "{answer:?}");
    fs::remove_file(computer.path("question")).unwrap();
    let answer = computer.wants_root(&["id"]).answer().await.unwrap().answer;
    assert_eq!(answer, Answer::Nobody);
    let _ = kill_process(Pid::from_child(&computer.service), Signal::TERM);
}
