//! Apps that came as a file: an AppImage, a `.deb` or a `.rpm`. `doma-downloads` asks whether to open one in a VM, unpacks it and
//! says how it goes.

use std::path::Path;
use std::process::Stdio;
use tokio::process::Command;

/// The program of the same build that opens them.
const PROGRAM: &str = "doma-downloads";

/// Whether a file is one of these, by its bytes. Its name says nothing: an AppImage looks like any program, and a `.deb` like an
/// archive.
pub fn is_one(file: &Path) -> bool {
    // Opening a pipe would wait for somebody to write into it.
    file.metadata().is_ok_and(|meta| meta.is_file()) && doma_downloads::kind_of(file).is_some()
}

/// Nobody waits for it here, and it shows its own windows.
pub fn open(file: &Path) -> Result<(), String> {
    let program = doma_beside::program().map_err(|why| why.to_string())?;
    open_with(&program.with_file_name(PROGRAM), file)
}

fn open_with(program: &Path, file: &Path) -> Result<(), String> {
    let started = Command::new(program)
        .arg("open")
        .arg(file)
        .stdin(Stdio::null())
        .spawn();
    let mut started =
        started.map_err(|why| format!("the program that unpacks it didn't start: {why}"))?;
    tokio::spawn(async move {
        match started.wait().await {
            Ok(end) if !end.success() => tracing::warn!("{PROGRAM} ended with {end}"),
            Ok(_) => {}
            Err(why) => tracing::warn!("Nobody knows how {PROGRAM} ended: {why}"),
        }
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::time::Duration;

    #[test]
    fn the_bytes_say_what_it_is_and_not_the_name() {
        let folder = tempfile::tempdir().unwrap();
        let file = |name: &str, bytes: &[u8]| {
            let path = folder.path().join(name);
            fs::write(&path, bytes).unwrap();
            path
        };
        assert!(is_one(&file("notes.txt", b"!<arch>\ndebian-binary   ")));
        assert!(is_one(&file("package", b"\xed\xab\xee\xdb\x03\x00")));
        assert!(!is_one(&file("app.deb", b"Only a text")));
        assert!(!is_one(&folder.path().join("gone.AppImage")));
        assert!(!is_one(folder.path()));
        let pipe = folder.path().join("pipe.rpm");
        let mode = rustix::fs::Mode::RUSR | rustix::fs::Mode::WUSR;
        rustix::fs::mkfifoat(rustix::fs::CWD, &pipe, mode).unwrap();
        assert!(!is_one(&pipe));
    }

    #[tokio::test]
    async fn the_program_gets_the_whole_path() {
        let folder = tempfile::tempdir().unwrap();
        let program = folder.path().join(PROGRAM);
        let pipe = folder.path().join("said");
        let mode = rustix::fs::Mode::RUSR | rustix::fs::Mode::WUSR;
        rustix::fs::mkfifoat(rustix::fs::CWD, &pipe, mode).unwrap();
        let script = format!("#!/bin/sh\nprintf '%s\\n' \"$@\" > '{}'\n", pipe.display());
        fs::write(&program, script).unwrap();
        fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
        let file = Path::new("/home/ana/Downloads/a file; rm.AppImage");
        open_with(&program, file).unwrap();
        // Reading ends when the program has.
        let said = tokio::time::timeout(Duration::from_secs(20), tokio::fs::read_to_string(&pipe));
        let said = said.await.unwrap().unwrap();
        assert_eq!(said, format!("open\n{}\n", file.display()));
        assert!(open_with(&folder.path().join("gone"), file).is_err());
    }
}
