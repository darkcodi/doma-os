//! Earlier versions of a file, to look at or to put somewhere else.

use std::fs::{self, DirBuilder, OpenOptions};
use std::io::{ErrorKind, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;

/// The program with the windows that open and save files.
const DIALOGS: &str = "doma-portal";

/// Puts a version into memory, where only the owner can read it and nobody takes it for the file itself: it can't be
/// changed. It is gone when the owner signs out.
pub fn to_look_at(path: &str, version: &str, bytes: &[u8]) -> Result<PathBuf, String> {
    let name = path.rsplit('/').next().unwrap_or(path);
    let runtime = std::env::var_os("XDG_RUNTIME_DIR").ok_or("there is no place for it")?;
    let letters = version.chars().filter(char::is_ascii_alphanumeric);
    let folder = PathBuf::from(runtime)
        .join("doma/earlier")
        .join(letters.take(12).collect::<String>());
    let mut make = DirBuilder::new();
    make.recursive(true).mode(0o700);
    make.create(&folder).map_err(|why| why.to_string())?;
    let file = folder.join(name);
    match fs::remove_file(&file) {
        Err(why) if why.kind() != ErrorKind::NotFound => return Err(why.to_string()),
        _ => {}
    }
    write(&file, bytes, 0o400)?;
    Ok(file)
}

/// Writes a version to the place that the owner has chosen. The window has asked already whether to replace a file.
pub fn put(to: &Path, bytes: &[u8]) -> Result<(), String> {
    let name = to.file_name().unwrap_or_default().to_string_lossy();
    let new = to.with_file_name(format!(".{name}.{}.new", std::process::id()));
    let done = write(&new, bytes, 0o600)
        .and_then(|()| fs::rename(&new, to).map_err(|why| why.to_string()));
    if done.is_err() {
        // Half a file is worth nothing.
        let _ = fs::remove_file(&new);
    }
    done
}

fn write(file: &Path, bytes: &[u8], mode: u32) -> Result<(), String> {
    let mut to = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(mode)
        .open(file)
        .map_err(|why| why.to_string())?;
    to.write_all(bytes).map_err(|why| why.to_string())
}

/// Shows the window that saves files. `None` if the owner has changed their mind.
pub async fn ask_where(path: &str) -> Result<Option<PathBuf>, String> {
    let program = doma_beside::program().map_err(|why| why.to_string())?;
    let name = path.rsplit('/').next().unwrap_or(path);
    let question = serde_json::json!({
        "dialog": "files",
        "asking": { "id": "explorer", "name": "Doma Explorer" },
        "title": "Copy an earlier version",
        "purpose": { "save": { "name": name } },
    });
    let mut window = Command::new(program.with_file_name(DIALOGS))
        .arg("dialog")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|why| format!("the window that asks where didn't start: {why}"))?;
    let gone = || "the window that asks where has ended".to_string();
    let (mut to, mut from) = window
        .stdin
        .take()
        .zip(window.stdout.take())
        .ok_or_else(gone)?;
    let line = format!("{question}\n");
    to.write_all(line.as_bytes()).await.map_err(|_| gone())?;
    drop(to);
    let mut answer = String::new();
    from.read_to_string(&mut answer).await.map_err(|_| gone())?;
    let answer: serde_json::Value = serde_json::from_str(&answer).map_err(|_| gone())?;
    let file = answer["files"].get(0).and_then(|file| file.as_str());
    Ok(file.map(crate::home::from_address))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_version_replaces_a_file_as_a_whole() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("notes.txt");
        fs::write(&file, "new and longer").unwrap();
        put(&file, b"old").unwrap();
        assert_eq!(fs::read(&file).unwrap(), b"old");
        assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 1);
        assert!(put(Path::new("/nowhere/a.txt"), b"old").is_err());
    }
}
