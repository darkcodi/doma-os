//! A made-up Doma Keys to try by hand. Never with real keys: it keeps them in memory, and says everything aloud.
//!
//! ```sh
//! try serve FOLDER [yes|once|no] [keys] [seconds]   # FOLDER/ssh and FOLDER/gh, until Enter
//! try --cargo-plugin                                # A credential provider, as Cargo calls it. Says on stderr what it was asked
//! try run NAME=value ... -- command
//! ```

use doma_key_programs::fake::{Answer, Desk};
use doma_key_programs::github::Way;
use doma_key_programs::keys::Key;
use doma_key_programs::{cargo, run};
use std::path::Path;
use std::process::{Command, exit};
use std::time::Duration;
use zeroize::Zeroizing;

fn main() {
    let words: Vec<String> = std::env::args().skip(1).collect();
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    match words.as_slice() {
        ["serve", folder, rest @ ..] => serve(Path::new(folder), rest),
        ["--cargo-plugin", ..] => {
            let token = |registry: &cargo::Registry, what: &cargo::Use| {
                eprintln!("asked: {what:?} at {}", registry.index);
                if matches!(what, cargo::Use::Read) {
                    return Some(Zeroizing::new("kept-in-doma-keys".into()));
                }
                let token = std::fs::read_to_string(std::env::var_os("TRY_TOKEN_FILE")?).ok()?;
                Some(Zeroizing::new(token))
            };
            cargo::answer(std::io::stdin().lock(), std::io::stdout(), token).unwrap();
        }
        ["run", rest @ ..] => {
            let end = rest
                .iter()
                .position(|word| *word == "--")
                .expect("-- before the command");
            let value = |word: &&str| {
                word.split_once('=')
                    .map(|(n, v)| (n.to_owned(), Zeroizing::new(v.to_owned())))
            };
            let values = rest[..end].iter().filter_map(value).collect();
            let mut command = Command::new(rest[end + 1]);
            command.args(&rest[end + 2..]);
            exit(run::run(command, &values).unwrap());
        }
        _ => panic!("serve, cargo or run"),
    }
}

fn serve(folder: &Path, rest: &[&str]) {
    let answer = match rest.first() {
        Some(&"no") => Answer::No,
        Some(&"once") => Answer::Once,
        _ => Answer::ForAWhile,
    };
    let count = rest
        .get(1)
        .and_then(|count| count.parse().ok())
        .unwrap_or(1);
    let seconds = rest
        .get(2)
        .and_then(|seconds| seconds.parse().ok())
        .unwrap_or(0);
    let desk = Desk::new(move |sentence| {
        eprintln!("asked: {sentence}");
        std::thread::sleep(Duration::from_secs(seconds));
        answer
    });
    desk.keys
        .lock()
        .unwrap()
        .extend((1..=count).map(|n| Key::new(&format!("key {n}")).unwrap()));
    let known =
        std::env::var_os("TRY_KNOWN_HOSTS").and_then(|path| std::fs::read_to_string(path).ok());
    *desk.known_hosts.lock().unwrap() = known.unwrap_or_default();
    let before = std::env::var("TRY_WAIT")
        .ok()
        .and_then(|wait| wait.parse().ok())
        .unwrap_or(0);
    *desk.wait.lock().unwrap() = Duration::from_secs(before);
    desk.agent(&folder.join("ssh"));
    let way = match std::env::var("TRY_GITHUB") {
        Ok(address) => Way::Test(address.parse().unwrap()),
        Err(_) => Way::internet().unwrap(),
    };
    desk.github(&folder.join("gh"), way);
    println!(
        "{}",
        desk.keys
            .lock()
            .unwrap()
            .first()
            .map(Key::line)
            .unwrap_or_default()
    );
    let _ = std::io::stdin().read_line(&mut String::new());
    for line in &*desk.log.lock().unwrap() {
        println!("{line}");
    }
}
