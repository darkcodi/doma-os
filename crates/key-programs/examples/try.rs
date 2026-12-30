//! A made-up Doma Keys to try by hand. Never with real keys: it keeps them in memory, and says everything aloud.
//!
//! ```sh
//! try serve FOLDER [yes|once|no] [keys] [seconds]   # FOLDER/ssh, until Enter
//! ```

use doma_key_programs::fake::{Answer, Desk};
use doma_key_programs::keys::Key;
use std::path::Path;
use std::time::Duration;

fn main() {
    let words: Vec<String> = std::env::args().skip(1).collect();
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    match words.as_slice() {
        ["serve", folder, rest @ ..] => serve(Path::new(folder), rest),
        _ => panic!("serve"),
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
