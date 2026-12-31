//! Something secret for a service of Doma on the session bus, such as the 24 words for the profile service.
//!
//! **Nothing secret may go over that bus, also not in an open file.** Every program of the owner can listen there, and the bus gives it a copy of each
//! file that goes along. What is in a pipe can be read by everybody who has one, and even without anybody noticing (`tee`).
//!
//! So only a name goes over the bus: that of a place where the window waits. The service comes there, and the kernel says who it is. As at the door
//! of Doma Keys ([`crate::door`]), it then has to send back a number, because a program could connect, leave that to a child and turn into the
//! real service.

use crate::door::{Greeting, Peer, greet, receive, receive_text, send};
use rustix::event::{PollFd, PollFlags, poll};
use std::io::{self, ErrorKind};
use std::os::linux::net::SocketAddrExt;
use std::os::unix::net::{SocketAddr, UnixListener, UnixStream};
use std::thread;
use std::time::{Duration, Instant};
use zeroize::Zeroizing;

/// This goes over the bus, with the name behind it. A window from before has its words there instead.
const PLACE: &str = "doma-aside:";
/// So long the window waits for the service.
const COMES: Duration = Duration::from_secs(30);
/// For each word of the two.
const PATIENCE: Duration = Duration::from_secs(5);
/// 24 words are far shorter.
const LONGEST: usize = 64 * 1024;

fn waits(listener: &UnixListener, until: Instant) -> bool {
    loop {
        let left = until.saturating_duration_since(Instant::now());
        let Ok(left) = left.try_into() else {
            return false;
        };
        match poll(&mut [PollFd::new(listener, PollFlags::IN)], Some(&left)) {
            Ok(count) => return count > 0,
            Err(rustix::io::Errno::INTR) => {}
            Err(_) => return false,
        }
    }
}

fn says(stream: &UnixStream, text: &str, is_it: &impl Fn(i32) -> bool) -> io::Result<()> {
    let peer = Peer::of(stream)?;
    if !is_it(peer.pid()) {
        return Err(ErrorKind::PermissionDenied.into());
    }
    stream.set_write_timeout(Some(PATIENCE))?;
    // Only now, so that whoever answers is the one that was looked at.
    greet(stream, &peer)?;
    send(stream, &text, &[])
}

/// Waits in a thread for the service, and gives it `text` once. What comes back is for the bus. `is_it` says whether this process is that service.
pub fn offer(
    text: Zeroizing<String>,
    is_it: impl Fn(i32) -> bool + Send + 'static,
) -> io::Result<String> {
    let mut number = [0_u8; 16];
    rustix::rand::getrandom(&mut number, rustix::rand::GetRandomFlags::empty())?;
    let number: String = number.iter().map(|byte| format!("{byte:02x}")).collect();
    let name = format!("doma-aside-{number}");
    let listener = UnixListener::bind_addr(&SocketAddr::from_abstract_name(&name)?)?;
    thread::Builder::new().name("aside".into()).spawn(move || {
        let until = Instant::now() + COMES;
        while waits(&listener, until) {
            let Ok((stream, _)) = listener.accept() else {
                return;
            };
            // Everybody can come here, and hears nothing.
            if says(&stream, &text, &is_it).is_ok() {
                return;
            }
        }
    })?;
    Ok(format!("{PLACE}{name}"))
}

/// What somebody wants to say who has sent this over the bus.
pub fn hear(sent: Zeroizing<Vec<u8>>) -> io::Result<Zeroizing<Vec<u8>>> {
    let place = std::str::from_utf8(&sent).ok();
    let Some(name) = place.and_then(|place| place.strip_prefix(PLACE)) else {
        return Ok(sent);
    };
    let stream = UnixStream::connect_addr(&SocketAddr::from_abstract_name(name)?)?;
    stream.set_read_timeout(Some(PATIENCE))?;
    stream.set_write_timeout(Some(PATIENCE))?;
    let gone = || io::Error::from(ErrorKind::UnexpectedEof);
    let (greeting, _) = receive::<Greeting>(&stream, 1024)?.ok_or_else(gone)?;
    send(&stream, &greeting, &[])?;
    let (text, _) = receive_text(&stream, LONGEST, None)?.ok_or_else(gone)?;
    let text: Zeroizing<String> = serde_json::from_slice::<String>(&text)
        .map(Zeroizing::new)
        .map_err(|_| io::Error::from(ErrorKind::InvalidData))?;
    Ok(Zeroizing::new(text.as_bytes().to_vec()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn heard(sent: &str) -> io::Result<String> {
        let heard = hear(Zeroizing::new(sent.as_bytes().to_vec()))?;
        Ok(String::from_utf8(heard.to_vec()).unwrap())
    }

    #[test]
    fn the_service_hears_it_once_and_nothing_secret_is_on_the_bus() {
        let own = std::process::id() as i32;
        let words = "abandon ability able";
        let sent = offer(Zeroizing::new(words.into()), move |pid| pid == own).unwrap();
        assert!(!sent.contains("abandon"));
        // Somebody who has the name and doesn't know what to say.
        let name = sent.strip_prefix(PLACE).unwrap();
        let place = SocketAddr::from_abstract_name(name).unwrap();
        let stranger = UnixStream::connect_addr(&place).unwrap();
        send(&stranger, &Greeting::default(), &[]).unwrap();
        assert_eq!(heard(&sent).unwrap(), words);
        assert!(heard(&sent).is_err(), "it is there only once");
        // From a window before the update.
        assert_eq!(heard(words).unwrap(), words);
    }

    #[test]
    fn another_program_hears_nothing() {
        let sent = offer(Zeroizing::new("abandon".into()), |_| false).unwrap();
        assert!(heard(&sent).is_err());
    }
}
