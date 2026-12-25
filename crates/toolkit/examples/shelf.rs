//! A list with groups and columns, an icon view and a tree, in one window. Things can be dragged between them.
//!
//! ```sh
//! cargo run -p doma-toolkit --example shelf                  # in a window
//! cargo run -p doma-toolkit --example shelf -- shelf.png     # as a picture
//! ```

#[path = "../tests/gallery/shelf.rs"]
mod shelf;

use doma_toolkit::*;
use shelf::{APP, Shelf};

fn main() -> std::process::ExitCode {
    let Some(path) = std::env::args()
        .nth(1)
        .filter(|path| path.ends_with(".png"))
    else {
        return run(APP, Shelf::new);
    };
    match Harness::new(APP, Shelf::new).save_picture(&path) {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(problem) => {
            eprintln!("The picture can't be written to {path}: {problem}");
            std::process::ExitCode::FAILURE
        }
    }
}
