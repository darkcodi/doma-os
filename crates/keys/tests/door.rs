//! What each caller gets over the socket. The made-up service answers through the same door as the real one.

use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use doma_guard::Answer;
use doma_keys::fake::Fake;
use doma_keys::firefox::{Choice, Offer, Place, What};
use doma_keys::{door, *};
use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::AsFd;
use std::os::unix::net::UnixStream;
use std::process::Command;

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
    // A key that stays inside needs none, once.
    let by = fake::chain(&[("ssh", false), ("git", true), ("bash", false)]);
    let fetch = Use::Fetch {
        server: Server {
            is_meant: true,
            ..Server::proven("github.com", "SHA256:x")
        },
        user: "git".into(),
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
    // A hook below the same `git`, which has turned into `ssh`.
    keys.use_it(&by, &pc.id, &fetch, &[]).unwrap();
    assert_eq!(keys.asked().len(), 2);
}

#[test]
fn programs_hear_nothing_about_logins() {
    let keys = Fake::with_content();
    let (_folder, mut program) = talk(&keys, Role::Program);
    let Ok(Reply::Names(names)) = program.ask(&Request::Names) else {
        panic!("everybody may ask for names");
    };
    assert_eq!(names.len(), 9);
    assert!(names.iter().any(|name| name.from == github::TOKEN));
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
    // `.env` counts, and `.env.production` only by its own name.
    let folder = "/home/sam/Projects/shop";
    let production = NewEntry::project("shop.production", folder, [("A".into(), Secret::new("b"))])
        .with(
            field::FROM,
            "project:/home/sam/Projects/shop/.env.production",
        );
    keys.add(production);
    assert_eq!(at(folder), Ok(6));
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

fn gh(method: &str, path: &str, query: Option<&str>) -> Request {
    Request::GitHubToken {
        command: "gh x".into(),
        method: method.into(),
        path: path.into(),
        query: query.map(Into::into),
    }
}

/// `gh pr create` makes four requests, and `doma-keys-github` hands over the process of `gh` with each of them.
#[test]
fn one_run_of_gh_is_one_question() {
    let keys = Fake::with_content();
    let (_folder, mut github) = talk(&keys, Role::GitHub);
    let process = File::open("/dev/null").unwrap();
    let pid = std::cell::Cell::new(7);
    let mut ask = |request: &Request| {
        let mut codex = fake::chain(&[("gh", false), ("bash", false), ("codex", true)]);
        codex.who.programs[0].pid = pid.get();
        keys.everybody_is(codex);
        github.ask_with(request, &[process.as_fd()])
    };
    let create = "mutation { createPullRequest(input: {}) { id } }";
    for request in [
        gh("GET", "/user", None),
        gh("POST", "/graphql", Some("{ viewer { login } }")),
        gh("POST", "/graphql", Some(create)),
    ] {
        assert!(matches!(ask(&request), Ok(Reply::Secret(_))));
    }
    assert_eq!(keys.asked().len(), 1);
    assert_eq!(keys.asked()[0].minutes, 240);
    // What isn't everyday work has a question of its own, also in the same run.
    let delete = gh(
        "POST",
        "/graphql",
        Some("mutation { x: deleteRepository(input: {}) { x } }"),
    );
    ask(&delete).unwrap();
    let question = keys.asked().pop().unwrap();
    assert_eq!(
        (question.wants.as_str(), question.minutes),
        ("delete a repository", 0)
    );
    // Another run.
    pid.set(8);
    ask(&gh("GET", "/user", None)).unwrap();
    assert_eq!(keys.asked().len(), 3);
    // Nobody can say what this does, so nobody is asked.
    assert!(matches!(
        ask(&gh("POST", "/graphql?a", Some("{ a }"))),
        Err(Refusal::Other(_))
    ));
    // Without the process, nobody could say who asks.
    assert_eq!(
        github.ask(&gh("GET", "/user", None)),
        Err(Refusal::NotForYou)
    );
    assert_eq!(keys.asked().len(), 3);
}

#[test]
fn a_program_cant_choose_what_an_entry_is_for() {
    let keys = Fake::with_content();
    let (_folder, mut program) = talk(&keys, Role::Program);
    let server = |name: &str| Wants::Server { name: name.into() };
    let publish = Wants::Publish {
        what: "publish".into(),
        package: "parser 1.2.0".into(),
        server: None,
    };
    let evil = Wants::Publish {
        what: "publish".into(),
        package: "parser 1.2.0".into(),
        server: Some("evil.example".into()),
    };
    for (title, wants) in [
        ("crates.io", evil),
        ("crates.io", server("localhost")),
        ("crates.io", server("crates.io")),
        ("crates.io", start()),
        ("gh", server("localhost")),
        ("gh", publish.clone()),
    ] {
        assert_eq!(
            program.ask(&give(title, &[], wants)),
            Err(Refusal::OtherServer)
        );
    }
    assert!(keys.asked().is_empty());
    keys.will_say(Answer::Until);
    program
        .ask(&give("crates.io", &[], publish.clone()))
        .unwrap();
    program.ask(&give("crates.io", &[], publish)).unwrap();
    assert_eq!(keys.asked().len(), 2, "it asks each time");
    assert_eq!(keys.asked()[0].title, "Key for crates.io");
    program
        .ask(&give("gh", &[], server("api.github.com")))
        .unwrap();
    assert_eq!(keys.asked()[2].wants, "have the key for api.github.com");
    let asked = keys.asked().len();
    // It has no name, and that is said before anybody is asked.
    let both = program.ask(&give("gh", &["user", "token"], server("github.com")));
    assert_eq!(
        (both, keys.asked().len()),
        (Err(Refusal::NoSuchEntry), asked)
    );
    // Git over https finds the same one.
    program.ask(&give("gh", &[], server("github.com"))).unwrap();
    // Only a registry that isn't public needs its token for reading.
    keys.add(NewEntry::token(
        "work",
        "cargo:work",
        "crates.work.example",
        Secret::new("x"),
    ));
    program
        .ask(&give("work", &[], server("crates.work.example")))
        .unwrap();
    assert_eq!(
        program.ask(&give("work", &[], server("evil.example"))),
        Err(Refusal::OtherServer)
    );
}

#[test]
fn a_program_changes_nothing_that_is_there_without_a_question_that_names_it() {
    let keys = Fake::with_content();
    let (folder, mut typed) = talk(&keys, Role::Typed);
    let mine = NewEntry::token(
        "Something harmless",
        "cargo:crates-io",
        "crates.io",
        Secret::new("guess"),
    );
    let keep = |entry: NewEntry, replaces| Request::Keep { entry, replaces };
    // Whether the guess is right comes only after a yes.
    keys.will_say(Answer::No);
    assert_eq!(typed.ask(&keep(mine.clone(), false)), Err(Refusal::No));
    let question = keys.asked().pop().unwrap();
    assert_eq!(question.wants, "change “crates.io” in Doma Keys");
    assert_eq!(
        typed.ask(&keep(mine.clone(), false)),
        Err(Refusal::OtherValue(vec!["token".into()]))
    );
    // Neither where it belongs nor whether it asks.
    for (name, value) in [
        ("website 2", "https://evil.example"),
        ("website", "evil.example"),
        ("asks", "never"),
        ("signs", "yes"),
    ] {
        let entry = mine.clone().with(name, value);
        assert_eq!(
            typed.ask(&keep(entry, true)),
            Err(Refusal::NotForYou),
            "{name}"
        );
    }
    let asked = keys.asked().len();
    let new = NewEntry::token("new", "docker:ghcr.io", "ghcr.io", Secret::new("x"));
    assert!(matches!(typed.ask(&keep(new, false)), Ok(Reply::Kept(kept)) if kept.is_new));
    assert_eq!(keys.asked().len(), asked, "typed, and nothing was there");
    drop(folder);
}

#[test]
fn a_file_stays_until_the_words_are_typed() {
    let keys = Fake::with_content();
    let (_folder, mut finder) = talk(&keys, Role::Finder);
    let new = NewEntry::token("ghcr.io", "docker:ghcr.io", "ghcr.io", Secret::new("one"))
        .moved_from("~/.docker/config.json");
    finder.keep(new.clone(), false).unwrap();
    assert!(finder.compare(new.clone()).unwrap().file_may_go);
    keys.set_travel(Travel::NoWords);
    let compared = finder.compare(new).unwrap();
    assert!(compared.is_same && !compared.file_may_go);
}

/// The window runs as the owner, so what gives everything away is asked where no program can click.
#[test]
fn a_window_cant_give_everything_away_by_itself() {
    let keys = Fake::with_content();
    let (_folder, mut window) = talk(&keys, Role::Window);
    let let_in = Request::LetIn {
        name: "x".into(),
        code: "4821".into(),
    };
    keys.set_travel(Travel::NoWords);
    let words = Request::Words {
        words: "word ".repeat(24).as_str().into(),
    };
    for request in [Request::Export { how: How::Table }, let_in, words.clone()] {
        keys.will_say(Answer::No);
        assert_eq!(window.ask(&request), Err(Refusal::No), "{request:?}");
    }
    assert_eq!(keys.asked().len(), 3);
    assert!(window.ask(&words).is_ok());
    // Now they are set, and wrong ones open nothing.
    window.ask(&words).unwrap();
    assert_eq!(keys.asked().len(), 4);
}

#[test]
fn what_no_password_opens_can_be_repaired() {
    let keys = Fake::with_content();
    let (_folder, mut window) = talk(&keys, Role::Window);
    assert_eq!(window.ask(&Request::StartAnew), Err(Refusal::Locked));
    let words = |count| Request::Words {
        words: "word ".repeat(count).as_str().into(),
    };
    keys.set_state(State::Locked);
    assert_eq!(window.ask(&words(24)), Err(Refusal::Locked));
    for state in [State::OtherPassword, State::Damaged] {
        keys.set_state(state);
        assert_eq!(window.ask(&words(3)), Err(Refusal::WrongWords));
        window.ask(&words(24)).unwrap();
        assert!(keys.status().is_open());
    }
    keys.set_state(State::Damaged);
    window.ask(&Request::StartAnew).unwrap();
    assert!(keys.rows().is_empty());
}

#[test]
fn while_it_is_locked_only_what_is_allowed_goes_on() {
    let keys = Fake::with_content();
    let (_folder, mut program) = talk(&keys, Role::Program);
    keys.will_say(Answer::Until);
    program.ask(&give("shop", &[], start())).unwrap();
    program.ask(&Request::Lock).unwrap();
    // SSH keys show, so that somebody hears that it is locked and not that their key is wrong.
    let kinds: Vec<Kind> = keys.rows().into_iter().map(|row| row.kind).collect();
    assert_eq!(
        kinds,
        [Kind::SshKey, Kind::Project, Kind::SshKey, Kind::SshKey]
    );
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
    // A program has no reason to know the password.
    assert_eq!(
        program.ask(&unlock(fake::PASSWORD)),
        Err(Refusal::NotForYou)
    );
    let (_folder, mut typed) = talk(&keys, Role::Typed);
    assert_eq!(state(typed.ask(&unlock("ember"))), State::Locked);
    assert_eq!(state(typed.ask(&unlock(fake::PASSWORD))), State::Open);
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
    let details = window.details(&id).unwrap();
    let password = details.fields.iter().find(|field| field.name == "password");
    let password = password.unwrap();
    let show = Request::Show {
        id: id.clone(),
        field: "password".into(),
        since: Some(password.earlier[0].since),
        why: Reason::Show,
    };
    let Ok(Reply::Secret(before)) = window.ask(&show) else {
        panic!("it has an earlier value");
    };
    assert_eq!(before.reveal(), "made-up battery");
    assert_eq!((&password.value, password.earlier.len()), (&None, 1));
    // It is in the log, but not what it was.
    let line = keys.logged().pop().unwrap();
    assert_eq!(
        (line.program.as_str(), line.used.as_str()),
        ("Showed: Password", "npm")
    );
    // One that was taken away still has what it had.
    let change = Request::Change {
        id: id.clone(),
        fields: vec![("password".into(), None)],
    };
    window.ask(&change).unwrap();
    let details = window.details(&id).unwrap();
    let password = details
        .fields
        .iter()
        .find(|field| field.name == "password")
        .unwrap();
    assert!(password.is_gone && password.earlier.len() == 2);
}

/// Only a real difference makes the profile service go to the network.
#[test]
fn a_use_sends_nothing() {
    let keys = Fake::with_content();
    let (folder, mut carrier) = talk(&keys, Role::Carrier);
    let events = Client::at(&folder.path().join("owner")).unwrap();
    let mut events = events.watch().unwrap();
    events.next();
    let id = keys.rows()[5].id.clone();
    let firefox = fake::asker(Role::Program);
    keys.click(
        &firefox,
        &id,
        &Use::Fill {
            site: "github.com".into(),
        },
        &["password"],
    )
    .unwrap();
    carrier
        .ask(&Request::Stays {
            why: Why::NotPrivate,
        })
        .unwrap();
    let Ok(Reply::Exchange {
        files: Some(files),
        only_i_read_it: false,
    }) = carrier.ask(&Request::Exchange {
        there: Files::default(),
    })
    else {
        panic!("there is something to send");
    };
    carrier
        .ask(&Request::Sent {
            files: files.clone(),
        })
        .unwrap();
    // Whoever carries it only says so. It has arrived once it comes back.
    assert_eq!(
        keys.status().travel,
        Travel::Together {
            last: None,
            waits: true
        }
    );
    carrier.ask(&Request::Exchange { there: files }).unwrap();
    assert!(matches!(
        keys.status().travel,
        Travel::Together {
            last: Some(_),
            waits: false
        }
    ));
    keys.add(NewEntry::note("a", Secret::new("b")));
    keys.tell(Event::Closing);
    let heard: Vec<Event> = events
        .take_while(|event| *event != Event::Closing)
        .collect();
    assert_eq!(
        heard.iter().filter(|event| **event == Event::Send).count(),
        1,
        "{heard:?}"
    );
}

#[test]
fn a_program_hears_only_whether_it_is_open() {
    let keys = Fake::with_content();
    let (folder, _program) = talk(&keys, Role::Program);
    let events = Client::at(&folder.path().join("owner")).unwrap();
    let mut events = events.watch().unwrap();
    events.next();
    keys.add(NewEntry::note("a", Secret::new("b")));
    keys.set_state(State::Locked);
    loop {
        match events.next() {
            Some(Event::Status(status)) if status.is_open() => {}
            Some(Event::Status(_)) => break,
            other => panic!("{other:?}"),
        }
    }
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
        let choices = vec![Choice::of(What::Login, "sam"), Choice::new(What::Open)];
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

/// The owner comes back in the morning and sees why an agent has stopped.
#[test]
fn the_desk_hears_what_nobody_has_answered() {
    let keys = Fake::with_content();
    let folder = tempfile::tempdir().unwrap();
    let socket = folder.path().join("desk");
    keys.serve(&socket, Role::Desk).unwrap();
    let mut events = Client::at(&socket).unwrap().be_the_desk(&[]).unwrap();
    assert!(matches!(events.next(), Some(Event::Status(_))));
    let (_folder, mut program) = talk(&keys, Role::Program);
    for answer in [Answer::No, Answer::Nobody] {
        keys.will_say(answer);
        assert!(program.ask(&give("shop", &[], start())).is_err());
    }
    let said = "Claude Code in shop wanted to start with 6 values of shop.".to_owned();
    assert_eq!(events.next(), Some(Event::Unanswered { said }));
}

/// A click in the next field must not lose a login that somebody hasn't saved yet.
#[test]
fn a_list_takes_the_place_of_a_list_and_never_of_a_balloon() {
    let keys = Fake::with_content();
    let feed = keys.desk(Vec::new());
    let offer = |place| {
        let keys = keys.clone();
        let choices = vec![Choice::new(What::Save)];
        let waits =
            std::thread::spawn(move || keys.offer(Offer::new(place, 1, "a.example", choices)));
        loop {
            if let Some(Event::Offer(offer)) = feed.next() {
                return (offer.number, waits);
            }
        }
    };
    let (balloon, saves) = offer(Place::Balloon);
    let (_, first) = offer(Place::Pointer);
    let (second, last) = offer(Place::Field([0.0; 4]));
    // Whoever waited for the first list hears at once that it is gone.
    assert_eq!(first.join().unwrap(), None);
    let desk = fake::asker(Role::Desk);
    for number in [balloon, second] {
        let chosen = Request::Chosen {
            offer: number,
            row: Some(0),
        };
        door::answer(&keys, &desk, chosen).unwrap();
    }
    assert_eq!(
        (saves.join().unwrap(), last.join().unwrap()),
        (Some(0), Some(0))
    );
}

/// Another program has the same connection: `cat` with our socket as its output.
fn from_another_program(stream: &UnixStream, bytes: &[u8]) {
    let file = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(file.path(), bytes).unwrap();
    let output = std::os::fd::OwnedFd::from(stream.try_clone().unwrap());
    let done = Command::new("cat")
        .arg(file.path())
        .stdout(output)
        .status()
        .unwrap();
    assert!(done.success());
}

fn as_message(message: &impl serde::Serialize) -> Vec<u8> {
    let text = serde_json::to_vec(message).unwrap();
    [&(text.len() as u32).to_ne_bytes()[..], &text].concat()
}

/// A bad program connects, leaves the connection to a child, and turns into the real window. The service then sees the real window, and the
/// child speaks.
#[test]
fn only_the_program_that_was_looked_at_is_heard() {
    let keys = Fake::with_content();
    let (folder, _window) = talk(&keys, Role::Window);
    let rows = Request::Rows { apps: false };
    let connect = || {
        let stream = UnixStream::connect(folder.path().join("owner")).unwrap();
        let (greeting, _) = door::receive::<door::Greeting>(&stream, 1024)
            .unwrap()
            .unwrap();
        (stream, greeting)
    };
    let hears = |stream: &UnixStream| {
        stream
            .set_read_timeout(Some(std::time::Duration::from_secs(20)))
            .unwrap();
        matches!(
            door::receive::<Result<Reply, Refusal>>(stream, door::LONGEST),
            Ok(Some(_))
        )
    };

    let (stream, greeting) = connect();
    door::send(&stream, &greeting, &[]).unwrap();
    door::send(&stream, &rows, &[]).unwrap();
    assert!(hears(&stream), "this is how it should be");

    // The child knows the number.
    let (stream, greeting) = connect();
    from_another_program(
        &stream,
        &[as_message(&greeting), as_message(&rows)].concat(),
    );
    assert!(!hears(&stream));
    // The number was sent by the right one, and the child goes on.
    let (stream, greeting) = connect();
    door::send(&stream, &greeting, &[]).unwrap();
    from_another_program(&stream, &as_message(&rows));
    assert!(!hears(&stream));
    // A message that begins in the right one and ends in the child.
    for cut in [2, 4, 20] {
        let (stream, greeting) = connect();
        let whole = as_message(&greeting);
        (&stream).write_all(&whole[..cut]).unwrap();
        from_another_program(&stream, &[&whole[cut..], &as_message(&rows)].concat());
        assert!(!hears(&stream), "{cut}");
    }
    // What was sent before the service has looked can't know the number.
    let stream = UnixStream::connect(folder.path().join("owner")).unwrap();
    let guess = door::Greeting {
        number: "0".repeat(32),
        is_driven: false,
    };
    (&stream)
        .write_all(&[as_message(&guess), as_message(&rows)].concat())
        .unwrap();
    door::receive::<door::Greeting>(&stream, 1024).unwrap();
    assert!(!hears(&stream));
}

/// The same for a language without a greeting, such as that of the SSH agent.
#[test]
fn in_every_language_only_the_program_that_has_connected_is_heard() {
    let (own, theirs) = UnixStream::pair().unwrap();
    let peer = door::Peer::of(&own).unwrap();
    let mut heard = door::Heard::new(&own, &peer);
    (&theirs).write_all(b"first").unwrap();
    let mut read = [0; 5];
    heard.read_exact(&mut read).unwrap();
    assert_eq!(&read, b"first");
    // A child that has the same connection.
    from_another_program(&theirs, b"other");
    let error = heard.read_exact(&mut read).unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::PermissionDenied);
    heard.write_all(b"bye").unwrap();
    (&theirs).read_exact(&mut [0; 3]).unwrap();
    drop(theirs);
    assert_eq!(heard.read(&mut read).unwrap(), 0);
}

#[test]
fn a_request_that_is_too_new_gets_an_answer() {
    let keys = Fake::with_content();
    let (folder, _program) = talk(&keys, Role::Program);
    let stream = UnixStream::connect(folder.path().join("owner")).unwrap();
    door::greet_back(&stream, false).unwrap();
    (&stream)
        .write_all(&as_message(
            &serde_json::json!({ "dance": { "with": "me" } }),
        ))
        .unwrap();
    let answer = door::receive::<Result<Reply, Refusal>>(&stream, 1000)
        .unwrap()
        .unwrap()
        .0;
    assert_eq!(answer, Err(Refusal::NotKnown));
    door::send(&stream, &Request::Status, &[]).unwrap();
    let answer = door::receive::<Result<Reply, Refusal>>(&stream, 1000)
        .unwrap()
        .unwrap()
        .0;
    assert!(matches!(answer, Ok(Reply::Status(_))));
    let newer: Refusal = serde_json::from_str("{\"on-strike\":{\"until\":3}}").unwrap();
    assert!(matches!(newer, Refusal::Other(_)));
}

#[test]
fn programs_cant_take_all_places() {
    let keys = Fake::with_content();
    let folder = tempfile::tempdir().unwrap();
    let (theirs, ours) = (folder.path().join("a"), folder.path().join("b"));
    keys.serve(&theirs, Role::Program).unwrap();
    keys.serve(&ours, Role::Window).unwrap();
    let mut many: Vec<Client> = (0..64).map(|_| Client::at(&theirs).unwrap()).collect();
    assert_eq!(Client::at(&theirs).unwrap_err(), Refusal::NotThere);
    Client::at(&ours).unwrap().status().unwrap();
    many.pop();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while Client::at(&theirs).is_err() {
        assert!(
            std::time::Instant::now() < deadline,
            "a place gets free again"
        );
    }
}

#[test]
fn passwords_of_apps_stay_open_behind_the_lock_screen() {
    let keys = Fake::with_content();
    let program = fake::asker(Role::Program);
    let apps = keys.apps().unwrap();
    assert_eq!(apps.len(), 3);
    let ids: Vec<Id> = apps.iter().map(|app| app.row.id.clone()).collect();
    keys.set_state(State::Locked);
    let refresh = vec![("saved".to_owned(), Some(Secret::new("new")))];
    keys.change(
        &program,
        &ids[2],
        refresh,
        &Use::Change { fields: Vec::new() },
    )
    .unwrap();
    // Several passwords of one app are one question.
    let what = Use::AppPassword {
        of: "chromium".into(),
        label: "Chromium Safe Storage".into(),
        stays: false,
    };
    keys.will_say(Answer::Until);
    assert_eq!(keys.use_apps(&program, &ids[..2], &what).unwrap().len(), 2);
    keys.use_apps(&program, &ids[..1], &what).unwrap();
    assert_eq!(keys.asked().len(), 1);
    // Everything else is closed for whoever stands behind the socket, too.
    let bank = "0".repeat(26) + "d03a0d";
    let bank = Id::parse(&bank).unwrap();
    let fill = Use::Fill {
        site: "bank.example".into(),
    };
    assert_eq!(
        keys.click(&program, &bank, &fill, &["password"]),
        Err(Refusal::Locked)
    );
    assert!(matches!(keys.details(&bank), Err(Refusal::Locked)));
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
            since: None,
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

#[test]
fn an_app_in_a_room_has_one_key_and_only_the_portal_brings_it() {
    let folder = tempfile::tempdir().unwrap();
    let keys = Fake::new();
    let at = |role: Role| {
        let socket = folder.path().join(format!("{role:?}"));
        keys.serve(&socket, role).unwrap();
        Client::at(&socket).unwrap()
    };
    let mut portal = at(Role::Portal);
    let signal = portal.room_key("org.signal.Signal").unwrap();
    assert_eq!(signal.len(), 64);
    // It stays the same while the screen is locked.
    keys.set_state(State::Locked);
    assert_eq!(portal.room_key("org.signal.Signal").unwrap(), signal);
    assert_ne!(portal.room_key("firefox").unwrap(), signal);
    assert_eq!(keys.apps().unwrap().len(), 2);
    assert_eq!(portal.room_key(""), Err(Refusal::NotForYou));
    // Its log has when a key was made, and not each use.
    assert_eq!(keys.logged().len(), 2);
    let shown = format!("{:?}{:?}", keys.logged(), keys.apps());
    assert!(!shown.contains(&BASE64_STANDARD.encode(&*signal)));

    for role in [Role::Program, Role::Window, Role::Typed, Role::Carrier] {
        let refused = at(role).room_key("org.signal.Signal");
        assert_eq!(refused, Err(Refusal::NotForYou), "{role:?}");
    }
    keys.set_apps_open(false);
    keys.set_state(State::New);
    assert_eq!(portal.room_key("org.signal.Signal"), Err(Refusal::Locked));
}
