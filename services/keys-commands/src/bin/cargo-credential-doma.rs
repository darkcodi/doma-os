//! Cargo starts it by this name when it needs a token, and talks to it in lines of JSON. See `crates/key-programs/src/cargo.rs`.

use std::io::{stdin, stdout};
use std::process::ExitCode;

fn main() -> ExitCode {
    if std::env::args().nth(1).as_deref() != Some("--cargo-plugin") {
        eprintln!("Cargo starts this program by itself, such as with “cargo publish”.");
        return ExitCode::from(2);
    }
    doma_key_programs::keep_out();
    let done = doma_key_programs::cargo::answer(
        stdin().lock(),
        stdout().lock(),
        doma_keys::Client::connect,
    );
    match done {
        Ok(()) => ExitCode::SUCCESS,
        // Cargo has ended.
        Err(_) => ExitCode::FAILURE,
    }
}
