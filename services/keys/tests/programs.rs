//! `gh`, `doma keys run` and the moves of tokens against the real service, with entries that are really sealed on the disk. Only the guard is
//! made up, and GitHub.

mod common;

use common::*;
use doma_guard::Answer;
use doma_key_programs::github::{self, Way};
use doma_key_programs::moving::{Failed, Places, Which, back, env, gh};
use doma_key_programs::run::{From, gather};
use doma_keys::{
    Asker, Client, Core, Refusal, Reply, Request, Role, Secret, State, WasIn, door, github as rules,
};
use doma_keys_service::service::Service;
use jiff::Timestamp;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};
use std::thread;

/// Answers at a socket of its own as `main.rs` does, and takes everybody there for this role.
fn door(service: &Arc<Service>, socket: &Path, role: Role) {
    let listener = UnixListener::bind(socket).unwrap();
    let core: Arc<dyn Core> = service.clone();
    let is = move |peer: &door::Peer| {
        let process = Some(peer.process());
        let known = doma_keys::fake::asker(role);
        Some(Asker { process, ..known })
    };
    thread::spawn(move || door::serve(listener, core, is));
}

/// Each request with its token.
fn made_up_github() -> (SocketAddr, Receiver<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let (send, seen) = channel();
    thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let lines = BufReader::new(stream.try_clone().unwrap()).lines();
            let lines: Vec<String> = lines
                .map_while(Result::ok)
                .take_while(|line| !line.is_empty())
                .collect();
            let token = lines.iter().find(|line| line.starts_with("authorization"));
            let _ = send.send(format!(
                "{} [{}]",
                lines[0],
                token.cloned().unwrap_or_default()
            ));
            let _ = stream.write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\n\r\n{}");
        }
    });
    (address, seen)
}

struct Owner {
    pc: Pc,
    service: Arc<Service>,
    home: tempfile::TempDir,
    places: Places,
}

impl Owner {
    fn new() -> Owner {
        let pc = Pc::new();
        let service = pc.service();
        sign_in(&service, "amber");
        let home = tempfile::tempdir().unwrap();
        Owner {
            places: Places::below(home.path()),
            pc,
            service,
            home,
        }
    }

    fn at(&self, file: &str) -> PathBuf {
        self.home.path().join(file)
    }

    fn client(&self, role: Role) -> Client {
        let socket = self.at(&format!("{role:?}"));
        door(&self.service, &socket, role);
        Client::at(&socket).unwrap()
    }
}

#[test]
fn a_token_moves_in_and_gh_goes_on_without_it() {
    let owner = Owner::new();
    let hosts = owner.at(".config/gh/hosts.yml");
    let text = "github.com:\n    oauth_token: gho_madeup_12345\n    user: sam\n";
    fs::create_dir_all(hosts.parent().unwrap()).unwrap();
    fs::write(&hosts, text).unwrap();
    let mut finder = owner.client(Role::Finder);
    let done = gh(&owner.places).unwrap().run(&mut finder, false).unwrap();
    // Nobody has typed the 24 words yet, so the file stays, and `gh` goes on with it.
    assert!(done.waits_for_words);
    assert_eq!(fs::read_to_string(&hosts).unwrap(), text);
    let asked = finder.compare(gh(&owner.places).unwrap().entries()[0].clone());
    assert!(asked.unwrap().is_same);
    // `doma hit` has to know which file it lay in until when, on this computer.
    let names = finder.names().unwrap();
    let was_in: Vec<&str> = names[0]
        .was_in
        .iter()
        .map(|was| was.file.as_str())
        .collect();
    assert_eq!(was_in, ["~/.config/gh/hosts.yml"]);
    assert!(names[0].was_in[0].still, "it is in both places");

    // The rest is as if they were.
    let (address, seen) = made_up_github();
    let way = Arc::new(Way::Test(address));
    let socket = owner.at("github");
    door(&owner.service, &socket, Role::GitHub);
    let say = |first: &str| {
        let (mut gh, ours) = UnixStream::pair().unwrap();
        let (way, socket) = (way.clone(), socket.clone());
        let serves = thread::spawn(move || {
            let service = github::Service::at(socket, &ours).unwrap();
            github::serve(&ours, &way, &service)
        });
        let request = format!(
            "{first} HTTP/1.1\r\nHost: api.github.com\r\nAuthorization: token kept-in-doma-keys\r\n\r\n"
        );
        gh.write_all(request.as_bytes()).unwrap();
        let mut heard = String::new();
        gh.read_to_string(&mut heard).unwrap();
        serves.join().unwrap().unwrap();
        heard
    };
    owner.pc.guard.will_say(Answer::No);
    assert!(say("GET /user").contains("You didn't allow it."));
    assert!(seen.try_recv().is_err());
    for _ in 0..3 {
        assert!(say("GET /user").starts_with("HTTP/1.1 200"));
        let got = seen.recv().unwrap();
        assert!(
            got.ends_with("[authorization: token gho_madeup_12345]"),
            "{got}"
        );
    }
    assert_eq!(
        owner.pc.guard.asked().len(),
        2,
        "one run of gh is one question"
    );
    for _ in 0..2 {
        say("POST /repos/sam/shop/keys");
    }
    let asked = owner.pc.guard.asked();
    assert_eq!(asked.len(), 4);
    assert_eq!(asked[3].wants, "change a key of sam/shop");
    owner.service.lock();
    assert!(say("DELETE /repos/sam/shop").contains("Doma Keys is locked."));
    owner.pc.never_shows("gho_madeup_12345");
}

/// A bad package in the days between the move and the 24 words could read the file. So `doma hit` counts from the moment when it was gone.
#[test]
fn a_key_counts_as_moved_when_it_has_left_its_file_and_not_when_doma_keys_has_it() {
    let owner = Owner::new();
    let text = "KEY=sk_madeup_12345\n";
    let (tray, shop) = (owner.at("tray/.env"), owner.at("shop/.env"));
    for file in [&tray, &shop] {
        fs::create_dir(file.parent().unwrap()).unwrap();
        fs::write(file, text).unwrap();
    }
    let mut finder = owner.client(Role::Finder);
    let mut moves = |file: &Path| {
        let plan = env(&owner.places, file, Which::All).unwrap();
        plan.run(&mut finder, false).unwrap()
    };
    let was_in = |service: &Arc<Service>| -> Vec<WasIn> {
        let rows = service.rows().into_iter();
        let mut all: Vec<WasIn> = rows.flat_map(|row| row.was_in).collect();
        all.sort_by(|a, b| b.file.cmp(&a.file));
        all
    };
    assert!(moves(&tray).waits_for_words && moves(&shop).waits_for_words);
    let before = Timestamp::now();
    let all = was_in(&owner.service);
    let files: Vec<&str> = all.iter().map(|was| was.file.as_str()).collect();
    assert_eq!(files, ["~/tray/.env", "~/shop/.env"]);
    assert!(all.iter().all(|was| was.still && was.until >= before));

    // Three days later the owner types the words, and moves one of them again.
    let words = Secret::from(doma_vault::RecoveryKey::generate().words());
    ask(&owner.service, Role::Window, Request::Words { words }).unwrap();
    let typed = Timestamp::now();
    assert!(!moves(&tray).waits_for_words);
    assert!(!fs::read_to_string(&tray).unwrap().contains("madeup"));
    let after = Timestamp::now();
    // Also after a restart of the service.
    owner.service.lock();
    assert_eq!(sign_in(&owner.service, "amber"), State::Open);
    let all = was_in(&owner.service);
    assert!(!all[0].still && all[1].still, "{all:?}");
    assert!((typed..=after).contains(&all[0].until), "{all:?}");

    // A bad package could say that a key was gone before it came.
    let gone = Request::LeftFile {
        id: None,
        file: "~/shop/.env".into(),
    };
    let mut program = owner.client(Role::Program);
    assert_eq!(program.ask(&gone), Err(Refusal::NotForYou));
    assert!(was_in(&owner.service)[1].still);
    // The owner has deleted it by hand, and `doma hit` has seen that.
    let mut typed = owner.client(Role::Typed);
    typed.left_file(None, "~/shop/.env").unwrap();
    typed.left_file(None, "~/nothing/.env").unwrap();
    let again = was_in(&owner.service);
    assert_eq!(again.len(), 2);
    assert_eq!(again[0], all[0], "that one was gone before");
    assert!(!again[1].still && again[1].until >= after);

    // It is there again with a key, so it counts again.
    fs::write(&tray, text).unwrap();
    let plan = env(&owner.places, &tray, Which::All).unwrap();
    finder.keep(plan.entries()[0].clone(), false).unwrap();
    assert!(was_in(&owner.service)[0].still);
}

#[test]
fn a_project_starts_with_what_was_in_its_file() {
    let owner = Owner::new();
    let file = owner.at("tray/.env");
    fs::create_dir(owner.at("tray")).unwrap();
    fs::write(&file, "KEY=sk_madeup_12345\nPORT=80\n").unwrap();
    let mut finder = owner.client(Role::Finder);
    let plan = env(&owner.places, &file, Which::All).unwrap();
    assert!(plan.run(&mut finder, false).unwrap().waits_for_words);

    let mut program = owner.client(Role::Program);
    let from = From {
        folder: owner.at("tray"),
        ..From::default()
    };
    owner.pc.guard.will_say(Answer::No);
    let no = gather(&mut program, &from, "cargo run");
    assert_eq!(no.unwrap_err().to_string(), "You didn't allow it.");
    let values = gather(&mut program, &from, "cargo run").unwrap();
    let values: Vec<(&str, &str)> = values
        .iter()
        .map(|(name, value)| (name.as_str(), value.reveal()))
        .collect();
    assert_eq!(values, [("KEY", "sk_madeup_12345"), ("PORT", "80")]);
    // With the references of the file it is the same.
    fs::write(&file, "MINE=doma://tray/KEY\n").unwrap();
    let values = gather(&mut program, &from, "cargo run").unwrap();
    assert_eq!((values.len(), values[0].0.as_str()), (1, "MINE"));

    // The window puts it back, also after a restart of the computer.
    let row = owner.service.rows().pop().unwrap();
    let details = owner.service.details(&row.id).unwrap();
    fs::remove_file(&file).unwrap();
    let value = |field: &str| {
        let show = Request::Show {
            id: row.id.clone(),
            field: field.into(),
            since: None,
            why: doma_keys::Reason::File,
        };
        match ask(&owner.service, Role::Window, show)? {
            Reply::Secret(value) => Ok(value),
            other => panic!("{other:?}"),
        }
    };
    let plan = back(&owner.places, &details, value).unwrap().unwrap();
    plan.write().unwrap();
    assert_eq!(
        fs::read_to_string(&file).unwrap(),
        "KEY=sk_madeup_12345\nPORT=80\n"
    );
    owner.pc.never_shows("sk_madeup_12345");
}

#[test]
fn nothing_moves_while_it_is_locked() {
    let owner = Owner::new();
    let hosts = owner.at(".config/gh/hosts.yml");
    fs::create_dir_all(hosts.parent().unwrap()).unwrap();
    fs::write(&hosts, "github.com:\n    oauth_token: gho_madeup_12345\n").unwrap();
    owner.service.lock();
    assert_eq!(owner.service.status().state, State::Locked);
    let mut finder = owner.client(Role::Finder);
    let plan = gh(&owner.places).unwrap();
    let why = plan.run(&mut finder, false).unwrap_err();
    assert!(matches!(why, Failed::Keys(Refusal::Locked)), "{why}");
    assert_eq!(plan.entries()[0].plain("from"), rules::TOKEN);
}
