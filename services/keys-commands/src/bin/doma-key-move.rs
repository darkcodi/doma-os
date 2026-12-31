//! `doma keys move gh` starts it, because `doma` itself may not open the file of `gh`. See `crates/key-programs/src/mover.rs`.

use std::process::ExitCode;

fn main() -> ExitCode {
    // It has the token for a moment, and nobody may look at it there.
    let _ = rustix::process::set_dumpable_behavior(rustix::process::DumpableBehavior::NotDumpable);
    let words: Vec<String> = std::env::args().skip(1).collect();
    match doma_key_programs::mover::run(&words) {
        Ok(answer) => {
            println!("{answer}");
            ExitCode::SUCCESS
        }
        Err(why) => {
            eprintln!("{why}");
            ExitCode::from(2)
        }
    }
}
