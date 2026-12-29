//! Paste a file name, never anything that came from the picture or its owner.
//! Programs can open it much later, when a message is sent, even after the tab is gone.

use std::{
    fs::{self, File},
    io::{self, Write},
    os::unix::fs::{DirBuilderExt, MetadataExt},
    path::Path,
};

pub const MOST: u64 = 32 * 1024 * 1024;
const TOTAL: u64 = 128 * 1024 * 1024;

fn private(folder: &Path) -> io::Result<()> {
    let info = folder.symlink_metadata()?;
    if !info.is_dir()
        || info.uid() != rustix::process::getuid().as_raw()
        || info.mode() & 0o077 != 0
    {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(())
}

pub fn save(runtime: &Path, bytes: &[u8]) -> io::Result<String> {
    // Only a single shell word, even in a program that doesn't use bracketed paste.
    if !runtime.is_absolute()
        || !runtime
            .as_os_str()
            .as_encoded_bytes()
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || b"/._-".contains(b))
        || !bytes.starts_with(b"\x89PNG\r\n\x1a\n")
        || !bytes.ends_with(b"\0\0\0\0IEND\xae\x42\x60\x82")
        || bytes.len() as u64 > MOST
    {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    private(runtime)?;
    let folder = runtime.join("doma-terminal");
    match fs::DirBuilder::new().mode(0o700).create(&folder) {
        Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(e),
        _ => {}
    }
    private(&folder)?;
    // All Terminal windows share the limit. Never discard an earlier attachment to make room.
    let directory = File::open(&folder)?;
    directory.lock()?;
    let mut size = bytes.len() as u64;
    for entry in fs::read_dir(&folder)? {
        size = size.saturating_add(entry?.metadata()?.len());
        if size > TOTAL {
            return Err(io::ErrorKind::StorageFull.into());
        }
    }
    let mut copy = tempfile::Builder::new()
        .suffix(".png")
        .tempfile_in(folder)?;
    copy.write_all(bytes)?;
    let (_, path) = copy.keep()?;
    Ok(path.to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{APP, Order, Terminal, app::SCREEN};
    use doma_toolkit::{Carried, Harness};
    use std::{
        os::unix::fs::{PermissionsExt, symlink},
        sync::Arc,
    };

    // A one-pixel PNG.
    const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x01\0\0\0\x01\x08\x04\0\0\0\xb5\x1c\x0c\x02\
         \0\0\0\x0bIDATx\xdac\x64\xf8\x0f\0\x01\x05\x01\x01\x27\x18\xe3\x66\0\0\0\0IEND\xae\x42\x60\x82";

    fn runtime() -> tempfile::TempDir {
        let dir = tempfile::tempdir_in("/tmp").unwrap();
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700)).unwrap();
        dir
    }

    #[test]
    fn paste_picture_is_private_and_bounded() {
        let dir = runtime();
        let file = save(dir.path(), PNG).unwrap();
        assert_eq!(fs::metadata(&file).unwrap().mode() & 0o777, 0o600);
        assert_eq!(fs::read(&file).unwrap(), PNG);
        assert!(save(dir.path(), b"not a picture").is_err());
        File::options()
            .write(true)
            .open(file)
            .unwrap()
            .set_len(TOTAL)
            .unwrap();
        assert!(save(dir.path(), PNG).is_err());
        let other = runtime();
        symlink(dir.path(), other.path().join("doma-terminal")).unwrap();
        assert!(save(other.path(), PNG).is_err());
        assert!(save(Path::new("relative"), PNG).is_err());
    }

    #[test]
    fn paste_picture_stays_with_the_right_tab_and_text_goes_first() {
        let dir = runtime();
        let folder = dir.path().to_owned();
        let pictures = folder.join("doma-terminal");
        fs::DirBuilder::new().mode(0o700).create(&pictures).unwrap();
        let lock = File::open(&pictures).unwrap();
        lock.lock().unwrap();
        let mut app = Harness::new(APP, move |_, cx| {
            let order = Order {
                command: [
                    "sh",
                    "-c",
                    "stty raw -echo; printf '\\033[?2004hready'; exec cat -v",
                ]
                .map(String::from)
                .to_vec(),
                folder: Some(folder.clone()),
            };
            let mut terminal = Terminal::new(
                order.clone(),
                None,
                Arc::new(|_| Box::pin(async { Ok(()) })),
                cx,
            );
            terminal.runtime = Some(folder.clone());
            terminal.open(&order, cx);
            terminal
        });
        let screen = |app: &Harness<Terminal>| app.node(SCREEN).value.unwrap_or_default();
        app.wait_until("the second tab", |app| screen(app).contains("ready"));
        app.others_copy(Carried::text("words").also("image/png", PNG));
        app.press("Ctrl+Shift+V");
        app.wait_until("the text", |app| {
            screen(app).contains("^[[200~words^[[201~")
        });
        app.others_copy(Carried::new("image/png", PNG));
        app.press("Ctrl+V");
        app.wait_until("the program gets Ctrl+V", |app| screen(app).contains("^V"));
        app.press("Ctrl+Shift+V");
        app.press("Ctrl+Tab");
        drop(lock);
        app.wait();
        app.wait_until("the first tab", |app| screen(app).contains("ready"));
        assert!(!screen(&app).contains(".png"));
        app.press("Ctrl+Tab");
        app.wait_until("the attachment", |app| screen(app).contains(".png"));
        app.type_text("!");
        app.wait_until("typing after the path", |app| screen(app).contains('!'));
        let file = fs::read_dir(&pictures)
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        let expected = format!("^[[200~{}^[[201~!", file.display());
        assert!(
            screen(&app).replace('\n', "").contains(&expected),
            "{}",
            screen(&app)
        );
        drop(app);
        assert_eq!(fs::read(file).unwrap(), PNG);
    }
}
