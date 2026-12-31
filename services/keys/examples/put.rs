//! Puts an SSH key in, for the machine in `trial/ssh`: `put FILE NAME`. Under the name `doma`, and typed by the owner, it needs no question.

use doma_keys::{Client, NewEntry, Secret};
use std::process::ExitCode;

fn main() -> ExitCode {
    let words: Vec<String> = std::env::args().skip(1).collect();
    let [file, name] = &words[..] else {
        eprintln!("put FILE NAME");
        return ExitCode::from(2);
    };
    let text = std::fs::read_to_string(file).unwrap_or_default();
    let entry = NewEntry::ssh_key(name, Secret::new(text));
    match Client::connect().and_then(|mut keys| keys.keep(entry, false)) {
        Ok(kept) => {
            println!("{}", kept.public.unwrap_or_default());
            ExitCode::SUCCESS
        }
        Err(refusal) => {
            println!("{refusal}");
            ExitCode::FAILURE
        }
    }
}
