//! What each caller gets over the socket. The made-up service answers through the same door as the real one.

use doma_guard::Answer;
use doma_keys::fake::Fake;
use doma_keys::firefox::{Choice, Offer, Place};
use doma_keys::{door, *};
use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::AsFd;
use std::os::unix::net::UnixStream;

fn talk(keys: &Fake, role: Role) -> (tempfile::TempDir, Client) {
    let folder = tempfile::tempdir().unwrap();
    let socket = folder.path().join("owner");
    keys.serve(&socket, role).unwrap();
    let client = Client::at(&socket).unwrap();
    (folder, client)
}

fn give(title: &str, fields: &[&str], wants: Wants) -> Request {
    Request::Give {
        find: Find::Title(title.into()),
        fields: fields.iter().map(|name| (*name).into()).collect(),
        wants,
    }
}

fn start() -> Wants {
    Wants::Start {
        command: "cargo run".into(),
    }
}

#[test]
fn a_program_gets_values_after_a_yes_and_never_before() {
    let keys = Fake::with_content();
    let (_folder, mut program) = talk(&keys, Role::Program);
    for (answer, refusal) in [
        (Answer::No, Refusal::No),
        (Answer::Nobody, Refusal::Nobody),
        (Answer::NotAllowed, Refusal::No),
        (Answer::Other, Refusal::No),
    ] {
        keys.will_say(answer);
        assert_eq!(program.ask(&give("shop", &[], start())), Err(refusal));
    }
    assert_eq!(keys.asked()[0].wants, "start with the values of shop");
    assert!(keys.revealed().is_empty(), "nobody has touched a value");
    let Ok(Reply::Values(values)) = program.ask(&give("shop", &["STRIPE_KEY"], start())) else {
        panic!("it was allowed");
    };
    assert_eq!(values.len(), 1);
    assert_eq!(values[0].0, "STRIPE_KEY");
    assert_eq!(values[0].1.reveal(), "made-up shop STRIPE_KEY");
    assert_eq!(keys.revealed(), ["shop: env/STRIPE_KEY"]);
    let line = keys.logged().pop().unwrap();
    assert_eq!((line.used.as_str(), line.seen), ("shop", true));
}

/// `./program`, typed in a terminal, can turn into `doma` and read what it prints.
#[test]
fn a_value_needs_a_click_also_if_the_command_was_typed() {
    let keys = Fake::with_content();
    let (_folder, mut typed) = talk(&keys, Role::Typed);
    keys.will_say(Answer::No);
    assert_eq!(typed.ask(&give("gh", &[], Wants::Print)), Err(Refusal::No));
    assert_eq!(keys.asked().len(), 1);
    // A key that stays inside needs none.
    let by = fake::asker(Role::Typed);
    let fetch = Use::Fetch {
        server: Server::default(),
        repository: "sam/shop".into(),
    };
    let pc = keys
        .rows()
        .into_iter()
        .find(|row| row.title == "PC")
        .unwrap();
    keys.use_it(&by, &pc.id, &fetch, &[]).unwrap();
    assert_eq!(keys.asked().len(), 1);
    assert_eq!(keys.logged().pop().unwrap().answer, Answer::Typed);
}

#[test]
fn programs_hear_nothing_about_logins() {
    let keys = Fake::with_content();
    let (_folder, mut program) = talk(&keys, Role::Program);
    let Ok(Reply::Names(names)) = program.ask(&Request::Names) else {
        panic!("everybody may ask for names");
    };
    assert_eq!(names.len(), 9);
    assert!(
        names
            .iter()
            .all(|name| name.title != "GitHub" && name.title != "Bank")
    );
    // The same answer for one that is there and one that isn't.
    for title in ["GitHub", "Nothing"] {
        let answer = program.ask(&give(title, &["password"], Wants::Print));
        assert_eq!(answer, Err(Refusal::NoSuchEntry));
    }
    let key = program.ask(&give("PC", &["private-key"], Wants::Print));
    assert_eq!(key, Err(Refusal::NotForYou));
    let hidden = program.ask(&give("gh", &["hidden/Pin"], Wants::Print));
    assert_eq!(hidden, Err(Refusal::NoSuchEntry));
    let bank = NewEntry::login("Bank", "https://bank.example", "sam", Secret::new("x"));
    let keep = Request::Keep {
        entry: bank,
        replaces: true,
    };
    assert_eq!(program.ask(&keep), Err(Refusal::NotForYou));
    assert_eq!(
        program.ask(&Request::Rows { apps: false }),
        Err(Refusal::NotForYou)
    );
    assert!(keys.asked().is_empty());
}

#[test]
fn a_project_is_found_from_inside_of_it() {
    let keys = Fake::with_content();
    let (_folder, mut program) = talk(&keys, Role::Program);
    let mut at = |folder: &str| {
        let give = Request::Give {
            find: Find::Folder(folder.into()),
            fields: Vec::new(),
            wants: start(),
        };
        match program.ask(&give) {
            Ok(Reply::Values(values)) => Ok(values.len()),
            Ok(other) => panic!("{other:?}"),
            Err(why) => Err(why),
        }
    };
    assert_eq!(at("/home/sam/Projects/shop/src/pages"), Ok(6));
    assert_eq!(at("/home/sam/Projects/weather-bot"), Ok(3));
    assert_eq!(at("/home/sam/Projects/shopping"), Err(Refusal::NoSuchEntry));
}

/// What the finder does with a key in a file, also if it was stopped in the middle.
#[test]
fn moving_a_key_twice_makes_one_entry_and_loses_no_other_value() {
    let keys = Fake::with_content();
    let (_folder, mut finder) = talk(&keys, Role::Finder);
    let new =
        |value: &str| NewEntry::token("ghcr.io", "docker:ghcr.io", "ghcr.io", Secret::new(value));
    let keep = |value: &str, replaces| Request::Keep {
        entry: new(value),
        replaces,
    };
    let Ok(Reply::Kept(first)) = finder.ask(&keep("one", false)) else {
        panic!("it is new");
    };
    let Ok(Reply::Kept(again)) = finder.ask(&keep("one", false)) else {
        panic!("it is the same");
    };
    assert_eq!((first.is_new, again.is_new), (true, false));
    assert_eq!(first.id, again.id);
    let Ok(Reply::Compared(other)) = finder.ask(&Request::Compare { entry: new("two") }) else {
        panic!("the finder may compare");
    };
    assert_eq!(
        (other.is_same, other.other),
        (false, vec!["token".to_owned()])
    );
    let refused = finder.ask(&keep("two", false));
    assert_eq!(refused, Err(Refusal::OtherValue(vec!["token".into()])));
    assert_eq!(keys.value(&first.id, "token").unwrap().reveal(), "one");
    assert!(keys.asked().is_empty());
}

#[test]
fn a_repository_goes_only_with_a_question_of_its_own() {
    let keys = Fake::with_content();
    let (_folder, mut github) = talk(&keys, Role::GitHub);
    let mut ask = |method: &str, path: &str, change: Option<&str>| {
        let token = github.ask(&Request::GitHubToken {
            command: "gh x".into(),
            method: method.into(),
            path: path.into(),
            change: change.map(Into::into),
            only_reads: false,
        });
        assert!(matches!(token, Ok(Reply::Secret(_))), "{token:?}");
        let question = keys.asked().pop().unwrap();
        (question.wants, question.minutes)
    };
    assert_eq!(ask("POST", "/graphql", Some("createPullRequest")).1, 240);
    assert_eq!(ask("DELETE", "/repos/sam/shop/labels/x", None).1, 240);
    let once = ("delete the repository sam/shop".to_owned(), 0);
    assert_eq!(ask("DELETE", "/repos/sam/shop/?x=1", None), once);
    assert_eq!(ask("DELETE", "//repos//sam/shop", None), once);
    assert_eq!(ask("POST", "/graphql", Some("deleteRepository")).1, 0);
}

#[test]
fn while_it_is_locked_only_what_is_allowed_goes_on() {
    let keys = Fake::with_content();
    let (_folder, mut program) = talk(&keys, Role::Program);
    keys.will_say(Answer::Until);
    program.ask(&give("shop", &[], start())).unwrap();
    program.ask(&Request::Lock).unwrap();
    assert!(program.ask(&give("shop", &[], start())).is_ok());
    let other = program.ask(&give("weather-bot", &[], start()));
    assert_eq!(other, Err(Refusal::Locked));
    assert_eq!(program.ask(&Request::Names), Err(Refusal::Locked));
    let unlock = |password: &str| Request::Unlock {
        password: Secret::new(password),
    };
    let state = |answer| match answer {
        Ok(Reply::Status(status)) => status.state,
        other => panic!("{other:?}"),
    };
    assert_eq!(state(program.ask(&unlock("ember"))), State::Locked);
    assert_eq!(state(program.ask(&unlock(fake::PASSWORD))), State::Open);
}

#[test]
fn a_window_sees_changes_as_they_happen() {
    let keys = Fake::with_content();
    let (folder, mut window) = talk(&keys, Role::Window);
    let events = Client::at(&folder.path().join("owner")).unwrap();
    let mut events = events.watch().unwrap();
    assert!(matches!(events.next(), Some(Event::Status(status)) if status.is_open()));
    let id = keys.rows()[3].id.clone();
    let change = Request::Change {
        id: id.clone(),
        fields: vec![("password".into(), Some(Secret::new("new")))],
    };
    window.ask(&change).unwrap();
    assert!(events.any(|event| event == Event::Changed));
    let show = |earlier| Request::Show {
        id: id.clone(),
        field: "password".into(),
        earlier,
        why: Reason::Show,
    };
    let Ok(Reply::Secret(before)) = window.ask(&show(1)) else {
        panic!("it has an earlier value");
    };
    assert_eq!(before.reveal(), "made-up battery");
    let Ok(Reply::Details(details)) = window.ask(&Request::Details { id: id.clone() }) else {
        panic!("it is there");
    };
    let password = details.fields.iter().find(|field| field.name == "password");
    let password = password.unwrap();
    assert_eq!((&password.value, password.earlier.len()), (&None, 1));
    // It is in the log, but not what it was.
    let line = keys.logged().pop().unwrap();
    assert_eq!(
        (line.program.as_str(), line.used.as_str()),
        ("Showed: Password", "npm")
    );
}

#[test]
fn the_desk_shows_a_list_and_says_what_was_clicked() {
    let keys = Fake::with_content();
    let (folder, mut clicks) = talk(&keys, Role::Desk);
    let bus = File::open("/dev/null").unwrap();
    let desk = Client::at(&folder.path().join("owner")).unwrap();
    let mut lists = desk.be_the_desk(&[bus.as_fd()]).unwrap();
    assert!(matches!(lists.next(), Some(Event::Status(_))));
    let firefox = keys.clone();
    let waits = std::thread::spawn(move || {
        let choices = vec![Choice::Login("sam".into()), Choice::Open];
        firefox.offer(Offer::new(Place::Pointer, 1, "github.com", choices))
    });
    let Some(Event::Offer(offer)) = lists.next() else {
        panic!("a list comes");
    };
    let chosen = Request::Chosen {
        offer: offer.number,
        row: Some(0),
    };
    clicks.ask(&chosen).unwrap();
    assert_eq!(waits.join().unwrap(), Some(0));
}

#[test]
fn a_message_and_a_file_arrive_together() {
    let (here, there) = UnixStream::pair().unwrap();
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("a");
    std::fs::write(&path, "hello").unwrap();
    let file = File::open(&path).unwrap();
    let request = Request::Keep {
        entry: NewEntry::note("Wi-Fi", Secret::new("x".repeat(400_000))),
        replaces: false,
    };
    let sent = request.clone();
    let writer = std::thread::spawn(move || {
        door::send(&here, &sent, &[file.as_fd()]).unwrap();
        door::send(&here, &Request::Lock, &[]).unwrap();
    });
    let next = || door::receive::<Request>(&there, door::LONGEST).unwrap();
    let (got, files) = next().unwrap();
    assert_eq!(got, request);
    let mut text = String::new();
    let mut file = File::from(files.into_iter().next().unwrap());
    file.read_to_string(&mut text).unwrap();
    assert_eq!(text, "hello");
    assert!(matches!(next(), Some((Request::Lock, files)) if files.is_empty()));
    writer.join().unwrap();
    assert!(next().is_none());
}

#[test]
fn nonsense_ends_the_talk_and_isnt_repeated() {
    for bytes in [
        &b"\x02\0\0"[..],
        b"\x05\0\0\0ab",
        b"\xff\xff\xff\xff",
        b"\x09\0\0\0\"hunter2\"",
        b"\x0c\0\0\0{\"dance\":{} ",
    ] {
        let (mut here, there) = UnixStream::pair().unwrap();
        here.write_all(bytes).unwrap();
        drop(here);
        let error = door::receive::<Request>(&there, 1000).unwrap_err();
        assert!(!error.to_string().contains("hunter2"), "{error}");
    }
}

#[test]
fn a_window_behind_the_lock_screen_gets_nothing() {
    let keys = Fake::with_content();
    let (_folder, mut window) = talk(&keys, Role::Window);
    let id = keys.rows()[0].id.clone();
    window.ask(&Request::Lock).unwrap();
    for request in [
        Request::Rows { apps: false },
        Request::Rows { apps: true },
        Request::Details { id: id.clone() },
        Request::Show {
            id: id.clone(),
            field: "private-key".into(),
            earlier: 0,
            why: Reason::Show,
        },
        Request::Digits {
            id: id.clone(),
            copied: false,
        },
        Request::Delete { ids: vec![id] },
        Request::Export { how: How::Table },
        Request::Computers,
        Request::ToLookAt,
    ] {
        assert_eq!(window.ask(&request), Err(Refusal::Locked), "{request:?}");
    }
    assert!(keys.revealed().is_empty());
}
