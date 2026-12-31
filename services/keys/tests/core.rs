//! What the service does with entries, for the window, for programs, and for somebody who lies.

mod common;
use common::*;
use doma_guard::Answer;
use doma_key_programs::keys::Key;
use doma_keys::fake::chain;
use doma_keys::*;
use doma_keys_service::{door_of_owner, gate};
use std::io::{Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::sync::Arc;

fn signed_in() -> (Pc, Arc<doma_keys_service::service::Service>) {
    let computer = Pc::new();
    let service = computer.service();
    assert_eq!(sign_in(&service, "amber"), State::Open);
    (computer, service)
}

fn give(title: &str, wants: Wants) -> Request {
    Request::Give {
        find: Find::Title(title.into()),
        fields: Vec::new(),
        wants,
    }
}

fn keep(entry: NewEntry, replaces: bool) -> Request {
    Request::Keep { entry, replaces }
}

#[test]
fn an_ssh_key_is_known_by_itself_and_never_leaves() {
    let (computer, service) = signed_in();
    let key = Key::new("sam@pc").unwrap();
    let file = key.file().unwrap();
    let secret = file.lines().nth(2).unwrap().to_owned();
    // Whoever brings it could say that it belongs to another public half.
    let new = |title: &str| {
        NewEntry::ssh_key(title, Secret::new(file.as_str()))
            .with(field::PUBLIC_KEY, "ssh-ed25519 AAAAwrong")
    };
    let Ok(Reply::Kept(kept)) = ask(&service, Role::Window, keep(new("PC"), false)) else {
        panic!("it wasn't kept");
    };
    assert!(kept.is_new);
    assert_eq!(kept.public.as_deref(), Some(key.line().as_str()));
    // The same one again is the same entry, whatever it is called.
    let Ok(Reply::Kept(again)) = ask(&service, Role::Finder, keep(new("other"), false)) else {
        panic!("it wasn't kept");
    };
    assert_eq!((again.is_new, &again.id), (false, &kept.id));
    let row = core(&service).details(&kept.id).unwrap().row;
    assert_eq!(row.title, "PC");
    assert_eq!(row.from, key.origin());

    for wants in [
        Wants::Print,
        Wants::Start {
            command: "sh".into(),
        },
    ] {
        let refused = ask(&service, Role::Program, give("PC", wants));
        assert_eq!(refused, Err(Refusal::NotForYou));
    }
    let nonsense = NewEntry::ssh_key("broken", Secret::new("-----BEGIN"));
    let refused = ask(&service, Role::Window, keep(nonsense, false));
    assert!(matches!(refused, Err(Refusal::Other(_))), "{refused:?}");
    computer.never_shows(&secret);

    let make = Request::MakeSshKey {
        title: "Laptop".into(),
    };
    let Ok(Reply::Kept(made)) = ask(&service, Role::Window, make) else {
        panic!("none was made");
    };
    assert!(made.public.unwrap().starts_with("ssh-ed25519 AAAA"));
    // Behind a locked screen, the names and the public halves stay, also after an update of the service.
    service.lock();
    let service = computer.service();
    let rows = core(&service).rows();
    assert_eq!(rows.len(), 2);
    assert!(
        rows.iter()
            .all(|row| row.public_key.starts_with("ssh-ed25519 "))
    );
    let sign = Use::Sign {
        what: "commit".into(),
        title: "Fix".into(),
        author: "Sam".into(),
        server: None,
    };
    // What the owner types says it in the terminal. For everybody else, a balloon tells the owner later.
    let desk = core(&service).desk(Vec::new());
    let typed = Asker {
        process: who(Role::Program).process,
        ..chain(&[("ssh-keygen", false), ("git", true), ("bash", false)])
    };
    for by in [&typed, &who(Role::Program)] {
        let used = core(&service).use_it(by, &kept.id, &sign, &[field::PRIVATE_KEY]);
        assert_eq!(used, Err(Refusal::Locked));
        let line = computer.guard.logged().pop().unwrap();
        assert_eq!(
            (line.program.as_str(), line.answer),
            ("Sign a commit", Answer::NotAllowed)
        );
    }
    let told = waits_for(&desk, |event| matches!(event, Event::Unanswered { .. }));
    let said = "Claude Code in shop wanted to sign a commit.".to_owned();
    assert_eq!(told, Event::Unanswered { said });
    // The log knows its name also now.
    let forwarded = Use::Forwarded {
        server: String::new(),
        user: String::new(),
        from: "10.0.0.4".into(),
    };
    core(&service).refuse(&who(Role::Program), &kept.id, &forwarded);
    let line = computer.guard.logged().pop().unwrap();
    assert_eq!((line.used.as_str(), line.private), ("PC", false));
}

/// The token of `gh` isn't even found then, and the owner still hears of it.
#[test]
fn what_gh_wanted_behind_a_locked_screen_is_told_later() {
    let (computer, service) = signed_in();
    put_in(&service, token("gh", github::TOKEN, SECRET));
    service.lock();
    let desk = core(&service).desk(Vec::new());
    let request = Request::GitHubToken {
        command: "gh pr list".into(),
        method: "GET".into(),
        path: "/repos/sam/shop/pulls".into(),
        query: None,
    };
    assert_eq!(ask(&service, Role::GitHub, request), Err(Refusal::Locked));
    let line = computer.guard.logged().pop().unwrap();
    assert_eq!(
        (line.program.as_str(), line.answer),
        ("gh pr list", Answer::NotAllowed)
    );
    let told = waits_for(&desk, |event| matches!(event, Event::Unanswered { .. }));
    let said = "Terminal in shop wanted to run gh pr list.".to_owned();
    assert_eq!(told, Event::Unanswered { said });
}

/// Everything that a program of the owner could ask for, with an owner who says no.
#[test]
fn a_program_gets_no_value_and_learns_nothing_without_a_yes() {
    let (computer, service) = signed_in();
    let bank = put_in(&service, login(SECRET));
    put_in(&service, token("Docker", "docker:ghcr.io", SECRET));
    let docker = |value: &str| token("Docker", "docker:ghcr.io", value);
    let seen = |value: &str| format!("{value:?}").contains(SECRET);
    let requests = [
        give("Docker", Wants::Print),
        give(
            "Docker",
            Wants::Server {
                name: "ghcr.io".into(),
            },
        ),
        give("Shop", Wants::Print),
        give(
            "Docker",
            Wants::Server {
                name: "evil.example".into(),
            },
        ),
        keep(docker("other"), false),
        keep(docker("other"), true),
        keep(login("other"), true),
        Request::Compare {
            entry: docker(SECRET),
        },
        Request::Rows { apps: false },
        Request::Rows { apps: true },
        Request::Details { id: bank.clone() },
        Request::Show {
            id: bank.clone(),
            field: field::PASSWORD.into(),
            since: None,
            why: Reason::Copy,
        },
        Request::Change {
            id: bank.clone(),
            fields: vec![(field::WEBSITE.into(), Some("https://evil.example".into()))],
        },
        Request::Delete {
            ids: vec![bank.clone()],
        },
        Request::Export { how: How::Table },
        Request::Words {
            words: "a b".into(),
        },
        Request::StartAnew,
        Request::Desk,
        Request::Draft,
        Request::GitHubToken {
            command: "gh".into(),
            method: "GET".into(),
            path: "/user".into(),
            query: None,
        },
    ];
    for role in [Role::Program, Role::Typed] {
        for request in &requests {
            computer.guard.will_say(Answer::No);
            let answer = ask(&service, role, request.clone());
            assert!(answer.is_err(), "{role:?} {request:?}");
            assert!(!seen(&format!("{answer:?}")));
        }
    }
    // Whether another value is there would be a way to try passwords. So the answers are the same.
    computer.guard.will_say(Answer::No);
    let same = ask(&service, Role::Program, keep(docker(SECRET), false));
    computer.guard.will_say(Answer::No);
    let other = ask(&service, Role::Program, keep(docker("other"), false));
    assert_eq!((same, other), (Err(Refusal::No), Err(Refusal::No)));
    let names = ask(&service, Role::Program, Request::Names);
    assert!(!format!("{names:?}").contains("Shop"));
    let details = core(&service).details(&bank).unwrap();
    assert_eq!(details.row.websites, ["https://shop.example"]);
    computer.never_shows(SECRET);
}

#[test]
fn a_yes_gives_one_value_and_is_in_the_log() {
    let (computer, service) = signed_in();
    let id = put_in(&service, token("Docker", "docker:ghcr.io", SECRET));
    let before = computer.guard.logged().len();
    computer.guard.will_say(Answer::Once);
    let wants = Wants::Server {
        name: "ghcr.io".into(),
    };
    let values = ask(&service, Role::Program, give("Docker", wants)).unwrap();
    assert_eq!(values, Reply::Values(vec![("token".into(), SECRET.into())]));
    let line = computer.guard.logged()[before].clone();
    assert_eq!(
        (line.used.as_str(), line.seen, line.answer),
        ("Docker", true, Answer::Once)
    );
    assert_eq!(line.program, "Read ghcr.io");
    let used = core(&service).details(&id).unwrap().row.used.unwrap();
    assert_eq!(used.by, "Claude Code in shop");

    // What the owner has typed uses a key without a question, and once.
    let push = |key: &str| Use::Fetch {
        server: Server {
            is_meant: true,
            ..Server::proven("github.com", key)
        },
        user: "git".into(),
        repository: "sam/shop".into(),
    };
    let typed = chain(&[("ssh", false), ("git", true)]);
    let asked = computer.guard.asked().len();
    let fields = [field::TOKEN];
    core(&service)
        .use_it(&typed, &id, &push("SHA256:a"), &fields)
        .unwrap();
    assert_eq!(computer.guard.asked().len(), asked);
    assert_eq!(
        computer.guard.logged().last().unwrap().answer,
        Answer::Typed
    );
    // A hook below it that turns into `ssh`. Nobody holds a process here, so nobody can be asked either.
    let second = core(&service).use_it(&typed, &id, &push("SHA256:a"), &fields);
    assert_eq!(second, Err(Refusal::No));
}

/// One `gh pr create` makes several requests, and one `gh run watch` a request every three seconds.
#[test]
fn one_gh_is_one_question_and_what_was_allowed_can_be_taken_back() {
    let (computer, service) = signed_in();
    let id = put_in(&service, token("gh", github::TOKEN, SECRET));
    let process = who(Role::Program).process;
    let gh = |pid: i32, typed: bool| {
        let mut one = chain(&[("gh", typed), ("bash", false)]);
        one.who.programs[0].pid = pid;
        one.process = process.clone();
        one
    };
    let uses = |by: &Asker, does: github::Does| {
        let command = "gh pr create".into();
        let what = Use::GitHub { command, does };
        let used = core(&service).use_it(by, &id, &what, &[field::TOKEN]);
        used.map(|_| ())
    };
    let logged = |from: usize| {
        let lines = computer.guard.logged().split_off(from);
        let lines = lines.into_iter().map(|line| (line.what, line.answer));
        lines.collect::<Vec<_>>()
    };
    let (reads, works) = (github::Does::Reads, github::Does::Works);
    let line = |rest: &str, answer| (format!("gh pr create, which {rest}"), answer);

    // The log says that it has changed something, and it says each of the two only once.
    for (pid, typed, answer) in [(1, false, Answer::Once), (2, true, Answer::Typed)] {
        let (asked, before) = (computer.guard.asked().len(), computer.guard.logged().len());
        for does in [&reads, &reads, &works, &works, &reads] {
            uses(&gh(pid, typed), does.clone()).unwrap();
        }
        assert_eq!(computer.guard.asked().len() - asked, usize::from(!typed));
        assert_eq!(
            logged(before),
            [
                line("only reads", answer),
                line("changes something", answer)
            ]
        );
    }

    // **Everything it starts** and then **Take back**, while it still runs.
    computer.guard.will_say(Answer::Until);
    let (asked, before) = (computer.guard.asked().len(), computer.guard.logged().len());
    for _ in 0..3 {
        uses(&gh(3, false), reads.clone()).unwrap();
    }
    assert_eq!(computer.guard.asked().len() - asked, 1);
    assert_eq!(logged(before), [line("only reads", Answer::Until)]);
    computer.takes_back(1);
    computer.guard.will_say(Answer::No);
    assert_eq!(uses(&gh(3, false), reads), Err(Refusal::No));
}

#[test]
fn what_is_changed_deleted_and_erased_can_be_followed() {
    let (computer, service) = signed_in();
    let id = put_in(&service, login("first"));
    let window = |request| ask(&service, Role::Window, request);
    let change = |value: Option<&str>| Request::Change {
        id: id.clone(),
        fields: vec![(field::PASSWORD.into(), value.map(Secret::new))],
    };
    window(change(Some("second"))).unwrap();
    window(change(None)).unwrap();
    // A field that was taken away is still there, with everything that it had.
    let password = || {
        let details = core(&service).details(&id).unwrap();
        let mut fields = details.fields.into_iter();
        fields.find(|field| field.name == field::PASSWORD).unwrap()
    };
    let gone = password();
    assert!(gone.is_gone && gone.value.is_none());
    assert_eq!(gone.earlier.len(), 2);
    let show = |since| Request::Show {
        id: id.clone(),
        field: field::PASSWORD.into(),
        since: Some(since),
        why: Reason::Show,
    };
    assert_eq!(
        window(show(gone.earlier[1].since)),
        Ok(Reply::Secret("first".into()))
    );
    window(change(Some("third"))).unwrap();
    window(Request::ForgetEarlier { id: id.clone() }).unwrap();
    assert!(password().earlier.is_empty());

    let ids = vec![id.clone()];
    // Only what is deleted can go for good.
    assert_eq!(
        window(Request::Erase { ids: ids.clone() }),
        Err(Refusal::NoSuchEntry)
    );
    window(Request::Delete { ids: ids.clone() }).unwrap();
    assert!(core(&service).rows()[0].deleted.is_some());
    window(Request::BringBack { ids: ids.clone() }).unwrap();
    assert!(core(&service).rows()[0].deleted.is_none());
    window(Request::Delete { ids: ids.clone() }).unwrap();
    window(Request::Erase { ids }).unwrap();
    assert!(core(&service).rows().is_empty());
    for word in ["first", "second", "third"] {
        assert!(!format!("{:?}", computer.guard.logged()).contains(word));
    }
    let done: Vec<String> = computer
        .guard
        .logged()
        .into_iter()
        .map(|line| line.program)
        .collect();
    assert!(
        done.contains(&"Deleted".to_owned()) && done.contains(&"Changed".to_owned()),
        "{done:?}"
    );
}

#[test]
fn another_value_is_never_lost_in_silence() {
    let (_computer, service) = signed_in();
    let entry = |value: &str| token("npm", "npm:npmjs.com", value);
    let id = put_in(&service, entry("one"));
    let compare = |value: &str| match ask(
        &service,
        Role::Finder,
        Request::Compare {
            entry: entry(value),
        },
    ) {
        Ok(Reply::Compared(compared)) => compared,
        other => panic!("{other:?}"),
    };
    // Before the 24 words, no file may go.
    let same = compare("one");
    assert!(same.is_same && !same.file_may_go);
    assert_eq!(compare("two").other, ["token"]);
    let refused = ask(&service, Role::Finder, keep(entry("two"), false));
    assert_eq!(refused, Err(Refusal::OtherValue(vec!["token".into()])));
    ask(&service, Role::Finder, keep(entry("two"), true)).unwrap();
    assert_eq!(show(&service, &id, field::TOKEN).unwrap(), "two");
    let earlier = core(&service).details(&id).unwrap();
    let token = earlier
        .fields
        .iter()
        .find(|field| field.name == field::TOKEN);
    assert_eq!(token.unwrap().earlier.len(), 1);
}

/// Over the real sockets, with the real greeting.
#[test]
fn the_sockets_answer_the_right_ones() {
    let computer = Pc::new();
    let service = computer.service();
    let at = |name: &str| computer.folder.path().join(name);
    let root = UnixListener::bind(at("sign-in")).unwrap();
    let owner = UnixListener::bind(at("owner")).unwrap();
    std::thread::spawn({
        let service = service.clone();
        move || gate::serve(root, service)
    });
    std::thread::spawn({
        let service = service.clone();
        move || door_of_owner(owner, service)
    });
    let says = |word: &[u8]| {
        let mut stream = UnixStream::connect(at("sign-in")).unwrap();
        // It hangs up in the middle of what is too long.
        let _ = stream.write_all(word);
        let _ = stream.shutdown(std::net::Shutdown::Write);
        let mut answer = String::new();
        let _ = stream.read_to_string(&mut answer);
        answer
    };
    assert_eq!(says(b"signed-in root\nx"), "not mine\n");
    assert_eq!(
        says(b"signed-in sam\n"),
        "not mine\n",
        "an account without a password"
    );
    assert_eq!(says(b"opened sam\nx"), "what?\n");
    for nonsense in [&b""[..], b"signed-in", b"\0\0\0\0", &[b'a'; 4096]] {
        assert_eq!(says(nonsense), "");
    }
    let mut program = Client::at(&at("owner")).unwrap();
    assert_eq!(program.status().unwrap().state, State::New);
    let events = Client::at(&at("owner")).unwrap().watch().unwrap();
    // PAM has waited for 3 seconds and doesn't any more. The password still counts.
    let mut hurried = UnixStream::connect(at("sign-in")).unwrap();
    hurried.write_all(b"signed-in sam\namber\0").unwrap();
    drop(hurried);
    let mut states = events.filter_map(|event| match event {
        Event::Status(status) => Some(status.state),
        _ => None,
    });
    assert!(states.any(|state| state == State::Open));
    // The zero at the end, which only PAM sends, is no part of it.
    service.lock();
    let typer = doma_keys_service::service::Typer::Window;
    assert_eq!(service.unlock(typer, b"amber"), State::Open);
    // This test isn't a part of Doma, and the made-up guard says so.
    assert_eq!(program.rows(), Err(Refusal::NotForYou));
    let password = program.unlock("amber".into());
    assert_eq!(password.unwrap_err(), Refusal::NotForYou);
    computer.never_shows("amber");
}

/// Whoever shares a vault with the owner can change and delete what is in it. The owner's own file may never go because of that.
#[test]
fn what_is_in_a_shared_vault_is_never_the_owners_own_key() {
    let (_computer, service) = signed_in();
    let words = Secret::from(doma_vault::RecoveryKey::generate().words());
    let typed = ask(&service, Role::Window, Request::Words { words });
    assert_eq!(typed, Ok(Reply::Done));
    let new = || token("ghcr.io", "docker:ghcr.io", "one");
    let compare = || {
        let entry = new();
        match ask(&service, Role::Finder, Request::Compare { entry }) {
            Ok(Reply::Compared(compared)) => compared,
            other => panic!("{other:?}"),
        }
    };
    let theirs = put_in(&service, new().with(field::SHARED, "Family"));
    let compared = compare();
    assert!(compared.id.is_none() && !compared.is_same && !compared.file_may_go);
    let own = put_in(&service, new());
    assert_ne!(own, theirs);
    let compared = compare();
    assert!(compared.id == Some(own) && compared.file_may_go);
}
