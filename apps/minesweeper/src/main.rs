//! Minesweeper. With `--seed NUMBER`, the first game has the board of that number, and each one after it that of the next.

use doma_minesweeper::{APP, Minesweeper};

fn main() -> std::process::ExitCode {
    doma_limits::give_up("minesweeper");
    doma_toolkit::run_once(APP, Minesweeper::new)
}
