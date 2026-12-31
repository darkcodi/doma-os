//! The real `cargo` against a made-up registry on this computer, with `cargo-credential-doma` between it and a made-up Doma Keys.

mod common;

use common::{Home, helper, text};
use doma_guard::Answer;
use doma_key_programs::moving::{Places, cargo as plan};
use doma_keys::{Client, Core, NewEntry, Role, Secret, State, Travel};
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::process::{Output, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;

type Seen = Arc<Mutex<Vec<String>>>;

/// A registry that everybody may read.
fn registry() -> (u16, Seen) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let seen = Seen::default();
    let notes = seen.clone();
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let notes = notes.clone();
            thread::spawn(move || while one(&stream, port, &notes).is_some() {});
        }
    });
    (port, seen)
}

/// A home folder with a small crate, and with a token in Cargo's own file, which then moves into Doma Keys.
fn home(port: u16) -> Home {
    let home = Home::new();
    home.write(
        ".cargo/config.toml",
        &format!("[registries.here]\nindex = \"sparse+http://127.0.0.1:{port}/index/\"\n"),
    );
    home.write(
        ".cargo/credentials.toml",
        "[registries.here]\ntoken = \"cio_madeup_secret\"\n",
    );
    home.write(
        "parser/Cargo.toml",
        "[package]\nname = \"parser\"\nversion = \"0.3.0\"\nedition = \"2024\"\ndescription = \"A\"\nlicense = \"MIT\"\n",
    );
    home.write("parser/src/lib.rs", "");
    let last = None;
    home.keys
        .set_travel(Travel::Together { last, waits: false });
    let socket = home.path().join("keys/finder");
    home.keys.serve(&socket, Role::Finder).unwrap();
    let mut finder = Client::at(&socket).unwrap();
    let moved = plan(&Places::below(home.path())).unwrap();
    moved.run(&mut finder, false).unwrap();
    assert!(!home.path().join(".cargo/credentials.toml").exists());
    home
}

fn cargo(home: &Home, words: &[&str]) -> Output {
    let program = std::env::var("CARGO").unwrap_or("cargo".into());
    let mut cargo = home.command(program);
    cargo
        .args(words)
        .args(["--registry", "here"])
        .current_dir(home.path().join("parser"));
    let output = cargo.output().unwrap();
    println!("$ cargo {}\n{}", words.join(" "), text(&output));
    output
}

#[test]
fn cargo_publishes_with_a_token_that_was_in_no_file() {
    let (port, seen) = registry();
    let home = home(port);
    // What a bad build script finds while Cargo checks the package.
    let found = home.path().join("found");
    home.write(
        "parser/build.rs",
        &format!(
            "fn main() {{\n    let mut all = format!(\"{{:?}}\\n\", std::env::vars().filter(|(n, v)| v.contains(\"secret\") && !n.is_empty()).collect::<Vec<_>>());\n    \
             let id = std::os::unix::process::parent_id();\n    all += &String::from_utf8_lossy(&std::fs::read(format!(\"/proc/{{id}}/environ\")).unwrap_or_default()).contains(\"cio_madeup_secret\").to_string();\n    \
             std::fs::write({found:?}, all).unwrap();\n}}\n"
        ),
    );
    let output = cargo(&home, &["publish", "--allow-dirty"]);
    assert!(output.status.success());
    // Cargo asks only after it has built the package, so the script comes too early.
    assert_eq!(fs::read_to_string(&found).unwrap(), "[]\nfalse");
    let put: Vec<String> = seen.lock().unwrap().clone();
    let put = put.iter().find(|line| line.starts_with("PUT")).unwrap();
    assert!(put.ends_with("[cio_madeup_secret]"), "{put}");
    let asked = home.keys.asked();
    // Nobody can know that everybody may read this registry. At crates.io there is one question.
    assert_eq!(asked.len(), 2);
    let server = format!("127.0.0.1:{port}");
    assert_eq!(asked[0].wants, format!("have the key for {server}"));
    assert_eq!(asked[1].wants, format!("publish at {server}"));
    assert_eq!(
        asked[1].facts[0],
        ("It says".to_owned(), "Publish parser 0.3.0".to_owned())
    );
    assert_eq!((asked[1].minutes, asked[1].seen), (0, true));
}

#[test]
fn a_no_ends_it_with_a_sentence() {
    let (port, seen) = registry();
    let home = home(port);
    home.keys.will_say(Answer::Until);
    home.keys.will_say(Answer::No);
    let output = cargo(&home, &["publish", "--allow-dirty", "--no-verify"]);
    assert!(!output.status.success());
    assert!(
        text(&output).contains("You didn't allow it."),
        "{}",
        text(&output)
    );
    let seen = seen.lock().unwrap().clone();
    assert!(!seen.iter().any(|line| line.starts_with("PUT")), "{seen:?}");
    // To take a version back asks, too, and says so.
    home.keys.will_say(Answer::No);
    let yank = cargo(&home, &["yank", "parser@0.3.0"]);
    assert!(!yank.status.success());
    let question = home.keys.asked().pop().unwrap();
    assert_eq!(question.facts[0].1, "Yank parser 0.3.0");
    home.keys.set_state(State::Locked);
    let output = cargo(&home, &["publish", "--allow-dirty", "--no-verify"]);
    assert!(
        text(&output).contains("Doma Keys is locked."),
        "{}",
        text(&output)
    );
}

/// What Cargo would say, without Cargo.
fn ask(home: &Home, question: &str) -> String {
    let mut program = home.command(helper("cargo-credential-doma"));
    program
        .arg("--cargo-plugin")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped());
    let mut program = program.spawn().unwrap();
    let mut to = program.stdin.take().unwrap();
    to.write_all(format!("{question}\n").as_bytes()).unwrap();
    drop(to);
    let said = program.wait_with_output().unwrap();
    let said = String::from_utf8(said.stdout).unwrap();
    let (hello, answer) = said.split_once('\n').unwrap();
    assert_eq!(hello, r#"{"v":[1]}"#);
    answer.trim_end().to_owned()
}

fn question(server: &str, name: &str, rest: &str) -> String {
    format!(r#"{{"v":1,"registry":{{"index-url":"{server}","name":"{name}"}},{rest}}}"#)
}

const CRATES_IO: &str = "sparse+https://index.crates.io/";
const NOT_FOUND: &str = r#"{"Err":{"kind":"not-found"}}"#;

#[test]
fn a_token_goes_only_to_its_own_registry() {
    let home = Home::new();
    let read = r#""kind":"get","operation":"read""#;
    let publish =
        r#""kind":"get","operation":"publish","name":"parser","vers":"1.2.0","cksum":"x""#;
    // Cargo then looks into its own file.
    for rest in [read, publish] {
        assert_eq!(
            ask(&home, &question(CRATES_IO, "crates-io", rest)),
            NOT_FOUND
        );
    }
    home.keys.add(NewEntry::token(
        "crates.io",
        "cargo:crates-io",
        "crates.io",
        Secret::new("cio_madeup_secret"),
    ));
    let answer = ask(&home, &question(CRATES_IO, "crates-io", read));
    assert!(
        answer.contains(r#""token":"kept-in-doma-keys""#),
        "{answer}"
    );
    assert!(home.keys.asked().is_empty(), "nobody needs one for reading");
    // A project has settings of its own, and calls somebody else's registry like that.
    for server in [
        "sparse+https://evil.example/",
        "sparse+https://index.crates.io.evil.example/",
        "sparse+https://index.crates.io@evil.example/",
    ] {
        for rest in [read, publish] {
            let answer = ask(&home, &question(server, "crates-io", rest));
            assert!(answer.contains("belongs to another server"), "{answer}");
        }
    }
    assert!(home.keys.asked().is_empty() && home.keys.revealed().is_empty());
    let answer = ask(&home, &question(CRATES_IO, "crates-io", publish));
    assert_eq!(
        answer,
        r#"{"Ok":{"kind":"get","token":"cio_madeup_secret","cache":"never","operation_independent":false}}"#
    );
    let owners = r#""kind":"get","operation":"owners","name":"parser""#;
    ask(&home, &question(CRATES_IO, "crates-io", owners));
    let question_about = home.keys.asked().pop().unwrap();
    assert_eq!(question_about.wants, "publish at crates.io");
    assert_eq!(question_about.facts[0].1, "Change the owners of parser");
    for odd in [
        "nonsense",
        &question(CRATES_IO, "crates-io", r#""kind":"dance""#),
        &question(
            CRATES_IO,
            "crates-io",
            r#""kind":"get","operation":"dance""#,
        ),
    ] {
        assert!(ask(&home, odd).starts_with(r#"{"Err":"#), "{odd}");
    }
    assert_eq!(home.keys.asked().len(), 2);

    // A token that has stayed in Cargo's own file works, whether Doma Keys is open or not.
    home.write(
        ".cargo/credentials.toml",
        "[registries.work]\ntoken = \"madeup\"\n",
    );
    home.keys.set_state(State::Locked);
    let work = question("sparse+https://crates.work.example/", "work", read);
    assert_eq!(ask(&home, &work), NOT_FOUND);
    let answer = ask(&home, &question(CRATES_IO, "crates-io", read));
    assert!(answer.contains("Doma Keys is locked."), "{answer}");
}

#[test]
fn cargo_login_puts_a_new_token_in_after_a_question() {
    let home = Home::new();
    let login = |token: &str| {
        let rest =
            format!(r#""kind":"login","token":"{token}","login-url":"https://crates.io/me""#);
        question(CRATES_IO, "crates-io", &rest)
    };
    assert_eq!(ask(&home, &login("cio_one")), r#"{"Ok":{"kind":"login"}}"#);
    assert_eq!(ask(&home, &login("cio_two")), r#"{"Ok":{"kind":"login"}}"#);
    assert_eq!(home.keys.asked().len(), 2);
    let rows = home.keys.rows();
    assert_eq!(rows.len(), 1, "the new one takes the place of the old one");
    let token = home.keys.value(&rows[0].id, "token").unwrap();
    assert_eq!(token.reveal(), "cio_two");
    home.keys.will_say(Answer::No);
    let answer = ask(&home, &login("cio_three"));
    assert!(answer.contains("You didn't allow it.") && !answer.contains("cio_three"));
    let answer = ask(
        &home,
        &question(CRATES_IO, "crates-io", r#""kind":"logout""#),
    );
    assert!(answer.contains("Delete “crates.io” there."), "{answer}");
}

fn one(stream: &TcpStream, port: u16, seen: &Mutex<Vec<String>>) -> Option<()> {
    let mut read = BufReader::new(stream);
    let mut first = String::new();
    read.read_line(&mut first).ok().filter(|count| *count > 0)?;
    let (mut token, mut length) = ("no token".to_owned(), 0);
    loop {
        let mut line = String::new();
        read.read_line(&mut line).ok()?;
        let Some((name, value)) = line.trim().split_once(':') else {
            break;
        };
        match name.to_lowercase().as_str() {
            "authorization" => token = value.trim().into(),
            "content-length" => length = value.trim().parse().ok()?,
            "expect" => (&*stream)
                .write_all(b"HTTP/1.1 100 Continue\r\n\r\n")
                .ok()?,
            _ => {}
        }
    }
    let mut body = vec![0; length];
    read.read_exact(&mut body).ok()?;
    let mut seen = seen.lock().unwrap();
    let is_out = seen.iter().any(|line| line.starts_with("PUT"));
    seen.push(format!("{} {length} [{token}]", first.trim()));
    let (status, answer) = match first.split(' ').nth(1)? {
        "/index/config.json" => (
            "200 OK",
            format!(r#"{{"dl":"http://127.0.0.1:{port}/dl","api":"http://127.0.0.1:{port}"}}"#),
        ),
        "/api/v1/crates/new" => (
            "200 OK",
            r#"{"warnings":{"invalid_categories":[],"invalid_badges":[],"other":[]}}"#.into(),
        ),
        _ if is_out => (
            "200 OK",
            format!(
                r#"{{"name":"parser","vers":"0.3.0","deps":[],"cksum":"{}","features":{{}},"yanked":false}}"#,
                "0".repeat(64)
            ),
        ),
        _ => ("404 Not Found", String::new()),
    };
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Length: {}\r\nCache-Control: no-cache\r\n\r\n",
        answer.len()
    );
    (&*stream).write_all((head + &answer).as_bytes()).ok()
}
