//! Solitaire. With `--seed NUMBER`, a new game begins with the deal of that number, and each one after it with the next. With
//! `--play "d o-p3 …"`, these moves are already done, as `game::Move` writes them.

use doma_solitaire::{APP, Solitaire};

fn main() -> std::process::ExitCode {
    doma_limits::give_up("solitaire");
    doma_toolkit::run_once(APP, Solitaire::new)
}
