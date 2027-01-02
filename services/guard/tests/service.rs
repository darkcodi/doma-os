//! What the guard does with questions, with a stand-in for the window.

mod common;

use common::{Computer, soon};
use doma_guard::root::{Request, ask};
use doma_guard::{Answer, Kind, Launch, Question};
use std::fs;
use std::io::{BufRead, BufReader};
use std::time::Duration;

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
    match ask(socket.as_ref(), &request, Duration::from_secs(20), |_| {}) {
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
async fn a_key_question_cannot_name_a_launch_for_an_unmanaged_process() {
    let computer = Computer::new(&[]).await;
    let me = doma_who::hold(std::process::id() as i32).unwrap();
    assert_eq!(
        computer.guard.who(&me).await.unwrap().launch,
        Some(Launch::Outside)
    );
    let question = Question {
        kind: Kind::Key,
        launch: Some(Launch::Managed {
            user: rustix::process::getuid().as_raw(),
            app: "shop".into(),
            group: 123,
        }),
        minutes: 240,
        always: true,
        ..Question::default()
    };
    assert!(
        !computer
            .guard
            .ask(&question, &me)
            .await
            .unwrap()
            .answer
            .is_yes()
    );
    assert!(computer.log().await.is_empty());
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
    let quiet_one = Question {
        quiet: true,
        ..question.clone()
    };
    assert_eq!(asks(quiet_one).await.unwrap(), Answer::Until);
    // `gh run watch` asks every three seconds, and the log would soon have nothing else in it.
    let again = |item: &str| Question {
        again: true,
        item: item.into(),
        ..question.clone()
    };
    let lines = computer.log().await.len();
    assert_eq!(asks(again("0f3a")).await.unwrap(), Answer::Until);
    assert_eq!(computer.log().await.len(), lines);
    let answer = asks(again("99"));
    computer.shows().await;
    computer.clicks("until");
    assert_eq!(answer.await.unwrap(), Answer::Until);
    assert_eq!(computer.log().await.len(), lines + 1, "a new yes is there");
    // It was only for that key, and not for root.
    let other = Question {
        item: "77".into(),
        ..question
    };
    // While the screen is locked, nobody is asked, and only what is allowed counts.
    let quiet = |question: &Question| Question {
        quiet: true,
        ..question.clone()
    };
    assert_eq!(asks(quiet(&other)).await.unwrap(), Answer::NotAllowed);
    let answer = asks(other);
    computer.shows().await;
    computer.clicks("no");
    assert_eq!(answer.await.unwrap(), Answer::No);
    let root = computer.wants_root(&["id"]);
    computer.shows().await;
    computer.clicks("no");
    assert_eq!(root.answer().await.unwrap().answer, Answer::No);
}

/// Three pushes of one agent at the same moment, and then of three.
#[tokio::test]
async fn questions_that_come_together_wait_for_each_other() {
    let computer = Computer::new(&[]).await;
    let me = doma_who::hold(std::process::id() as i32).unwrap();
    let asks = |item: &str| {
        let question = Question {
            kind: Kind::Key,
            item: item.into(),
            minutes: 240,
            seconds: 100,
            ..Question::default()
        };
        let (guard, me) = (computer.guard.clone(), me.try_clone().unwrap());
        tokio::spawn(async move { guard.ask(&question, &me).await.unwrap().answer })
    };
    let pushes = [asks("git@a"), asks("git@a"), asks("git@a")];
    computer.shows().await;
    // One yes is for all of them. A second window would wait for ever here.
    computer.clicks("until");
    for push in pushes {
        assert_eq!(soon("an answer", push).await.unwrap(), Answer::Until);
    }
    assert_eq!(computer.log().await.len(), 3);

    let others = [asks("git@b"), asks("git@c"), asks("git@d")];
    let mut waiting = Vec::new();
    // The first that has come is the first that is asked about.
    for other in others {
        let (_, shown) = computer.shows().await;
        waiting.push(shown["waiting"].as_u64().unwrap());
        // The bus keeps the order, so all of them are there once this has an answer.
        computer.log().await;
        computer.clicks("once");
        assert_eq!(soon("an answer", other).await.unwrap(), Answer::Once);
    }
    // How many had come by the time of the first window, nobody can say.
    assert!(waiting[0] <= 2, "{waiting:?}");
    assert_eq!(waiting[1..], [1, 0]);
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
}

/// Only a click in the window of the guard makes an **Always**, and only for a program that the guard has recognized. This test is none.
#[tokio::test]
async fn nobody_gets_something_always_over_the_bus() {
    let mut computer = Computer::new(&[]).await;
    let me = doma_who::hold(std::process::id() as i32).unwrap();
    let question = Question {
        kind: Kind::Key,
        item: "0123@git@SHA256:github".into(),
        wants: "push to GitHub".into(),
        covers: "everything".into(),
        minutes: 240,
        always: true,
        ..Question::default()
    };
    let asking = computer.guard.ask(&question, &me);
    let clicking = async {
        let (_, shown) = computer.shows().await;
        assert_eq!(shown["always"], false);
        // As if the window lied.
        computer.clicks("always");
    };
    let (verdict, ()) = futures_util::future::join(asking, clicking).await;
    assert_eq!(verdict.unwrap().answer, Answer::Nobody);
    let line = doma_guard::Entry {
        kind: Kind::Key,
        item: question.item.clone(),
        answer: Answer::Always,
        ..Default::default()
    };
    computer.guard.write(&line).await.unwrap();
    assert!(computer.guard.allowed().await.unwrap().is_empty());
    assert!(!computer.path("always.json").exists());

    // One that was there before, for the list and for whoever takes it back.
    let given = serde_json::json!({ "last": 1_099_511_627_777_u64, "list": [{
        "id": 1_099_511_627_777_u64, "item": question.item, "program": "claude-code:bin/claude", "name": "Claude Code",
        "wants": "push", "at": "GitHub", "since": "2027-01-01T10:00:00Z", "private": false,
    }]});
    fs::write(computer.path("always.json"), given.to_string()).unwrap();
    for is_there in [true, false] {
        computer
            .service
            .take()
            .map(|mut service| (service.kill(), service.wait()));
        computer.start(&[]).await;
        let allowed = computer.guard.allowed().await.unwrap();
        assert_eq!(allowed.len(), usize::from(is_there));
        // An older Doma Keys asks only for this, and would show a wrong time.
        assert_eq!(computer.guard.proxy().allowed().await.unwrap(), "[]");
        for grant in allowed {
            assert!(grant.always);
            computer.guard.take_back(grant.id).await.unwrap();
            assert!(computer.guard.allowed().await.unwrap().is_empty());
        }
    }
}
