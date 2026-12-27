//! Explorer: folders, and what survives a restart.
//!
//! ```text
//! doma-explorer [FOLDER or FILE]…
//! doma-explorer --desktop
//! ```
//!
//! The second one is a part of the session: it shows the wallpaper and the icons on it. With `--archive`, it is the helper that
//! Explorer starts for one archive, see [`archive`].
//!
//! There is one Explorer in a session. A second one hands over what it should open, and ends.

use doma_explorer::disk::archive;
use doma_explorer::home::Home;
use doma_explorer::outside::bus::hand_over;
use doma_explorer::view::{APP, DESKTOP, ExplorerApp, RealWorld};
use std::path::PathBuf;
use std::process::ExitCode;

fn main() -> ExitCode {
    let names: Vec<String> = std::env::args().skip(1).collect();
    if names.first().is_some_and(|name| name == archive::HELPER) {
        return archive::help();
    }
    let names: Vec<String> = names.iter().map(|name| absolute(name)).collect();
    let desktop = names.iter().any(|name| name == DESKTOP);
    let Some(home) = home() else {
        eprintln!("Explorer can't start, because HOME doesn't name your home folder.");
        return ExitCode::FAILURE;
    };
    if !desktop && is_told(&names) {
        return ExitCode::SUCCESS;
    }
    doma_toolkit::run(APP, move |mut start, cx| {
        start.args = names;
        ExplorerApp::new(home.clone(), RealWorld::new(home), start, cx)
    })
}

/// Whether another Explorer runs and opens this.
fn is_told(names: &[String]) -> bool {
    // A runtime for this moment only: the toolkit has to be the first to start threads that stay.
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build();
    runtime.is_ok_and(|runtime| runtime.block_on(hand_over(names)))
}

fn home() -> Option<Home> {
    let home = PathBuf::from(std::env::var_os("HOME")?);
    // Links on the way would make the same folder look like two.
    let home = std::fs::canonicalize(&home).unwrap_or(home);
    home.is_absolute().then(|| Home::new(home))
}

/// The one that runs already is in another folder, so a name such as `notes.txt` would mean something else there.
fn absolute(name: &str) -> String {
    let is_address = name.starts_with("doma:") || name.contains("://");
    if name == DESKTOP || is_address || name.starts_with(['/', '~']) {
        return name.into();
    }
    match std::env::current_dir() {
        Ok(folder) => folder.join(name).to_string_lossy().into_owned(),
        Err(_) => name.into(),
    }
}
