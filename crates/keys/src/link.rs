//! The way to the app of 1Password. **Only a program of the owner can make the connection:** the app looks up which program has connected, and
//! can't do that for one of another user. So `doma-keys-link` connects, hands the connection over, and never sees a word of what goes through it.
//!
//! ```text
//! app of 1Password ─ the connection ─────────────────────────────── doma-keys-1password
//!                         ╎ made here                                  │ Said::WantsApp, Job::App
//!                    doma-keys-link ─ /run/doma-keys/owner ─ service ──┘ looks at who listens
//! ```
//!
//! The service looks at who listens before anybody says something there, because every program of the owner can take the place of the app.

use crate::door::{Peer, receive, receive_from, send};
use crate::one_password::{AtApp, Trouble};
use serde::{Deserialize, Serialize};
use std::io::{self, ErrorKind};
use std::net::Shutdown;
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::time::Duration;

/// The program that connects. **1Password shows this name when it asks the owner,** so it has to say whose it is.
pub const PROGRAM: &str = "doma-keys-link";
/// It only looks for a few files and connects.
const PATIENCE: Duration = Duration::from_secs(5);
const LONGEST: usize = 1024;

/// From the service.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum Wants {
    Connection,
    /// From a newer service.
    #[serde(other)]
    Other,
}

/// What the program of the owner has found.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Found {
    /// A connection comes along as a file.
    Connection,
    NotInstalled,
    NotOpen,
    SwitchedOff,
    InARoom,
    #[serde(other)]
    Other,
}

/// The end of the service. It lasts as long as the desktop.
#[derive(Debug)]
pub struct Link {
    stream: UnixStream,
    /// `None` only in tests.
    peer: Option<Peer>,
}

impl Link {
    pub fn new(stream: UnixStream, peer: Option<Peer>) -> Link {
        Link { stream, peer }
    }

    /// A new connection to the app, on which nobody has said anything yet.
    ///
    /// `is_it` says whether whoever listens is 1Password, and otherwise what it is called. **It is asked before the first word.** The guard
    /// knows it, because it may look at every program.
    pub fn connect(
        &self,
        is_it: impl FnOnce(&Peer) -> Result<(), String>,
    ) -> Result<OwnedFd, Trouble> {
        let no = |at| Err(Trouble::App(at));
        let asked = || -> io::Result<_> {
            self.stream.set_read_timeout(Some(PATIENCE))?;
            send(&self.stream, &Wants::Connection, &[])?;
            receive_from::<Found>(&self.stream, LONGEST, self.peer.as_ref())
        };
        let (found, mut files) = match asked() {
            Ok(Some(found)) => found,
            // A late answer would be taken for the next one. The program connects anew.
            _ => {
                let _ = self.stream.shutdown(Shutdown::Both);
                return no(AtApp::NotYet);
            }
        };
        match found {
            Found::Connection => {}
            Found::NotInstalled => return no(AtApp::NotInstalled),
            Found::NotOpen => return no(AtApp::NotOpen),
            Found::SwitchedOff => return no(AtApp::SwitchedOff),
            Found::InARoom => return no(AtApp::InARoom),
            Found::Other => return no(AtApp::NotUnderstood),
        }
        let stream = match files.pop() {
            Some(file) if files.is_empty() => UnixStream::from(file),
            _ => return no(AtApp::NotUnderstood),
        };
        // It isn't connected any more, or never was.
        let Ok(listens) = Peer::of(&stream) else {
            return no(AtApp::HungUp);
        };
        if self
            .peer
            .as_ref()
            .is_some_and(|own| own.user() != listens.user())
        {
            return no(AtApp::Stranger("A program of another user".into()));
        }
        match is_it(&listens) {
            Ok(()) => Ok(stream.into()),
            Err(name) => no(AtApp::Stranger(name)),
        }
    }
}

/// The end of the owner's program: answers until the service hangs up. `connects` gives a connection with [`Found::Connection`].
pub fn serve(
    stream: &UnixStream,
    mut connects: impl FnMut() -> (Found, Option<OwnedFd>),
) -> io::Result<()> {
    loop {
        let (found, file) = match receive::<Wants>(stream, LONGEST) {
            Ok(Some((Wants::Connection, _))) => connects(),
            Ok(Some((Wants::Other, _))) => (Found::Other, None),
            Ok(None) => return Ok(()),
            Err(why) if why.kind() == ErrorKind::InvalidData => (Found::Other, None),
            Err(why) => return Err(why),
        };
        let along: Vec<_> = file.iter().map(AsFd::as_fd).collect();
        send(stream, &found, &along)?;
        // Dropped here: from now on, only the service has it.
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    fn both<T: Send>(
        connects: impl FnMut() -> (Found, Option<OwnedFd>) + Send,
        talks: impl FnOnce(&Link) -> T,
    ) -> T {
        let (own, other) = UnixStream::pair().unwrap();
        std::thread::scope(|scope| {
            scope.spawn(move || serve(&other, connects));
            let peer = Peer::of(&own).unwrap();
            talks(&Link::new(own, Some(peer)))
        })
    }

    #[test]
    fn a_connection_is_handed_over_and_somebody_looks_first() {
        let (app, end) = UnixStream::pair().unwrap();
        let mut ends = vec![end.try_clone().unwrap(), end];
        let connects = move || (Found::Connection, ends.pop().map(OwnedFd::from));
        both(connects, |link| {
            let own = std::process::id();
            let given = link.connect(|listens| {
                assert_eq!(listens.pid().unsigned_abs(), own);
                Ok(())
            });
            let mut given = UnixStream::from(given.unwrap());
            given.write_all(b"hello").unwrap();
            let mut heard = [0; 5];
            (&app).read_exact(&mut heard).unwrap();
            assert_eq!(&heard, b"hello");
            // Somebody else has taken the place. Nothing reaches it.
            let refused = link.connect(|_| Err("evil".into()));
            let stranger = Trouble::App(AtApp::Stranger("evil".into()));
            assert_eq!(refused.map(drop), Err(stranger));
            app.set_nonblocking(true).unwrap();
            assert!((&app).read(&mut heard).is_err());
        });
    }

    #[test]
    fn everything_else_says_why() {
        let answers = [
            (Found::NotInstalled, AtApp::NotInstalled),
            (Found::NotOpen, AtApp::NotOpen),
            (Found::SwitchedOff, AtApp::SwitchedOff),
            (Found::InARoom, AtApp::InARoom),
            // It says that there is a connection, and there is none.
            (Found::Connection, AtApp::NotUnderstood),
            (Found::Other, AtApp::NotUnderstood),
        ];
        let mut found = answers.iter().map(|(found, _)| *found);
        both(
            move || (found.next().unwrap(), None),
            |link| {
                for (_, at) in &answers {
                    let got = link.connect(|_| Ok(())).map(drop);
                    assert_eq!(got, Err(Trouble::App(at.clone())));
                }
            },
        );
    }

    #[test]
    fn a_file_that_is_no_connection_is_refused() {
        let connects = || {
            let file = std::fs::File::open("/dev/null").unwrap();
            (Found::Connection, Some(OwnedFd::from(file)))
        };
        both(connects, |link| {
            let got = link.connect(|_| Ok(())).map(drop);
            assert_eq!(got, Err(Trouble::App(AtApp::HungUp)));
        });
    }

    #[test]
    fn a_program_that_has_gone_is_none() {
        let (own, other) = UnixStream::pair().unwrap();
        drop(other);
        let got = Link::new(own, None).connect(|_| Ok(())).map(drop);
        assert_eq!(got, Err(Trouble::App(AtApp::NotYet)));
    }
}
