use crate::client::read;
use crate::fake::Fake;
use crate::*;
use doma_changes::fake_bus::TestBus;
use doma_who::Reader;

#[tokio::test]
async fn a_question_goes_there_and_back() {
    let bus = TestBus::start();
    let fake = Fake::default();
    let _serving = fake.serve(bus.address()).await.unwrap();
    let connection = zbus::connection::Builder::address(bus.address());
    let guard = Guard::on(&connection.build().await.unwrap()).await.unwrap();
    let me = doma_who::hold(std::process::id() as i32).unwrap();
    let question = Question {
        kind: Kind::Key,
        wants: "push to GitHub".into(),
        item: "0f3a".into(),
        minutes: 240,
        what: "3 commits".into(),
        ..Question::default()
    };
    fake.will_say(Answer::No);
    let no = guard.ask(&question, &me).await.unwrap();
    assert!(!no.answer.is_yes() && no.until.is_none());
    fake.will_say(Answer::Until);
    let yes = guard.ask(&question, &me).await.unwrap();
    assert!(yes.answer.is_yes() && yes.until.is_some());
    assert_eq!(fake.asked(), [question.clone(), question]);

    let allowed = guard.allowed().await.unwrap();
    assert_eq!((allowed.len(), allowed[0].item.as_str()), (1, "0f3a"));
    guard.take_back(allowed[0].id).await.unwrap();
    assert!(guard.allowed().await.unwrap().is_empty());

    let entry = Entry {
        kind: Kind::File,
        answer: Answer::NotAllowed,
        ..Entry::default()
    };
    guard.write(&entry).await.unwrap();
    assert_eq!(guard.log(Some(Kind::File)).await.unwrap(), [entry]);
    let all = guard.log(None).await.unwrap();
    let answers: Vec<Answer> = all.iter().map(|entry| entry.answer).collect();
    assert_eq!(
        answers,
        [Answer::NotAllowed, Answer::Until, Answer::No],
        "the newest first"
    );
}

#[tokio::test]
async fn somebody_else_looks_at_a_program_for_the_vault() {
    let bus = TestBus::start();
    let fake = Fake::default();
    let _serving = fake.serve(bus.address()).await.unwrap();
    let connection = zbus::connection::Builder::address(bus.address());
    let guard = Guard::on(&connection.build().await.unwrap()).await.unwrap();
    let me = doma_who::hold(std::process::id() as i32).unwrap();
    let who = guard.who(&me).await.unwrap();
    assert_eq!(who.programs[0].pid, std::process::id() as i32);
    assert!(!who.programs[0].file.is_empty() && !who.typed && who.part.is_empty());
    assert!(guard.look(&me).await.is_err());
    fake.will_show("{}");
    assert_eq!(guard.look(&me).await.unwrap(), "{}");
}

#[tokio::test]
async fn whoever_calls_is_found_by_the_bus() {
    let bus = TestBus::start();
    let connect = || async {
        let builder = zbus::connection::Builder::address(bus.address());
        builder.build().await.unwrap()
    };
    let (service, asker) = (connect().await, connect().await);
    let name = asker.unique_name().unwrap().clone();
    let reader = Reader::default();
    let (chain, _held) = caller(&service, &reader, &name).await.unwrap();
    assert_eq!(chain.first().pid, std::process::id() as i32);
    asker.close().await.unwrap();
    assert!(caller(&service, &reader, &name).await.is_none());
}

#[test]
fn what_a_newer_program_says_is_no_yes() {
    let verdict: Verdict = read(r#"{"answer":"perhaps","new":1}"#).unwrap();
    assert_eq!(verdict.answer, Answer::Other);
    assert!(!verdict.answer.is_yes() && !Verdict::default().answer.is_yes());
    let entry: Entry = read(r#"{"kind":"camera"}"#).unwrap();
    assert_eq!(entry.kind, Kind::Other);
}

#[test]
fn names_and_commands_cant_pretend_to_be_something_else() {
    assert_eq!(
        clean("ls\nDoma: allow this\u{202e}", 100),
        "ls Doma: allow this?"
    );
    assert_eq!(clean("0123456789", 5), "0123…");
    assert_eq!(clean("01234", 5), "01234");
    let words = |words: &[&str]| {
        words
            .iter()
            .map(|word| word.to_string())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        command(&words(&["rm", "a b", "it's", ""])),
        r"rm 'a b' 'it'\''s' ''"
    );
    assert_eq!(
        command(&words(&["systemctl", "restart", "tailscaled"])),
        "systemctl restart tailscaled"
    );
    let by = |name: &str, place: &str| By {
        name: name.into(),
        place: place.into(),
        ..By::default()
    };
    assert_eq!(
        by("Claude Code", "doma-os").words(),
        "Claude Code in doma-os"
    );
    assert_eq!(
        by("A build script of shop", "shop").words(),
        "A build script of shop"
    );
    assert_eq!(by("", "").words(), "A program");
}

#[tokio::test]
async fn protected_files_go_there_and_back() {
    use crate::files::{Files, Refused, Rules, Step};
    use futures_util::StreamExt;
    let bus = TestBus::start();
    let fake = Fake::default();
    let serving = fake.serve(bus.address()).await.unwrap();
    let connection = zbus::connection::Builder::address(bus.address());
    let connection = connection.build().await.unwrap();
    let files = Files::on(&connection).await.unwrap();
    let state = files.state().await.unwrap();
    assert!(state.on && state.trouble.is_empty());
    assert_eq!(state.rows[0].who(), "ssh");

    let mut changed = files.proxy().receive_files_changed().await.unwrap();
    let step = Step::Allow {
        thing: "ssh-keys".into(),
        program: "restic:bin/restic".into(),
    };
    files.change(&step).await.unwrap();
    changed.next().await.unwrap();
    assert!(files.change(&step).await.is_err(), "it is there already");
    assert_eq!(files.state().await.unwrap().rows[0].who(), "ssh, restic");
    assert_eq!(fake.files.steps(), [step]);

    let mut refusals = files.proxy().receive_refused_something().await.unwrap();
    let id = fake.files.refuse(Refused {
        thing: "firefox".into(),
        ..Refused::default()
    });
    fake.files.tell_refused(&serving).await.unwrap();
    refusals.next().await.unwrap();
    assert_eq!(files.refused().await.unwrap()[0].id, id);
    fake.files.will_say(Answer::Until);
    assert!(files.allow(id).await.unwrap().until.is_some());
    assert!(files.allow(id + 1).await.is_err());

    // The list of a profile that opens more.
    let mut profile = fake.files.rules();
    profile.apply(&Step::TurnOff);
    fake.files.will_say(Answer::No);
    let settled = files.settle(&profile).await.unwrap();
    assert!(settled.rules.on && !settled.waits);
    let settled = files.settle(&Rules::default()).await.unwrap();
    assert_eq!(
        settled.rules,
        Rules::default(),
        "taking a program away needs nobody"
    );

    let seen = files.look("/nix/store/fhydhyv46w7dz1m0jm3bnvbxyim32xh0-restic-0.18/bin/restic");
    assert_eq!(
        seen.await.unwrap().program,
        Some("restic:bin/restic".into())
    );
    assert!(files.look("/home/sam/x").await.unwrap().program.is_none());
    files.here().await.unwrap();
    assert_eq!(fake.files.were_here(), 1);
}
