//! The socket of root, where PAM hands over the password of a sign-in or of `passwd`. systemd makes it, so a word waits there while the
//! service still starts, and nobody but root can connect.
//!
//! A line says what has happened, `signed-in <user>` or `changed <user>`, and the rest is the password, until whoever sends it closes their
//! half. The answer is one line, and it comes at once: whoever signs in never waits for Argon2.

use crate::LONGEST;
use crate::service::Service;
use std::io::{self, Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::sync::Arc;
use std::time::Duration;
use zeroize::Zeroizing;

/// For somebody who connects and says nothing.
const PATIENCE: Duration = Duration::from_secs(5);
/// The word and the name of an account.
const LINE: usize = 128;

struct Word {
    what: String,
    user: String,
    password: Zeroizing<Vec<u8>>,
}

fn hear(stream: &UnixStream) -> io::Result<Word> {
    let odd = |why: &str| io::Error::other(why.to_owned());
    // It never grows, so that no copy of a password stays behind.
    let mut all = Zeroizing::new(vec![0; LINE + LONGEST]);
    let mut filled = 0;
    loop {
        let mut stream = stream;
        match stream.read(&mut all[filled..])? {
            0 if filled == all.len() => return Err(odd("That is too long.")),
            0 => break,
            read => filled += read,
        }
    }
    let line = all[..filled].iter().position(|byte| *byte == b'\n');
    let line = line.ok_or_else(|| odd("That isn't a line."))?;
    let what = String::from_utf8_lossy(&all[..line]);
    let (what, user) = what
        .split_once(' ')
        .ok_or_else(|| odd("Nobody is named."))?;
    // `pam_exec` hands over the zero at the end, too. The lock screen and the window don't, and it has to be the same password.
    let password = all[line + 1..filled].split(|byte| *byte == 0).next();
    Ok(Word {
        what: what.into(),
        user: user.into(),
        password: Zeroizing::new(password.unwrap_or_default().to_vec()),
    })
}

fn answer(service: &Arc<Service>, stream: &UnixStream) -> io::Result<()> {
    // systemd has made the socket so that nobody else gets here. This is for the day when somebody changes that.
    let user = rustix::net::sockopt::socket_peercred(stream)?.uid;
    // A build for tests has nobody who is root.
    let is_root = user.is_root() || cfg!(debug_assertions) && user == rustix::process::getuid();
    if !is_root {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    stream.set_read_timeout(Some(PATIENCE))?;
    stream.set_write_timeout(Some(PATIENCE))?;
    let word = hear(stream)?;
    // PAM waits for 3 seconds at most. While the computer starts, this service can take longer, and then nobody hears this any more. What
    // they have said still counts.
    let say = |line: &str| {
        let mut to = stream;
        let _ = to.write_all(line.as_bytes());
        let _ = stream.shutdown(std::net::Shutdown::Both);
    };
    // The greeter's own account, or `passwd` for root. An account without a password has nothing that could open this.
    if word.user != service.setup.owner || word.password.is_empty() {
        say("not mine\n");
        return Ok(());
    }
    let begun = std::time::Instant::now();
    match word.what.as_str() {
        "signed-in" => {
            // From here on, whoever wants something waits for the answer.
            let trying = service.begins();
            say("taken\n");
            let state = service.signed_in(trying, &word.password);
            tracing::info!(
                "Signed in: {state:?}, after {} ms",
                begun.elapsed().as_millis()
            );
        }
        "changed" => {
            say("taken\n");
            service.changed(&word.password);
            tracing::info!("A new password, after {} ms", begun.elapsed().as_millis());
        }
        _ => say("what?\n"),
    }
    Ok(())
}

/// Answers on this socket until the service ends.
pub fn serve(listener: UnixListener, service: Arc<Service>) -> io::Result<()> {
    for stream in listener.incoming() {
        let (stream, service) = (stream?, service.clone());
        std::thread::Builder::new()
            .name("sign-in".into())
            .spawn(move || {
                if let Err(e) = answer(&service, &stream) {
                    tracing::warn!("Somebody at the socket of root: {e}");
                }
            })?;
    }
    Ok(())
}
