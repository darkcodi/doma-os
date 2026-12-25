//! Wayland on a socket: messages, the bytes waiting to be sent, and the descriptors that travel beside them.

use std::collections::VecDeque;
use std::io::{IoSlice, IoSliceMut};
use std::mem::MaybeUninit;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::rc::Rc;

use rustix::io::Errno;
use rustix::net::{
    RecvAncillaryBuffer, RecvAncillaryMessage, RecvFlags, ReturnFlags, SendAncillaryBuffer,
    SendAncillaryMessage, SendFlags, recvmsg, sendmsg,
};

/// Object and opcode with the length.
pub const HEADER: usize = 8;
/// libwayland refuses anything longer, on both sides.
pub const LONGEST_MESSAGE: usize = 4096;
/// Ids from here on are given out by the compositor, all others by the app.
pub const FIRST_SERVER_ID: u32 = 0xff00_0000;
/// What libwayland and wayland-rs expect at most beside one piece of data.
const DESCRIPTORS_PER_SEND: usize = 28;
/// The most the kernel passes on in one go, whatever the other side intended (`SCM_MAX_FD`).
const DESCRIPTORS_PER_RECEIVE: usize = 253;
/// Descriptors nobody asked for. libwayland gives up at the same number.
const MOST_LOOSE_DESCRIPTORS: usize = 1024;
/// A buffer that had to grow beyond this gives its memory back once it is empty.
const KEEP_CAPACITY: usize = 16 * 1024;

/// The first eight bytes of a message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Header {
    pub object: u32,
    pub opcode: u16,
    /// Including these eight bytes.
    pub size: usize,
}

/// The size of a message makes no sense.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BadSize(pub usize);

impl Header {
    /// The message at the start of `bytes`, once it has arrived completely.
    pub fn read(bytes: &[u8]) -> Result<Option<Header>, BadSize> {
        let Some(head) = bytes.first_chunk::<HEADER>() else {
            return Ok(None);
        };
        let object = u32::from_ne_bytes([head[0], head[1], head[2], head[3]]);
        let word = u32::from_ne_bytes([head[4], head[5], head[6], head[7]]);
        let size = (word >> 16) as usize;
        if !(HEADER..=LONGEST_MESSAGE).contains(&size) || !size.is_multiple_of(4) {
            return Err(BadSize(size));
        }
        Ok((bytes.len() >= size).then_some(Header {
            object,
            opcode: word as u16,
            size,
        }))
    }
}

/// Reads the 32-bit word at `at`. The caller has checked the length.
pub fn word(bytes: &[u8], at: usize) -> u32 {
    let mut word = [0; 4];
    word.copy_from_slice(&bytes[at..at + 4]);
    u32::from_ne_bytes(word)
}

/// The next multiple of four.
pub fn padded(length: usize) -> usize {
    length.next_multiple_of(4)
}

/// Bytes on their way to one side, with the descriptors that belong to them.
#[derive(Debug, Default)]
pub struct Outbox {
    bytes: Vec<u8>,
    /// How much of `bytes` has gone out already.
    sent: usize,
    /// Everything that ever went out. Places a descriptor in the stream.
    total: u64,
    /// Where the message of each descriptor starts in the stream.
    descriptors: VecDeque<(u64, Rc<OwnedFd>)>,
}

impl Outbox {
    /// Bytes that wait.
    pub fn len(&self) -> usize {
        self.bytes.len() - self.sent
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Descriptors that wait.
    pub fn descriptors(&self) -> usize {
        self.descriptors.len()
    }

    /// Starts a message. Everything until `finish` or `cancel` belongs to it.
    pub fn begin(&mut self, object: u32, opcode: u16) -> usize {
        let start = self.bytes.len();
        self.bytes.extend_from_slice(&object.to_ne_bytes());
        self.bytes
            .extend_from_slice(&u32::from(opcode).to_ne_bytes());
        start
    }

    /// Puts the length into the message that began at `start`.
    pub fn finish(&mut self, start: usize) {
        let size = (self.bytes.len() - start) as u32;
        let word = word(&self.bytes, start + 4) & 0xffff | size << 16;
        self.set(start + 4, word);
    }

    /// Takes back everything since `begin`.
    pub fn cancel(&mut self, start: usize) {
        self.bytes.truncate(start);
        let from = self.position(start);
        while self.descriptors.back().is_some_and(|(at, _)| *at >= from) {
            self.descriptors.pop_back();
        }
    }

    pub fn word(&mut self, value: u32) {
        self.bytes.extend_from_slice(&value.to_ne_bytes());
    }

    pub fn raw(&mut self, bytes: &[u8]) {
        self.bytes.extend_from_slice(bytes);
    }

    pub fn text(&mut self, text: &str) {
        let length = text.len() + 1;
        self.word(length as u32);
        self.raw(text.as_bytes());
        self.bytes
            .resize(self.bytes.len() + padded(length) - text.len(), 0);
    }

    /// Overwrites a word. `at` counts like the result of `begin`.
    pub fn set(&mut self, at: usize, value: u32) {
        self.bytes[at..at + 4].copy_from_slice(&value.to_ne_bytes());
    }

    /// Adds a descriptor to the message that began at `start`.
    pub fn descriptor(&mut self, start: usize, fd: Rc<OwnedFd>) {
        self.descriptors.push_back((self.position(start), fd));
    }

    /// A whole message made of words only.
    pub fn message(&mut self, object: u32, opcode: u16, words: &[u32]) {
        let start = self.begin(object, opcode);
        for value in words {
            self.word(*value);
        }
        self.finish(start);
    }

    fn position(&self, at: usize) -> u64 {
        self.total + (at - self.sent) as u64
    }

    /// Sends what the socket takes. True once nothing is left.
    ///
    /// A descriptor may arrive before its message but never after it, and not long before it either: the other side
    /// has room for a few only. So a piece ends where the message of the first descriptor begins that no longer fits.
    pub fn flush(&mut self, socket: impl AsFd) -> Result<bool, Errno> {
        while self.sent < self.bytes.len() {
            let beside = self.descriptors.len().min(DESCRIPTORS_PER_SEND);
            let end = match self.descriptors.get(beside) {
                Some((at, _)) if *at > self.total => self.sent + (*at - self.total) as usize,
                _ => self.bytes.len(),
            };
            let piece = [IoSlice::new(&self.bytes[self.sent..end])];
            let fds: Vec<BorrowedFd<'_>> = self
                .descriptors
                .iter()
                .take(beside)
                .map(|(_, fd)| fd.as_fd())
                .collect();
            let mut space =
                [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(DESCRIPTORS_PER_SEND))];
            let mut control = SendAncillaryBuffer::new(&mut space);
            if !fds.is_empty() {
                control.push(SendAncillaryMessage::ScmRights(&fds));
            }
            let sent = match sendmsg(
                &socket,
                &piece,
                &mut control,
                SendFlags::NOSIGNAL | SendFlags::DONTWAIT,
            ) {
                Ok(sent) => sent,
                Err(Errno::INTR) => continue,
                Err(Errno::AGAIN) => return Ok(false),
                Err(error) => return Err(error),
            };
            self.descriptors.drain(..beside);
            self.sent += sent;
            self.total += sent as u64;
        }
        self.bytes.clear();
        self.sent = 0;
        if self.bytes.capacity() > KEEP_CAPACITY {
            self.bytes.shrink_to(KEEP_CAPACITY);
        }
        Ok(true)
    }

    /// Forgets the bytes that have gone out while others still wait.
    pub fn compact(&mut self) {
        if self.sent > KEEP_CAPACITY {
            self.bytes.drain(..self.sent);
            self.sent = 0;
        }
    }

    /// Drops everything. The other side is gone.
    pub fn clear(&mut self) {
        *self = Outbox::default();
    }

    /// What waits, as it would arrive. For tests.
    #[cfg(test)]
    pub fn take(&mut self) -> (Vec<u8>, VecDeque<OwnedFd>) {
        let bytes = self.bytes[self.sent..].to_vec();
        let fds = self
            .descriptors
            .drain(..)
            .map(|(_, fd)| fd.try_clone().expect("a descriptor"))
            .collect();
        self.total += bytes.len() as u64;
        self.bytes.clear();
        self.sent = 0;
        (bytes, fds)
    }
}

/// What has arrived from one side and isn't used yet.
#[derive(Debug, Default)]
pub struct Inbox {
    /// The start of a message that hasn't arrived completely.
    rest: Vec<u8>,
    pub descriptors: VecDeque<OwnedFd>,
}

/// What reading a socket led to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Arrived {
    /// This many bytes at the start of the scratch buffer.
    Bytes(usize),
    Nothing,
    /// The other side has closed the connection.
    End,
}

/// Why a side can't be read any more.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unreadable {
    Socket(Errno),
    /// This process had no room left for a descriptor, so one is missing now.
    DescriptorLost,
    TooManyDescriptors,
}

impl Inbox {
    /// Reads once into `scratch`, after the piece that was left over last time.
    pub fn receive(
        &mut self,
        socket: impl AsFd,
        scratch: &mut [u8],
    ) -> Result<Arrived, Unreadable> {
        let left = self.rest.len();
        let mut space =
            [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(DESCRIPTORS_PER_RECEIVE))];
        let mut control = RecvAncillaryBuffer::new(&mut space);
        let got = loop {
            let mut room = [IoSliceMut::new(&mut scratch[left..])];
            match recvmsg(
                &socket,
                &mut room,
                &mut control,
                RecvFlags::CMSG_CLOEXEC | RecvFlags::DONTWAIT,
            ) {
                Ok(got) => break got,
                Err(Errno::INTR) => continue,
                Err(Errno::AGAIN) => return Ok(Arrived::Nothing),
                Err(error) => return Err(Unreadable::Socket(error)),
            }
        };
        for message in control.drain() {
            if let RecvAncillaryMessage::ScmRights(fds) = message {
                self.descriptors.extend(fds);
            }
        }
        if got.flags.contains(ReturnFlags::CTRUNC) {
            return Err(Unreadable::DescriptorLost);
        }
        if self.descriptors.len() > MOST_LOOSE_DESCRIPTORS {
            return Err(Unreadable::TooManyDescriptors);
        }
        if got.bytes == 0 {
            return Ok(Arrived::End);
        }
        scratch[..left].copy_from_slice(&self.rest);
        self.rest.clear();
        Ok(Arrived::Bytes(left + got.bytes))
    }

    /// Keeps the piece that wasn't a whole message for the next time.
    pub fn keep(&mut self, rest: &[u8]) {
        self.rest.extend_from_slice(rest);
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::net::UnixStream;

    use super::*;

    fn descriptor() -> Rc<OwnedFd> {
        Rc::new(std::fs::File::open("/dev/null").expect("/dev/null").into())
    }

    #[test]
    fn a_header_waits_for_the_whole_message() {
        let mut out = Outbox::default();
        out.message(7, 3, &[1, 2]);
        let (bytes, _) = out.take();
        assert_eq!(Header::read(&bytes[..4]), Ok(None));
        assert_eq!(Header::read(&bytes[..12]), Ok(None));
        assert_eq!(
            Header::read(&bytes),
            Ok(Some(Header {
                object: 7,
                opcode: 3,
                size: 16
            }))
        );
    }

    #[test]
    fn sizes_that_cannot_be_are_refused() {
        for size in [0u32, 4, 7, 9, 4100, 65532] {
            let mut bytes = 1u32.to_ne_bytes().to_vec();
            bytes.extend_from_slice(&(size << 16).to_ne_bytes());
            assert_eq!(Header::read(&bytes), Err(BadSize(size as usize)), "{size}");
        }
    }

    #[test]
    fn text_ends_with_a_zero_and_is_padded() {
        for (text, length) in [("", 4), ("abc", 4), ("abcd", 8)] {
            let mut out = Outbox::default();
            let start = out.begin(1, 0);
            out.text(text);
            out.finish(start);
            let (bytes, _) = out.take();
            assert_eq!(bytes.len(), HEADER + 4 + length, "{text}");
            assert_eq!(word(&bytes, HEADER) as usize, text.len() + 1);
            assert_eq!(bytes[HEADER + 4 + text.len()], 0);
        }
    }

    #[test]
    fn a_cancelled_message_leaves_no_trace() {
        let mut out = Outbox::default();
        out.message(1, 1, &[1]);
        let start = out.begin(2, 2);
        out.word(5);
        out.descriptor(start, descriptor());
        out.cancel(start);
        out.message(3, 3, &[]);
        assert_eq!(out.descriptors(), 0);
        let (bytes, _) = out.take();
        assert_eq!(bytes.len(), 12 + 8);
        assert_eq!(word(&bytes, 12), 3);
    }

    /// A hundred descriptors arrive in order, and none of them later than its message.
    #[test]
    fn descriptors_arrive_no_later_than_their_messages() {
        let (a, b) = UnixStream::pair().expect("a pair of sockets");
        let mut out = Outbox::default();
        for index in 0..100 {
            let start = out.begin(index, 0);
            // Messages of different length, so that the pieces end in odd places.
            for _ in 0..index % 7 {
                out.word(index);
            }
            if index % 2 == 0 {
                out.descriptor(start, descriptor());
            }
            out.finish(start);
        }
        assert_eq!(out.flush(&a), Ok(true));
        let mut inbox = Inbox::default();
        let mut scratch = vec![0; 256];
        let mut next = 0;
        while next < 100 {
            let Ok(Arrived::Bytes(length)) = inbox.receive(&b, &mut scratch) else {
                panic!("message {next} is missing")
            };
            let mut at = 0;
            while let Some(header) = Header::read(&scratch[at..length]).expect("a header") {
                assert_eq!(header.object, next);
                if next % 2 == 0 {
                    assert!(
                        inbox.descriptors.pop_front().is_some(),
                        "the descriptor of message {next} is late"
                    );
                }
                at += header.size;
                next += 1;
            }
            let rest = scratch[at..length].to_vec();
            inbox.keep(&rest);
            assert!(
                inbox.descriptors.len() <= DESCRIPTORS_PER_SEND,
                "too many descriptors ahead of their messages"
            );
        }
        assert!(inbox.descriptors.is_empty());
    }

    #[test]
    fn a_full_socket_keeps_the_rest_for_later() {
        let (a, b) = UnixStream::pair().expect("a pair of sockets");
        let mut out = Outbox::default();
        for index in 0..100_000 {
            out.message(index, 0, &[index, index]);
        }
        let mut inbox = Inbox::default();
        let mut scratch = vec![0; 64 * 1024];
        let mut next = 0;
        assert_eq!(out.flush(&a), Ok(false));
        while next < 100_000 {
            if let Arrived::Bytes(length) = inbox.receive(&b, &mut scratch).expect("bytes") {
                let mut at = 0;
                while let Some(header) = Header::read(&scratch[at..length]).expect("a header") {
                    assert_eq!((header.object, word(&scratch, at + HEADER)), (next, next));
                    at += header.size;
                    next += 1;
                }
                let rest = scratch[at..length].to_vec();
                inbox.keep(&rest);
            }
            out.flush(&a).expect("an open socket");
            out.compact();
        }
        assert!(out.is_empty());
        assert!(out.bytes.capacity() <= KEEP_CAPACITY);
    }

    #[test]
    fn the_end_is_noticed() {
        let (a, b) = UnixStream::pair().expect("a pair of sockets");
        let mut inbox = Inbox::default();
        let mut scratch = [0; 64];
        assert_eq!(inbox.receive(&b, &mut scratch), Ok(Arrived::Nothing));
        drop(a);
        assert_eq!(inbox.receive(&b, &mut scratch), Ok(Arrived::End));
    }

    #[test]
    fn a_flood_of_descriptors_ends_the_connection() {
        let (a, b) = UnixStream::pair().expect("a pair of sockets");
        let mut inbox = Inbox::default();
        let mut scratch = [0; 256];
        let fd = descriptor();
        for _ in 0..200 {
            // One byte with many descriptors: never a message, so nobody takes them.
            let fds = vec![fd.as_fd(); DESCRIPTORS_PER_SEND];
            let mut space =
                [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(DESCRIPTORS_PER_SEND))];
            let mut control = SendAncillaryBuffer::new(&mut space);
            control.push(SendAncillaryMessage::ScmRights(&fds));
            sendmsg(&a, &[IoSlice::new(&[0])], &mut control, SendFlags::empty()).expect("sent");
            match inbox.receive(&b, &mut scratch) {
                Ok(Arrived::Bytes(length)) => {
                    let rest = scratch[..length].to_vec();
                    inbox.keep(&rest);
                }
                Err(Unreadable::TooManyDescriptors) => return,
                other => panic!("{other:?}"),
            }
        }
        panic!("nobody stopped the flood");
    }
}
