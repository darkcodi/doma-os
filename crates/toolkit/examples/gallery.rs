//! Every control the toolkit has, in one window, and the History window of the design to see them at work.
//!
//! ```sh
//! cargo run -p doma-toolkit --example gallery                    # in a window
//! cargo run -p doma-toolkit --example gallery -- pictures 1.5    # as PNG files in a folder, at 150%
//! ```
//!
//! A new control gets a line here. `tests/gallery.rs` walks through all of them and checks that each has an ID, a role
//! and a name.

#[path = "../tests/gallery/show.rs"]
mod show;

use doma_toolkit::*;

fn main() -> std::process::ExitCode {
    let mut args = std::env::args().skip(1);
    let Some(folder) = args.next() else {
        return run(show::APP, show::Gallery::new);
    };
    let scale = args
        .next()
        .and_then(|scale| scale.parse().ok())
        .unwrap_or(1.0);
    match pictures(&folder, scale) {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(problem) => {
            eprintln!("The pictures can't be written to {folder}: {problem}");
            std::process::ExitCode::FAILURE
        }
    }
}

fn pictures(folder: &str, scale: f32) -> std::io::Result<()> {
    std::fs::create_dir_all(folder)?;
    let folder = std::path::Path::new(folder);
    let start = serde_json::Value::Null;
    let mut app = Harness::with(show::APP, scale, start, Vec::new(), show::Gallery::new);
    for window in ["controls", "history", "forms", "arranged", "shelf"] {
        write_png(
            &app.picture_of(window),
            folder.join(format!("{window}.png")),
        )?;
    }
    app.activate_window("controls");
    app.click("gallery.menu.edit");
    app.hover("gallery.copy");
    app.save_picture(folder.join("menu.png"))
}
