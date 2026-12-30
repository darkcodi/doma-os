//! Writes a home folder with keys that open nothing, to look at the window with: `home FOLDER` has the four of the approved picture, and
//! `home FOLDER all` one of every kind.

use doma_loose_keys::fake;
use std::path::PathBuf;
use std::time::{Duration, SystemTime};

const DAY: u64 = 24 * 60 * 60;

fn main() -> std::io::Result<()> {
    let words: Vec<String> = std::env::args().skip(1).collect();
    let Some(folder) = words.first().map(PathBuf::from) else {
        eprintln!("Say which folder.");
        std::process::exit(2);
    };
    let shown = [
        (".cargo/credentials.toml", 28),
        ("Projects/shop/.env", 0),
        ("Downloads/shop-1f3c.json", 138),
        ("Backup/id_rsa", 1032),
    ];
    for (path, text) in fake::files() {
        let shown = shown.iter().find(|shown| shown.0 == path);
        if words.len() == 1 && shown.is_none() {
            continue;
        }
        fake::put(&folder, path, &text)?;
        let ago = Duration::from_secs(shown.map_or(3, |shown| shown.1) * DAY);
        let file = std::fs::File::options()
            .write(true)
            .open(folder.join(path))?;
        file.set_modified(SystemTime::now() - ago)?;
    }
    Ok(())
}
