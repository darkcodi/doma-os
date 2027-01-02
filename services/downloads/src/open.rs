//! What a double click on a downloaded app does: the wizard that installs it takes over.

use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

const WIZARD: &str = "doma-app-wizard";

/// The wizard of this Doma build.
fn wizard() -> PathBuf {
    let beside = doma_beside::program().ok();
    let beside = beside.map(|program| program.with_file_name(WIZARD));
    beside
        .filter(|path| path.exists())
        .unwrap_or_else(|| WIZARD.into())
}

/// Returns only if it doesn't open, and says why.
pub fn open(file: &Path) -> String {
    let file = match file.canonicalize() {
        Ok(file) => file,
        Err(error) => return format!("The file can't be opened: {error}"),
    };
    if doma_downloads::kind_of(&file).is_none() {
        let name = file.file_name().unwrap_or_default().to_string_lossy();
        let why = doma_downloads::Error::Unknown;
        return format!("{name} can't be opened, because {why}.");
    }
    // It says itself what goes wrong from here on.
    let error = Command::new(wizard()).arg(&file).exec();
    format!("The wizard for apps doesn't start: {error}")
}
