//! Stands in for `passwd`, for the program that checks a password and for the service that stores one, in tests and on virtual
//! screens. It is also a part of the lock screen, but only in development builds.
//!
//! ```text
//! fake-passwd FILE            # Asks as passwd does. FILE has the password that counts, or it is `amber`
//! fake-passwd FILE MODE       # The same, with something that goes wrong
//! fake-passwd FILE check      # Speaks as doma-check-password does
//! fake-passwd FILE store      # Copies FILE to FILE.stored
//! ```
//!
//! | Mode | It |
//! | --- | --- |
//! | `short` | wants a longer password, and asks for it until nobody answers |
//! | `code` | asks for something else before |
//! | `never` | never says anything |
//! | `half` | makes the change and says that it didn't |
//! | `broken` | says yes, and what counts then is neither of the two. The next call is as usual |

use doma_lock::change::{FAKE_STORE, FAKE_SWAP};
use doma_lock::talk::{Answer, Say};
use std::io::Write;
use std::path::{Path, PathBuf};

pub fn main() {
    let mut arguments: Vec<String> = std::env::args().skip(1).collect();
    // On a virtual screen, the runtime folder belongs to the screen, and the file goes with it.
    let own = arguments.first().map(String::as_str);
    if let Some(part @ (FAKE_SWAP | FAKE_STORE)) = own {
        let mode = if part == FAKE_STORE { "store" } else { "" };
        arguments = vec![here().display().to_string(), mode.into()];
    }
    let file = PathBuf::from(arguments.first().expect("a file"));
    let mode = arguments.get(1).map_or("", String::as_str);
    match mode {
        "check" => check(&file),
        "store" => {
            let password = counts(&file);
            std::fs::write(file.with_extension("stored"), password).expect("written");
            return;
        }
        "never" => loop {
            std::thread::park();
        },
        "code" => drop(ask("Verification code: ")),
        _ => {}
    }
    println!("Changing password for ana.");
    let old = counts(&file);
    if ask("Current password: ") != old && old != "broken" {
        fail("");
    }
    let mut tries = 3;
    let new = loop {
        let new = ask("New password: ");
        if ask("Retype new password: ") != new {
            fail("Sorry, passwords do not match.");
        }
        if mode != "short" {
            break new;
        }
        eprintln!("You must choose a longer password.");
        tries -= 1;
        if tries == 0 {
            fail("");
        }
    };
    let new = match (mode, &*old) {
        ("broken", "amber") => "broken",
        _ => &new,
    };
    std::fs::write(&file, new).expect("written");
    if mode == "half" {
        fail("The place for the passwords of apps doesn't answer");
    }
    println!("passwd: password updated successfully");
}

/// Where the password of a virtual screen is.
pub fn here() -> PathBuf {
    let runtime = std::env::var_os("XDG_RUNTIME_DIR").unwrap_or_default();
    Path::new(&runtime).join("doma-fake-password")
}

pub fn counts(file: &Path) -> String {
    std::fs::read_to_string(file).unwrap_or_else(|_| "amber".into())
}

fn ask(prompt: &str) -> String {
    eprint!("{prompt}");
    let mut line = String::new();
    if std::io::stdin().read_line(&mut line).unwrap_or(0) == 0 {
        fail("");
    }
    line.trim_end_matches('\n').into()
}

fn fail(why: &str) -> ! {
    if !why.is_empty() {
        eprintln!("{why}");
    }
    eprintln!("passwd: Authentication token manipulation error\npasswd: password unchanged");
    std::process::exit(10);
}

fn check(file: &Path) -> ! {
    let say = |say: &Say| {
        println!("{}", serde_json::to_string(say).expect("text"));
        let _ = std::io::stdout().flush();
    };
    say(&Say::Ask {
        text: "Password: ".into(),
        hidden: true,
    });
    let mut line = String::new();
    let _ = std::io::stdin().read_line(&mut line);
    let mut answer: Answer = serde_json::from_str(&line).expect("an answer");
    if std::mem::take(&mut answer.answer) == counts(file) {
        say(&Say::Granted);
        std::process::exit(0);
    }
    say(&Say::Denied);
    std::process::exit(1);
}
