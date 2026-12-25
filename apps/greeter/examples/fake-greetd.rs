//! `fake-greetd SOCKET`: a login service for virtual screens. The password is `amber`, and `tests/common/mod.rs` lists others
//! that make it behave badly. With `SOCKET -- PROGRAM…` it runs a program with `GREETD_SOCK` set and ends with it.

#[path = "../tests/common/mod.rs"]
mod common;

use std::path::PathBuf;
use std::process::ExitCode;

fn main() -> ExitCode {
    let mut arguments = std::env::args_os().skip(1);
    let Some(socket) = arguments.next().map(PathBuf::from) else {
        eprintln!("fake-greetd SOCKET [-- PROGRAM…]");
        return ExitCode::from(2);
    };
    let _ = std::fs::remove_file(&socket);
    let asked = match common::serve(&socket) {
        Ok(asked) => asked,
        Err(e) => {
            eprintln!("{} can't be opened: {e}", socket.display());
            return ExitCode::FAILURE;
        }
    };
    let program: Vec<_> = arguments.skip_while(|argument| argument == "--").collect();
    let Some((program, rest)) = program.split_first() else {
        loop {
            std::thread::park();
        }
    };
    let ended = std::process::Command::new(program)
        .args(rest)
        .env("GREETD_SOCK", &socket)
        .status();
    let _ = std::fs::remove_file(&socket);
    for request in asked.lock().expect("no thread has panicked").iter() {
        println!("{request}");
    }
    match ended {
        Ok(status) if status.success() => ExitCode::SUCCESS,
        _ => ExitCode::FAILURE,
    }
}
