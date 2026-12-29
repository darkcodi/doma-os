//! Programs and links in a whole room, made by the real `doma-room`. `programs.rs` and `outside.rs` try each part by itself.

mod common;

use common::Computer;
use doma_permissions::{App, From, Kind, Level, Program, Request, Verdict};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

fn program(name: &str) -> PathBuf {
    let path = std::env::var_os("PATH").unwrap();
    let mut all = std::env::split_paths(&path).map(|folder| folder.join(name));
    all.find(|path| path.exists()).unwrap()
}

/// Which app was opened, and with what.
type Opened = Arc<Mutex<Vec<(String, Vec<String>)>>>;

#[derive(Default)]
struct Session(Opened);

#[zbus::interface(name = "os.doma.Session1")]
impl Session {
    fn open(&self, app: String, files: Vec<String>, _token: String) -> u32 {
        self.0.lock().unwrap().push((app, files));
        1
    }
}

fn answer(program: &str, from: From, answer: Level) -> Program {
    Program {
        program: program.into(),
        from,
        answer: Some(answer),
        last_started: None,
        until_closed: false,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_room_asks_for_programs_and_brings_them() {
    let Some(computer) = Computer::new().await else {
        return;
    };
    computer.said.lock().unwrap().answer = Some(Verdict::Yes);
    // The app is a shell, so it brings only itself. The rest comes from outside.
    let script = "echo path=$PATH; echo jq=$(echo '[1,2]' | jq -c 'map(.+1)'); echo again=$(jq -n 3); \
        sudo -n true; echo sudo=$?; echo tmp=$(cd /tmp; echo 7 > x; jq . x); /run/doma-room/programs/doma-room inside; echo starter=$?; \
        if command -v systemd-run; then systemd-run true; else echo other=way; fi";
    let room = computer.run("film", &[], &program("bash"), &["-c", script]);
    let (said, code) = room.end().await;
    let expected = [
        ("jq", "[2,3]"),
        ("again", "3"),
        ("sudo", "127"),
        ("tmp", "7"),
        ("starter", "126"),
        ("other", "way"),
    ];
    for (name, value) in expected {
        assert_eq!(said[name], value, "{name}: {said:?}");
    }
    assert_eq!(code, 0);
    let asked = &computer.said.lock().unwrap().asked;
    let jq = |request: &&Request| matches!(request, Request::Program { program, from: From::YourApps, .. } if program == "jq");
    assert!(asked.iter().any(|request| jq(&request)), "{asked:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_no_of_the_owner_covers_the_program() {
    let Some(computer) = Computer::new().await else {
        return;
    };
    let git = program("git").canonicalize().unwrap();
    computer.said.lock().unwrap().app = App {
        programs: vec![
            answer("git-shell", From::App, Level::No),
            answer("jq", From::YourApps, Level::No),
        ],
        levels: [(Kind::Programs, Level::Ask)].into(),
        ..App::default()
    };
    // `git` starts another program of its own package as an alias, and that one shows what is in the room.
    let shell = git.with_file_name("git-shell");
    let alias = format!(
        "alias.x=![ -s {0} ] && echo size=full || echo size=empty; {0} -c x; echo end=$?; jq --version; echo jq=$?; :",
        shell.display()
    );
    let room = computer.run("film", &[], &git, &["-c", &alias, "x"]);
    let (said, _) = room.end().await;
    assert_eq!(said.get("end").map(String::as_str), Some("126"), "{said:?}");
    assert_eq!([&said["size"], &said["jq"]], ["empty", "126"]);
    assert!(computer.said.lock().unwrap().asked.iter().all(|request| {
        !matches!(request, Request::Program { program, .. } if program == "git-shell" || program == "jq")
    }));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_link_goes_through_the_session() {
    let Some(computer) = Computer::new().await else {
        return;
    };
    computer.said.lock().unwrap().answer = Some(Verdict::Yes);
    let apps = computer.home().join(".local/share/applications");
    std::fs::create_dir_all(&apps).unwrap();
    std::fs::write(
        apps.join("browser.desktop"),
        "[Desktop Entry]\nName=Browser\nMimeType=x-scheme-handler/https;text/plain;\n",
    )
    .unwrap();
    // Whatever is installed on the computer that runs this.
    let config = computer.home().join(".config");
    std::fs::create_dir_all(&config).unwrap();
    let chosen = "[Default Applications]\nx-scheme-handler/https=browser.desktop\ntext/plain=browser.desktop\n";
    std::fs::write(config.join("mimeapps.list"), chosen).unwrap();
    let session = Session::default();
    let opened = session.0.clone();
    let _bus = zbus::connection::Builder::address(computer.bus.address.as_str())
        .serve_at("/os/doma/Session", session)
        .name("os.doma.Session")
        .build()
        .await
        .unwrap();
    std::fs::write(computer.home().join("letter.txt"), "x").unwrap();
    let script = "xdg-open https://a.example/; echo link=$?; echo hi > ~/.cache/own.txt; xdg-open ~/.cache/own.txt; echo own=$?; \
        xdg-open ~/letter.txt; echo letter=$?; xdg-open ~/.ssh/id; echo key=$?; \
        cat /run/doma-room/share/applications/mimeapps.list | grep https";
    let room = computer.run("film", &[], &program("bash"), &["-c", script]);
    let (said, _) = room.end().await;
    for (name, value) in [
        ("link", "0"),
        ("own", "0"),
        ("letter", "0"),
        ("key", "4"),
        ("x-scheme-handler/https", "doma-open.desktop;"),
    ] {
        assert_eq!(said[name], value, "{name}: {said:?}");
    }
    let letter = computer.home().join("letter.txt").display().to_string();
    let opened = opened.lock().unwrap();
    let one = |file: &str| ("browser".to_owned(), vec![file.to_owned()]);
    assert_eq!(
        [&opened[0], &opened[2]],
        [&one("https://a.example/"), &one(&letter)]
    );
    // Nobody else sees the home folder of the app, so the browser gets a copy.
    let copy = PathBuf::from(&opened[1].1[0]);
    assert!(
        copy.starts_with(computer.runtime().join("doma/opened")),
        "{copy:?}"
    );
    assert_eq!(std::fs::read_to_string(copy).unwrap(), "hi\n");
    let asked = &computer.said.lock().unwrap().asked;
    assert!(
        asked
            .iter()
            .any(|request| matches!(request, Request::Open { with, .. } if with == "browser")),
        "{asked:?}"
    );
}
