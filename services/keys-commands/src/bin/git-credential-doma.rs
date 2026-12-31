//! Git starts it as `helper = doma` when a server wants a password over https. See `crates/key-programs/src/credential.rs`.

use std::io::{stdin, stdout};
use std::process::ExitCode;

fn main() -> ExitCode {
    doma_key_programs::keep_out();
    let words: Vec<String> = std::env::args().skip(1).collect();
    if words.is_empty() {
        eprintln!("Git starts this program by itself.");
        return ExitCode::from(2);
    }
    let done = doma_key_programs::credential::answer(
        &words,
        stdin().lock(),
        stdout().lock(),
        doma_keys::Client::connect,
    );
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(why) => {
            eprintln!("Doma Keys: {why}");
            ExitCode::FAILURE
        }
    }
}
