//! Asks Doma Keys something from the outside, as every program can. For the machine in `trial`.
//!
//! ```sh
//! ask status          # Open apps
//! ask lock
//! ask unlock amber    # What a program hears that tries a password
//! ask wait Open       # Until it is like that, at most 20 seconds
//! ask travel          # What it has to do with other computers
//! ```

use doma_keys::{Client, Event, Refusal, Request, Secret, Status};
use std::process::ExitCode;
use std::time::Duration;

fn words(status: &Status) -> String {
    let apps = if status.apps_open { "apps" } else { "no-apps" };
    let problem = match status.problem.is_empty() {
        true => String::new(),
        false => format!(" ({})", status.problem),
    };
    format!("{:?} {apps}{problem}", status.state)
}

fn main() -> ExitCode {
    let words_of_command: Vec<String> = std::env::args().skip(1).collect();
    let words_of_command: Vec<&str> = words_of_command.iter().map(String::as_str).collect();
    let answer = || -> Result<String, Refusal> {
        let mut keys = Client::connect()?;
        match words_of_command[..] {
            ["status"] => keys.status().map(|status| words(&status)),
            ["travel"] => keys.status().map(|status| format!("{:?}", status.travel)),
            ["lock"] => keys.ask(&Request::Lock).map(|_| "locked".into()),
            ["unlock", password] => {
                let status = keys.unlock(Secret::new(password))?;
                Ok(words(&status))
            }
            ["wait", state] => {
                std::thread::spawn(|| {
                    std::thread::sleep(Duration::from_secs(20));
                    println!("20 seconds are over");
                    std::process::exit(1);
                });
                for event in keys.watch()? {
                    if let Event::Status(status) = event
                        && format!("{:?}", status.state) == state
                    {
                        return Ok(words(&status));
                    }
                }
                Err(Refusal::NotThere)
            }
            _ => Err(Refusal::NotKnown),
        }
    };
    match answer() {
        Ok(text) => {
            println!("{text}");
            ExitCode::SUCCESS
        }
        Err(refusal) => {
            println!("{refusal}");
            ExitCode::FAILURE
        }
    }
}
