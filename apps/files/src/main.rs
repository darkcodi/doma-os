//! Files: spatial folders, and what survives a reboot.
//!
//! ```text
//! doma-files [FOLDER or FILE]…
//! doma-files --desktop
//! ```
//!
//! The second one is a part of the session: it shows the wallpaper and the icons on it.
//!
//! There is one Files in a session. A second one hands over what it should open, and ends.

use doma_files::home::Home;
use doma_files::outside::bus::{Claim, claim};
use doma_files::view::{APP, DESKTOP, FilesApp, RealWorld};
use std::path::PathBuf;
use std::process::ExitCode;

fn main() -> ExitCode {
    let names: Vec<String> = std::env::args().skip(1).collect();
    let names: Vec<String> = names.iter().map(|name| absolute(name)).collect();
    let desktop = names.iter().any(|name| name == DESKTOP);
    let Some(home) = home() else {
        eprintln!("Files can't start, because HOME doesn't name your home folder.");
        return ExitCode::FAILURE;
    };
    // Kept for as long as Files runs: with the connection, the name on the bus would go.
    let (connection, calls) = {
        let _runtime = doma_toolkit::enter_runtime();
        match tokio::runtime::Handle::current().block_on(claim(&names, desktop)) {
            Claim::First(connection, calls) => (Some(connection), Some(calls)),
            Claim::HandedOver => return ExitCode::SUCCESS,
            Claim::Alone => (None, None),
        }
    };
    let code = doma_toolkit::run(APP, move |mut start, cx| {
        start.args = names;
        FilesApp::new(home.clone(), RealWorld::new(home.clone(), calls), start, cx)
    });
    drop(connection);
    code
}

fn home() -> Option<Home> {
    let home = PathBuf::from(std::env::var_os("HOME")?);
    // Links on the way would make the same folder look like two.
    let home = std::fs::canonicalize(&home).unwrap_or(home);
    home.is_absolute().then(|| Home::new(home))
}

/// The one that runs already is in another folder, so a name such as `notes.txt` would mean something else there.
fn absolute(name: &str) -> String {
    if name == DESKTOP || name.starts_with(['/', '~']) || name.contains("://") {
        return name.into();
    }
    match std::env::current_dir() {
        Ok(folder) => folder.join(name).to_string_lossy().into_owned(),
        Err(_) => name.into(),
    }
}
