//! One message to the app of 1Password and its answer.
//!
//! A message goes in pieces. Each has four bytes with its length, one byte that says whether more follow, and at most 499,999 bytes of the
//! message. **Whoever answers can be anybody,** so nothing here believes a length, and nothing waits without an end.

use doma_keys::door::{Heard, Peer};
use rustix::event::{PollFd, PollFlags, poll};
use std::io::{ErrorKind, Read, Write};
use std::os::unix::net::UnixStream;
use std::time::{Duration, Instant};
use zeroize::Zeroizing;

/// Bytes of the message in one piece.
pub(super) const PIECE: usize = 499_999;
/// The longest piece that anybody may send, with the byte in front.
const LONGEST_PIECE: usize = 1 << 20;
/// 1Password sends at most 50 MB, and an answer can have each byte as a number of its own.
pub(super) const LONGEST: usize = 200 << 20;
const LAST: u8 = 1;
const MORE: u8 = 2;

/// Why there is no answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Ended {
    HungUp,
    Silent,
    /// Whoever wanted it doesn't any more.
    Stopped,
    /// Another process answers than the one that listens.
    Stranger,
    Nonsense,
}

/// One request. It ends early if something happens on `stops`: that is the service, which only says something there when it hangs up.
pub(super) struct Call<'a> {
    pub stream: UnixStream,
    pub stops: Option<&'a UnixStream>,
    pub until: Instant,
    /// Is told once, if nothing comes for so long.
    pub waits: Option<(Instant, &'a mut dyn FnMut())>,
}

impl Call<'_> {
    fn ready(&mut self, what: PollFlags) -> Result<(), Ended> {
        loop {
            let now = Instant::now();
            if self.waits.as_ref().is_some_and(|(at, _)| *at <= now)
                && let Some((_, tell)) = self.waits.take()
            {
                tell();
            }
            let next = self.waits.as_ref().map_or(self.until, |(at, _)| *at);
            let left = next.min(self.until).saturating_duration_since(now);
            if left.is_zero() && self.until <= now {
                return Err(Ended::Silent);
            }
            let mut all = vec![PollFd::new(&self.stream, what)];
            all.extend(self.stops.map(|stops| PollFd::new(stops, PollFlags::IN)));
            // Up to the next whole millisecond, or the last one would go round and round.
            let left = left + Duration::from_millis(1);
            match poll(&mut all, left.try_into().ok().as_ref()) {
                Ok(_) | Err(rustix::io::Errno::INTR) => {}
                Err(_) => return Err(Ended::HungUp),
            }
            if all.get(1).is_some_and(|stops| !stops.revents().is_empty()) {
                return Err(Ended::Stopped);
            }
            if !all[0].revents().is_empty() {
                return Ok(());
            }
        }
    }

    fn fill(&mut self, from: &Peer, mut into: &mut [u8]) -> Result<(), Ended> {
        while !into.is_empty() {
            self.ready(PollFlags::IN)?;
            match Heard::new(&self.stream, from).read(into) {
                Ok(0) => return Err(Ended::HungUp),
                Ok(got) => into = &mut into[got..],
                Err(why) if is_nothing(why.kind()) => {}
                Err(why) if why.kind() == ErrorKind::PermissionDenied => {
                    return Err(Ended::Stranger);
                }
                Err(_) => return Err(Ended::HungUp),
            }
        }
        Ok(())
    }

    fn put(&mut self, mut bytes: &[u8]) -> Result<(), Ended> {
        while !bytes.is_empty() {
            self.ready(PollFlags::OUT)?;
            match (&self.stream).write(bytes) {
                Ok(sent) => bytes = &bytes[sent..],
                Err(why) if is_nothing(why.kind()) => {}
                Err(_) => return Err(Ended::HungUp),
            }
        }
        Ok(())
    }

    /// Says this and hears the answer.
    ///
    /// The guard has looked at the process that listens. **That isn't always who answers:** a bad program can listen, leave that to a child, and turn into
    /// the real app with `exec`. So the kernel has to say for each piece that it comes from the one that was looked at. What was said by then is lost
    /// to such a child, so everything begins with a request that has no secret in it.
    pub fn ask(mut self, message: &[u8]) -> Result<Zeroizing<Vec<u8>>, Ended> {
        let gone = |_| Ended::HungUp;
        self.stream.set_nonblocking(true).map_err(gone)?;
        let from = Peer::of(&self.stream).map_err(gone)?;
        let mut pieces = message.chunks(PIECE).peekable();
        while let Some(piece) = pieces.next() {
            let is_last = pieces.peek().is_none();
            self.put(&head(piece.len(), is_last))?;
            self.put(piece)?;
        }
        self.hear(&from)
    }

    fn hear(&mut self, from: &Peer) -> Result<Zeroizing<Vec<u8>>, Ended> {
        // Each stays where it is until all are there. A buffer that grows would leave copies behind.
        let mut pieces: Vec<Zeroizing<Vec<u8>>> = Vec::new();
        let mut all = 0;
        loop {
            let mut head = [0; 5];
            self.fill(from, &mut head)?;
            let [a, b, c, d, more] = head;
            let length = u32::from_ne_bytes([a, b, c, d]) as usize;
            let length = length.checked_sub(1).ok_or(Ended::Nonsense)?;
            all += length;
            // Without the last rule, empty pieces could go on for ever.
            if length >= LONGEST_PIECE || all > LONGEST || length == 0 && more != LAST {
                return Err(Ended::Nonsense);
            }
            let mut piece = Zeroizing::new(vec![0; length]);
            self.fill(from, &mut piece)?;
            pieces.push(piece);
            match more {
                LAST => break,
                MORE => {}
                _ => return Err(Ended::Nonsense),
            }
        }
        let mut whole = Zeroizing::new(Vec::with_capacity(all));
        pieces
            .iter()
            .for_each(|piece| whole.extend_from_slice(piece));
        Ok(whole)
    }
}

fn is_nothing(why: ErrorKind) -> bool {
    matches!(why, ErrorKind::WouldBlock | ErrorKind::Interrupted)
}

fn head(length: usize, is_last: bool) -> [u8; 5] {
    let [a, b, c, d] = (length as u32 + 1).to_ne_bytes();
    [a, b, c, d, if is_last { LAST } else { MORE }]
}

/// The other side, for the made-up app.
#[cfg(any(test, feature = "fake"))]
pub(super) mod other {
    use super::*;
    use std::io;
    use std::os::fd::AsFd;

    pub fn say(stream: impl AsFd, message: &[u8]) -> io::Result<()> {
        let mut stream = UnixStream::from(stream.as_fd().try_clone_to_owned()?);
        if message.is_empty() {
            return stream.write_all(&head(0, true));
        }
        let mut pieces = message.chunks(PIECE).peekable();
        while let Some(piece) = pieces.next() {
            stream.write_all(&head(piece.len(), pieces.peek().is_none()))?;
            stream.write_all(piece)?;
        }
        Ok(())
    }

    /// `None` at the end.
    pub fn hear(mut stream: &UnixStream) -> io::Result<Option<Vec<u8>>> {
        let mut message = Vec::new();
        loop {
            let mut head = [0; 5];
            match stream.read_exact(&mut head) {
                Ok(()) => {}
                Err(why) if why.kind() == ErrorKind::UnexpectedEof => return Ok(None),
                Err(why) => return Err(why),
            }
            let [a, b, c, d, more] = head;
            let length = u32::from_ne_bytes([a, b, c, d]) as usize - 1;
            let start = message.len();
            message.resize(start + length, 0);
            stream.read_exact(&mut message[start..])?;
            if more == LAST {
                return Ok(Some(message));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call<'a>(stream: UnixStream, patience: Duration) -> Call<'a> {
        Call {
            stream,
            stops: None,
            until: Instant::now() + patience,
            waits: None,
        }
    }

    const SOON: Duration = Duration::from_secs(20);

    #[test]
    fn long_and_short_ones_come_back_as_they_were() {
        for length in [1, 2, PIECE - 1, PIECE, PIECE + 1, 3 * PIECE + 7] {
            let message: Vec<u8> = (0..length).map(|at| (at % 251) as u8).collect();
            let (own, app) = UnixStream::pair().unwrap();
            let echo = std::thread::spawn(move || {
                let heard = other::hear(&app).unwrap().unwrap();
                other::say(&app, &heard).unwrap();
            });
            assert!(*call(own, SOON).ask(&message).unwrap() == message);
            echo.join().unwrap();
        }
    }

    /// From the page of 1Password about it, and what its own library has sent.
    #[test]
    fn a_piece_looks_as_1password_has_described_it() {
        assert_eq!(head(2, true), [3, 0, 0, 0, 1]);
        assert_eq!(head(PIECE, false), [0x20, 0xa1, 0x07, 0, 2]);
    }

    fn answered(bytes: &[u8]) -> Result<Zeroizing<Vec<u8>>, Ended> {
        let (own, app) = UnixStream::pair().unwrap();
        let bytes = bytes.to_vec();
        let says = std::thread::spawn(move || {
            let _ = other::hear(&app);
            let _ = (&app).write_all(&bytes);
        });
        let answer = call(own, SOON).ask(b"{}");
        says.join().unwrap();
        answer
    }

    #[test]
    fn broken_answers_end_it() {
        let nonsense: [&[u8]; 6] = [
            // No byte in front.
            &[0, 0, 0, 0, 1],
            // 4 GB, and 2 MB.
            &[0xff, 0xff, 0xff, 0xff, 1],
            &[1, 0, 0x20, 0, 1],
            // Another word than last or more.
            &[2, 0, 0, 0, 9, b'x'],
            // An empty piece, and more follow.
            &[1, 0, 0, 0, 2],
            &[2, 0, 0, 0, 0, b'x'],
        ];
        for bytes in nonsense {
            assert_eq!(answered(bytes), Err(Ended::Nonsense), "{bytes:?}");
        }
        let cut: [&[u8]; 4] = [&[], &[5, 0], &[5, 0, 0, 0, 1, b'x'], &[2, 0, 0, 0, 2, b'x']];
        for bytes in cut {
            assert_eq!(answered(bytes), Err(Ended::HungUp), "{bytes:?}");
        }
    }

    #[test]
    fn an_answer_without_an_end_is_too_long_at_some_time() {
        let (own, app) = UnixStream::pair().unwrap();
        let says = std::thread::spawn(move || {
            let _ = other::hear(&app);
            let piece = vec![b'x'; PIECE];
            while (&app).write_all(&head(PIECE, false)).is_ok() && (&app).write_all(&piece).is_ok()
            {
            }
        });
        let answer = call(own, Duration::from_secs(120)).ask(b"{}");
        assert_eq!(answer, Err(Ended::Nonsense));
        says.join().unwrap();
    }

    #[test]
    fn nobody_waits_for_ever() {
        // It takes nothing and says nothing.
        let (own, _app) = UnixStream::pair().unwrap();
        let long = vec![b'x'; 4 * PIECE];
        let answer = call(own, Duration::from_millis(50)).ask(&long);
        assert_eq!(answer, Err(Ended::Silent));

        let (own, _app) = UnixStream::pair().unwrap();
        let mut told = 0;
        let mut tell = || told += 1;
        let waits = Call {
            waits: Some((Instant::now(), &mut tell)),
            ..call(own, Duration::from_millis(50))
        };
        assert_eq!(waits.ask(b"{}"), Err(Ended::Silent));
        assert_eq!(told, 1);
    }

    #[test]
    fn it_stops_when_the_service_hangs_up() {
        let (own, _app) = UnixStream::pair().unwrap();
        let (stops, service) = UnixStream::pair().unwrap();
        let ends = std::thread::spawn(move || drop(service));
        let stopped = Call {
            stops: Some(&stops),
            ..call(own, SOON)
        };
        assert_eq!(stopped.ask(b"{}"), Err(Ended::Stopped));
        ends.join().unwrap();
    }
}
