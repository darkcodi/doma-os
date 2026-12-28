//! Stands in for `doma-check-password` in tests and on virtual screens. The password is `amber`, until `fake-passwd` has changed
//! that of a virtual screen.
//!
//! It is also a part of the lock screen itself, but only in development builds.
//!
//! What it does depends on the first argument, or on the password itself, so that a test on a virtual screen can choose too:
//!
//! | Argument or password | It |
//! | --- | --- |
//! | | asks, and grants `amber` |
//! | `late` | answers after a second, so that the picture of waiting can be seen |
//! | `never` | never answers |
//! | `vanish` | ends in the middle |
//! | `code` | asks for a code after the password. It is `123456` |
//! | `reason` | says why it refuses |
//! | `crash` | says yes and then crashes |
//! | `garbage` | says something nobody knows |

use doma_lock::checker::FAKE;
use doma_lock::talk::{Answer, Say};
use std::io::Write;

pub fn main() {
    let argument = std::env::args().nth(1);
    let argument = argument.filter(|argument| !argument.is_empty() && argument != FAKE);
    say(&Say::Ask {
        text: "Password: ".into(),
        hidden: true,
    });
    let password = answer();
    let what = argument.as_deref().unwrap_or(&password);
    match what {
        "late" => std::thread::sleep(std::time::Duration::from_secs(1)),
        "never" => loop {
            std::thread::park();
        },
        "vanish" => return,
        "garbage" => {
            println!("yes, let them in");
            return;
        }
        "crash" => {
            say(&Say::Granted);
            std::process::abort();
        }
        "reason" => say(&Say::Tell {
            text: "The account is locked for 10 minutes.".into(),
            wrong: true,
        }),
        "code" => {
            say(&Say::Ask {
                text: "Verification code: ".into(),
                hidden: false,
            });
            if answer() == "123456" {
                grant();
            }
        }
        _ => {}
    }
    let runtime = std::env::var_os("XDG_RUNTIME_DIR").unwrap_or_default();
    let changed = std::path::Path::new(&runtime).join("doma-fake-password");
    let counts = std::fs::read_to_string(changed).unwrap_or_else(|_| "amber".into());
    if password == counts {
        grant();
    }
    say(&Say::Denied);
    std::process::exit(1);
}

fn grant() -> ! {
    say(&Say::Granted);
    std::process::exit(0);
}

fn say(say: &Say) {
    println!("{}", serde_json::to_string(say).expect("text"));
    let _ = std::io::stdout().flush();
}

fn answer() -> String {
    let mut line = String::new();
    if std::io::stdin().read_line(&mut line).unwrap_or(0) == 0 {
        std::process::exit(1);
    }
    let mut answer: Answer = serde_json::from_str(&line).expect("an answer");
    std::mem::take(&mut answer.answer)
}
