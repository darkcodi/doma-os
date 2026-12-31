//! Doma Keys with the entries of its approved pictures, for the windows and programs that use it. The password is `amber`, as for the
//! made-up login. The guard is there with it, because the log and **Allowed now** come from there.

use crate::screen;
use doma_guard::fake::Fake as Guard;
use doma_keys::door;
use doma_keys::fake::{Fake, content};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::Shutdown;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;

fn folder() -> Result<PathBuf, String> {
    door::folder().ok_or_else(|| "The made-up Doma Keys has no folder for its sockets.".into())
}

pub async fn serve(now: jiff::Timestamp) -> Result<(), String> {
    let folder = folder()?;
    let odd = |e: std::io::Error| format!("{} can't be made: {e}.", folder.display());
    std::fs::create_dir_all(&folder).map_err(odd)?;
    let (socket, wishes) = (folder.join("owner"), folder.join("wish"));
    for old in [&socket, &wishes] {
        // Of one that has ended.
        let _ = std::fs::remove_file(old);
    }
    let keys = Fake::with_content_at(&now);
    keys.serve_by_name(&socket).map_err(odd)?;
    let wishes = UnixListener::bind(&wishes).map_err(odd)?;
    std::thread::spawn(move || {
        for wish in wishes.incoming().flatten() {
            let mut words = String::new();
            let _ = BufReader::new(&wish).read_line(&mut words);
            let answer = keys.wish(&words).err().unwrap_or_default();
            let _ = (&wish).write_all(answer.as_bytes());
        }
    });

    let guard = Guard::default();
    let lines = [content::log(&now), content::log_before(&now)].concat();
    lines
        .into_iter()
        .rev()
        .for_each(|line| guard.has_logged(line));
    content::allowed(&now)
        .into_iter()
        .for_each(|grant| guard.has_allowed(grant));
    let bus = guard.serve(&screen::bus("DBUS_SYSTEM_BUS_ADDRESS")?).await;
    let bus = bus.map_err(|e| format!("The made-up guard can't use the bus: {e}."))?;
    bus.closed().await;
    Ok(())
}

/// Lets something happen in the one that runs on this screen.
pub fn wish(words: &str) -> Result<(), String> {
    let odd = |e: std::io::Error| format!("The made-up Doma Keys doesn't answer: {e}.");
    let mut stream = UnixStream::connect(folder()?.join("wish")).map_err(odd)?;
    stream.write_all(words.as_bytes()).map_err(odd)?;
    stream.shutdown(Shutdown::Write).map_err(odd)?;
    let mut answer = String::new();
    stream.read_to_string(&mut answer).map_err(odd)?;
    match answer.is_empty() {
        true => Ok(()),
        false => Err(answer),
    }
}
