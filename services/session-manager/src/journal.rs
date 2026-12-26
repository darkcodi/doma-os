//! The system's journal, for what the parts of a session write.
//!
//! greetd starts a session on a terminal that the desktop covers a moment later. Whatever is written there, nobody ever reads.
//! So the session manager and its parts write to the journal instead, each under its own name: `journalctl -t doma-explorer`.

use std::io::Write;
use std::mem::ManuallyDrop;
use std::net::Shutdown;
use std::os::fd::{FromRawFd, OwnedFd, RawFd};
use std::os::unix::net::UnixStream;
use std::sync::atomic::{AtomicBool, Ordering};

/// Where systemd takes lines of text. The same as `systemd-cat` uses.
const SOCKET: &str = "/run/systemd/journal/stdout";

/// Whether this program writes there, so that those it starts do the same.
static IN_USE: AtomicBool = AtomicBool::new(false);

/// From now on, this program and the parts it starts write to the journal. Without one, everything stays as it is.
pub fn take_over(name: &str) {
    let Some(stream) = open(name) else { return };
    if [1, 2].into_iter().all(|number| replace(number, &stream)) {
        IN_USE.store(true, Ordering::Relaxed);
    }
}

/// Whether [`take_over`] has worked.
pub fn in_use() -> bool {
    IN_USE.load(Ordering::Relaxed)
}

/// Lets one of the standard descriptors lead somewhere else.
fn replace(number: RawFd, stream: &OwnedFd) -> bool {
    // SAFETY: standard output and standard error are open for as long as this program runs, and whoever writes there uses the
    // number. `ManuallyDrop` leaves it open.
    let mut standard = ManuallyDrop::new(unsafe { OwnedFd::from_raw_fd(number) });
    rustix::io::dup2(stream, &mut standard).is_ok()
}

/// A line to the journal for a program of this name, if the session manager itself writes there.
pub fn stream_for(name: &str) -> Option<OwnedFd> {
    in_use().then(|| open(name))?
}

fn open(name: &str) -> Option<OwnedFd> {
    let mut stream = UnixStream::connect(SOCKET).ok()?;
    stream.write_all(greeting(name).as_bytes()).ok()?;
    stream.shutdown(Shutdown::Read).ok()?;
    Some(stream.into())
}

/// What the journal wants to know first, a line each: the name, a unit, the priority of lines that name none (6, for
/// information), whether lines may begin with one such as `<3>`, and whether to pass them on to syslog, kernel or console.
fn greeting(name: &str) -> String {
    let name: String = name.chars().filter(|c| !c.is_control()).collect();
    format!("{name}\n\n6\n1\n0\n0\n0\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_stays_on_its_line() {
        assert_eq!(
            greeting("doma-explorer"),
            "doma-explorer\n\n6\n1\n0\n0\n0\n"
        );
        assert_eq!(greeting("a\nb").lines().next(), Some("ab"));
    }

    #[test]
    fn nothing_goes_there_before_the_session_manager_does() {
        assert!(stream_for("doma-explorer").is_none());
    }
}
