//! The socket of the owner, from both sides. A message is four bytes with its length, in the order of this processor, and then JSON. Firefox
//! does the same.
//!
//! The memory in which a message was is wiped, because there can be secrets in it.
//!
//! # Who speaks
//!
//! The kernel says who has connected. **That isn't who speaks.** A bad program can connect, leave the connection to a child, and turn into
//! the real window of Doma Keys with `exec`. It stays the same process, so whoever looks at it then sees Doma's own file. Two things together
//! stop that:
//!
//! 1. The kernel says for each message which process has sent it (`SO_PASSCRED`), and only the one that has connected counts. The child is
//!    another one.
//! 2. After the service has looked, it sends a random number, and hears nobody who doesn't send it back first ([`greet`]). What was sent
//!    before the `exec` can't know the number.
//!
//! So whoever answers is the program that was looked at. And a program looks at who listens, before it sends a password there.

use crate::apps;
use crate::core::{Core, Values};
use crate::entry::{Details, Id, Kind, NewEntry, field};
use crate::github::{self, Does};
use crate::one_password::{Now, Wish};
use crate::request::{Compared, Event, Find, Kept, Name, Reason, Refusal, Reply, Request, Wants};
use crate::{Asker, Hint, May, Role, Row, Secret, State, Status, Travel, Use, may};
use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use rustix::event::{PollFd, PollFlags, poll};
use rustix::io::Errno;
use rustix::net::{
    RecvAncillaryBuffer, RecvAncillaryMessage, RecvFlags, SendAncillaryBuffer,
    SendAncillaryMessage, SendFlags,
};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::io::{self, ErrorKind, IoSlice, IoSliceMut, Write};
use std::mem::MaybeUninit;
use std::os::fd::{AsRawFd, BorrowedFd, FromRawFd, OwnedFd};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::Duration;
use zeroize::Zeroizing;

/// Only a build for tests believes the environment. Every program of the owner can write `export DOMA_KEYS=…` into `~/.profile`, and then
/// the real window would hand the password of the sign-in to a false service.
/// **No feature decides this:** Cargo gives a program the features that any other package of the same build wants.
const IS_A_TRIAL: bool = cfg!(any(test, debug_assertions));

/// Where the sockets are. On a virtual screen, it is a folder of that screen, and `DOMA_KEYS` can name another one for a test. `None` for a
/// finished build that somebody has started like that: it finds no Doma Keys then, and never the owner's real one.
///
/// | Socket | For whom |
/// | --- | --- |
/// | `sign-in` | Root: PAM and the lock screen, with the password |
/// | `owner` | The owner, with the messages of this crate |
/// | `ssh` | The owner: the SSH agent, `SSH_AUTH_SOCK` |
/// | `gh` | The owner: `http_unix_socket` of `gh`. The user `doma-keys-github` answers there |
/// | `github` | That user, with [`Request::GitHubToken`] |
/// | `firefox/socket` | The owner, also in the room of Firefox |
pub fn folder() -> Option<PathBuf> {
    let named = |name| std::env::var_os(name).map(PathBuf::from);
    match (named("DOMA_KEYS"), named("DOMA_SCREEN")) {
        (None, None) => Some("/run/doma-keys".into()),
        _ if !IS_A_TRIAL => None,
        (Some(folder), _) => Some(folder).filter(|folder| folder.is_absolute()),
        (None, Some(_)) => {
            let own = named("XDG_RUNTIME_DIR").filter(|folder| folder.is_absolute());
            Some(own?.join("doma-keys"))
        }
    }
}

/// The whole set for the repository, or everything that 1Password had, fits many times over.
pub const LONGEST: usize = 64 << 20;
/// For everybody whose messages are short: programs, and whoever hasn't said yet who they are.
pub const LONGEST_OF_A_PROGRAM: usize = 1 << 20;
/// The session bus, and more files of oo7 than anybody has.
const FILES: usize = 16;
/// So many programs at the same time, each with a message of its longest. Doma's own parts have more places, so nobody can take them all.
const PROGRAMS: usize = 64;
const EVERYBODY: usize = 128;

/// Whoever has connected, held by the kernel from that moment, so that its number can't go to another one.
#[derive(Debug, Clone)]
pub struct Peer {
    process: Arc<OwnedFd>,
    pid: i32,
    user: u32,
}

impl Peer {
    /// Whoever is at the other end. From now on, the kernel also says who has sent each message.
    pub fn of(stream: &UnixStream) -> io::Result<Peer> {
        rustix::net::sockopt::set_socket_passcred(stream, true)?;
        let (mut held, mut size): (libc::c_int, _) =
            (-1, size_of::<libc::c_int>() as libc::socklen_t);
        let into = std::ptr::from_mut(&mut held).cast();
        let (socket, level, what) = (stream.as_raw_fd(), libc::SOL_SOCKET, libc::SO_PEERPIDFD);
        // SAFETY: the kernel writes one number of the size that it is told.
        if unsafe { libc::getsockopt(socket, level, what, into, &mut size) } != 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: a new file descriptor that belongs to nobody else.
        let process = Arc::new(unsafe { OwnedFd::from_raw_fd(held) });
        let who = rustix::net::sockopt::socket_peercred(stream)?;
        Ok(Peer {
            process,
            pid: who.pid.as_raw_nonzero().get(),
            user: who.uid.as_raw(),
        })
    }

    /// For [`Core::who`].
    pub fn process(&self) -> Arc<OwnedFd> {
        self.process.clone()
    }

    pub fn pid(&self) -> i32 {
        self.pid
    }

    /// The number of its user.
    pub fn user(&self) -> u32 {
        self.user
    }

    /// While it runs, its number is its own.
    fn is_there(&self) -> bool {
        let mut ends = [PollFd::new(&*self.process, PollFlags::IN)];
        let now = rustix::time::Timespec::default();
        matches!(poll(&mut ends, Some(&now)), Ok(0))
    }
}

struct Count(usize);

impl Write for Count {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0 += bytes.len();
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Sends one message, with files if there are any.
pub fn send(
    stream: &UnixStream,
    message: &impl Serialize,
    files: &[BorrowedFd<'_>],
) -> io::Result<()> {
    // Its length first, so that the memory never moves and leaves a copy behind.
    let mut count = Count(0);
    serde_json::to_writer(&mut count, message)?;
    if count.0 > LONGEST {
        return Err(io::Error::other("That is too long for Doma Keys."));
    }
    let mut whole = Zeroizing::new(Vec::with_capacity(count.0 + 4));
    whole.extend((count.0 as u32).to_ne_bytes());
    serde_json::to_writer(&mut *whole, message)?;
    let mut sent = 0;
    if !files.is_empty() {
        let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(FILES))];
        let mut along = SendAncillaryBuffer::new(&mut space);
        if !along.push(SendAncillaryMessage::ScmRights(files)) {
            return Err(io::Error::other("These are too many files."));
        }
        let part = [IoSlice::new(&whole)];
        sent = rustix::net::sendmsg(stream, &part, &mut along, SendFlags::NOSIGNAL)?;
    }
    let mut stream = stream;
    stream.write_all(&whole[sent..])
}

/// One piece, and 0 at the end. With `from`, it has to be from there.
fn piece(
    stream: &UnixStream,
    into: &mut [u8],
    files: &mut Vec<OwnedFd>,
    from: Option<&Peer>,
) -> io::Result<usize> {
    let mut space =
        [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(FILES), ScmCredentials(1))];
    let mut along = RecvAncillaryBuffer::new(&mut space);
    let mut rest = [IoSliceMut::new(into)];
    let got = loop {
        match rustix::net::recvmsg(stream, &mut rest, &mut along, RecvFlags::CMSG_CLOEXEC) {
            Err(rustix::io::Errno::INTR) => {}
            got => break got?.bytes,
        }
    };
    let mut sender = None;
    for message in along.drain() {
        match message {
            RecvAncillaryMessage::ScmRights(more) => files.extend(more),
            RecvAncillaryMessage::ScmCredentials(who) => {
                sender = Some(who.pid.as_raw_nonzero().get())
            }
            _ => {}
        }
    }
    if got > 0 && from.is_some_and(|from| sender != Some(from.pid)) {
        let why = "a message from another program than the one that has connected";
        return Err(io::Error::new(ErrorKind::PermissionDenied, why));
    }
    Ok(got)
}

/// Fills all of it. `Ok(false)` if the other end has closed before the first byte. With `from`, every single piece has to be from there: a
/// message could begin in one process and end in another.
fn fill(
    stream: &UnixStream,
    into: &mut [u8],
    files: &mut Vec<OwnedFd>,
    from: Option<&Peer>,
) -> io::Result<bool> {
    let mut filled = 0;
    while filled < into.len() {
        match (piece(stream, &mut into[filled..], files, from)?, filled) {
            (0, 0) => return Ok(false),
            (0, _) => return Err(ErrorKind::UnexpectedEof.into()),
            (got, _) => filled += got,
        }
    }
    Ok(true)
}

/// Hears only the program that has connected, for a language that has no greeting, such as that of the SSH agent. Somebody who has the same
/// connection from it ends the talk.
///
/// **That leaves one gap:** what a program sends before it turns into another one looks as if that one had said it. So look at who it is
/// after each message, and give such a program nothing that it couldn't have by starting the other one.
#[derive(Debug, Clone, Copy)]
pub struct Heard<'a> {
    stream: &'a UnixStream,
    from: &'a Peer,
}

impl<'a> Heard<'a> {
    pub fn new(stream: &'a UnixStream, from: &'a Peer) -> Heard<'a> {
        Heard { stream, from }
    }
}

impl io::Read for Heard<'_> {
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        if into.is_empty() {
            return Ok(0);
        }
        // Files that come along are closed.
        piece(self.stream, into, &mut Vec::new(), Some(self.from))
    }
}

impl Write for Heard<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let mut stream = self.stream;
        stream.write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// The next message with its files, or `None` at the end.
pub fn receive<T: DeserializeOwned>(
    stream: &UnixStream,
    longest: usize,
) -> io::Result<Option<(T, Vec<OwnedFd>)>> {
    receive_from(stream, longest, None)
}

/// The same, and every byte of it has to be from this one, which still has to be there.
///
/// [`ErrorKind::InvalidData`] is a message that nobody here can read, and the next one can follow. Everything else is the end.
pub fn receive_from<T: DeserializeOwned>(
    stream: &UnixStream,
    longest: usize,
    from: Option<&Peer>,
) -> io::Result<Option<(T, Vec<OwnedFd>)>> {
    let Some((text, files)) = receive_text(stream, longest, from)? else {
        return Ok(None);
    };
    // The usual error repeats what it couldn't read, and that could be a password at the wrong place.
    let message = serde_json::from_slice(&text).map_err(|_| {
        io::Error::new(
            ErrorKind::InvalidData,
            "a message that nobody here can read",
        )
    })?;
    Ok(Some((message, files)))
}

/// A message as it came. It is wiped afterwards, because a password can be in it.
pub type Text = Zeroizing<Vec<u8>>;

/// The same before anybody has read it, for whoever wants to answer also what can't be read.
pub fn receive_text(
    stream: &UnixStream,
    longest: usize,
    from: Option<&Peer>,
) -> io::Result<Option<(Text, Vec<OwnedFd>)>> {
    let mut files = Vec::new();
    let mut length = [0; 4];
    if !fill(stream, &mut length, &mut files, from)? {
        return Ok(None);
    }
    let length = u32::from_ne_bytes(length) as usize;
    if length > longest {
        return Err(io::Error::other(format!("a message of {length} bytes")));
    }
    let mut text = Zeroizing::new(vec![0; length]);
    if length > 0 && !fill(stream, &mut text, &mut files, from)? {
        return Err(ErrorKind::UnexpectedEof.into());
    }
    // After the last byte, so that the number was still its own when that was sent.
    if from.is_some_and(|from| !from.is_there()) {
        return Err(ErrorKind::ConnectionAborted.into());
    }
    Ok(Some((text, files)))
}

/// The first message in both directions. See [above](self).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Greeting {
    pub number: String,
    /// Only from the messenger of Firefox, see [`crate::firefox::FromPage::is_driven`].
    pub is_driven: bool,
}

/// How long somebody may take to answer.
const PATIENCE: Duration = Duration::from_secs(10);

fn random<const N: usize>() -> io::Result<[u8; N]> {
    let mut bytes = [0_u8; N];
    let got = rustix::rand::getrandom(&mut bytes, rustix::rand::GetRandomFlags::empty())?;
    match got == N {
        true => Ok(bytes),
        false => Err(io::Error::other("This computer has no random numbers.")),
    }
}

/// Sends a number that nobody can know, and hears it from the one who has connected. **Look at who that is first, and then call this.**
pub fn greet(stream: &UnixStream, peer: &Peer) -> io::Result<Greeting> {
    let bytes = random::<16>()?;
    let number: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
    let own = Greeting {
        number,
        ..Greeting::default()
    };
    send(stream, &own, &[])?;
    stream.set_read_timeout(Some(PATIENCE))?;
    let answer = receive_from::<Greeting>(stream, 1024, Some(peer))?;
    stream.set_read_timeout(None)?;
    let answer = answer.map(|(answer, _)| answer);
    answer
        .filter(|answer| answer.number == own.number)
        .ok_or_else(|| {
            let why = "somebody who hasn't heard the number";
            io::Error::new(ErrorKind::PermissionDenied, why)
        })
}

/// The user who has made this socket. In a room, its process has no number, so rustix would only see an error.
fn listener(stream: &UnixStream) -> io::Result<u32> {
    // SAFETY: three numbers, and 0 is one of each.
    let mut who: libc::ucred = unsafe { std::mem::zeroed() };
    let mut size = size_of::<libc::ucred>() as libc::socklen_t;
    let into = std::ptr::from_mut(&mut who).cast();
    let (socket, level, what) = (stream.as_raw_fd(), libc::SOL_SOCKET, libc::SO_PEERCRED);
    // SAFETY: the kernel writes these three numbers, and is told how much room they have.
    if unsafe { libc::getsockopt(socket, level, what, into, &mut size) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(who.uid)
}

/// Root, or in a room somebody whom it doesn't know: there is only the owner in there, so it can't be one of the owner's programs.
fn may_listen(user: u32, own: u32) -> bool {
    const NOBODY: u32 = 65534;
    user == 0 || user == NOBODY && own != NOBODY || IS_A_TRIAL && user == own
}

/// The other side. **Checks who listens before anything is said:** systemd has made the real socket, and nobody but root could.
pub fn greet_back(stream: &UnixStream, is_driven: bool) -> io::Result<()> {
    if !may_listen(listener(stream)?, rustix::process::getuid().as_raw()) {
        return Err(ErrorKind::PermissionDenied.into());
    }
    let greeting = receive::<Greeting>(stream, 1024)?;
    let (greeting, _) = greeting.ok_or(ErrorKind::UnexpectedEof)?;
    send(
        stream,
        &Greeting {
            is_driven,
            ..greeting
        },
        &[],
    )
}

fn reach(socket: &Path) -> Result<UnixStream, Refusal> {
    let stream = UnixStream::connect(socket).map_err(|_| Refusal::NotThere)?;
    greet_back(&stream, false).map_err(|_| Refusal::NotThere)?;
    Ok(stream)
}

/// Waits until something is new in the folder of this socket, or in the one around it. For a program that is there before Doma Keys is. The
/// kernel says it, so nobody asks again and again.
pub fn wait_for(socket: &Path) -> io::Result<()> {
    use rustix::fs::inotify::{self, CreateFlags, WatchFlags};
    let news = inotify::init(CreateFlags::CLOEXEC)?;
    let what = WatchFlags::CREATE | WatchFlags::MOVED_TO | WatchFlags::ATTRIB | WatchFlags::ONLYDIR;
    let folders = socket.ancestors().skip(1).take(2);
    let watched = folders.filter(|folder| inotify::add_watch(&news, *folder, what).is_ok());
    if watched.count() == 0 {
        return Err(ErrorKind::NotFound.into());
    }
    let mut space = [MaybeUninit::uninit(); 4096];
    inotify::Reader::new(&news, &mut space).next()?;
    Ok(())
}

/// One question after the other, for a program. It waits for each answer, also while the owner thinks about it.
#[derive(Debug)]
pub struct Client {
    socket: PathBuf,
    stream: UnixStream,
}

/// Another kind of answer than the question has comes from a service that is newer than anybody knows.
macro_rules! expect {
    ($answer:expr, $kind:ident) => {
        match $answer? {
            Reply::$kind(value) => Ok(value),
            _ => Err(Refusal::Other(
                "Doma Keys gave another kind of answer.".into(),
            )),
        }
    };
}

impl Client {
    pub fn connect() -> Result<Client, Refusal> {
        Client::at(&folder().ok_or(Refusal::NotThere)?.join("owner"))
    }

    pub fn at(socket: &Path) -> Result<Client, Refusal> {
        let stream = reach(socket)?;
        let socket = socket.into();
        Ok(Client { socket, stream })
    }

    pub fn ask(&mut self, request: &Request) -> Result<Reply, Refusal> {
        self.ask_with(request, &[])
    }

    pub fn ask_with(
        &mut self,
        request: &Request,
        files: &[BorrowedFd<'_>],
    ) -> Result<Reply, Refusal> {
        if send(&self.stream, request, files).is_err() {
            // The service was replaced since the last question. It hasn't got this one, so nothing is done twice.
            self.stream = reach(&self.socket)?;
            send(&self.stream, request, files).map_err(|_| Refusal::NotThere)?;
        }
        match receive::<Result<Reply, Refusal>>(&self.stream, LONGEST) {
            Ok(Some((answer, _))) => answer,
            Ok(None) => Err(Refusal::NotThere),
            // From a newer service.
            Err(error) => Err(Refusal::Other(format!(
                "The answer of Doma Keys can't be read: {error}."
            ))),
        }
    }

    pub fn status(&mut self) -> Result<Status, Refusal> {
        expect!(self.ask(&Request::Status), Status)
    }

    pub fn unlock(&mut self, password: Secret) -> Result<Status, Refusal> {
        expect!(self.ask(&Request::Unlock { password }), Status)
    }

    pub fn names(&mut self) -> Result<Vec<Name>, Refusal> {
        expect!(self.ask(&Request::Names), Names)
    }

    /// Without `fields`, all values of the entry.
    pub fn give(&mut self, find: Find, fields: &[&str], wants: Wants) -> Result<Values, Refusal> {
        let fields = fields.iter().map(|field| (*field).to_owned()).collect();
        let give = Request::Give {
            find,
            fields,
            wants,
        };
        expect!(self.ask(&give), Values)
    }

    pub fn keep(&mut self, entry: NewEntry, replaces: bool) -> Result<Kept, Refusal> {
        expect!(self.ask(&Request::Keep { entry, replaces }), Kept)
    }

    pub fn compare(&mut self, entry: NewEntry) -> Result<Compared, Refusal> {
        expect!(self.ask(&Request::Compare { entry }), Compared)
    }

    /// See [`Request::LeftFile`].
    pub fn left_file(&mut self, id: Option<&Id>, file: &str) -> Result<(), Refusal> {
        let (id, file) = (id.cloned(), file.to_owned());
        self.ask(&Request::LeftFile { id, file }).map(drop)
    }

    pub fn rows(&mut self) -> Result<Vec<Row>, Refusal> {
        expect!(self.ask(&Request::Rows { apps: false }), Rows)
    }

    pub fn details(&mut self, id: &Id) -> Result<Details, Refusal> {
        let details = self.ask(&Request::Details { id: id.clone() });
        let details: Result<Box<Details>, Refusal> = expect!(details, Details);
        Ok(*details?)
    }

    pub fn show(&mut self, id: &Id, field: &str, why: Reason) -> Result<Secret, Refusal> {
        let show = Request::Show {
            id: id.clone(),
            field: field.into(),
            since: None,
            why,
        };
        expect!(self.ask(&show), Secret)
    }

    pub fn hints(&mut self) -> Result<Vec<Hint>, Refusal> {
        expect!(self.ask(&Request::ToLookAt), Hints)
    }

    /// The five letters of each question about leaked passwords.
    pub fn leak_questions(&mut self) -> Result<Vec<String>, Refusal> {
        expect!(self.ask(&Request::LeakQuestions), Leaks)
    }

    /// Those that were in the list, also the ignored ones. An older service only says what isn't ignored.
    pub fn found_leaks(&mut self) -> Result<Vec<Hint>, Refusal> {
        match self.ask(&Request::FoundLeaks) {
            Err(Refusal::NotKnown) => self.hints(),
            answer => expect!(answer, Hints),
        }
    }

    /// The key of an app in a room, as bytes. Only for the portal.
    pub fn room_key(&mut self, app: &str) -> Result<Zeroizing<Vec<u8>>, Refusal> {
        let key: Result<Secret, Refusal> =
            expect!(self.ask(&Request::RoomKey { app: app.into() }), Secret);
        let key = BASE64_STANDARD.decode(key?.reveal()).map(Zeroizing::new);
        key.map_err(|_| Refusal::Other("The key of this app isn't whole.".into()))
    }

    /// Hears what happens from now on. The first one says how things are.
    pub fn watch(self) -> Result<Events, Refusal> {
        self.listen(&Request::Watch, &[])
    }

    /// For the part on the desktop: `files` are the open connection to the session bus and the files of oo7.
    pub fn be_the_desk(self, files: &[BorrowedFd<'_>]) -> Result<Events, Refusal> {
        self.listen(&Request::Desk, files)
    }

    /// For `doma-keys-link`: from now on, [`crate::link::serve`] answers the service on this connection.
    pub fn be_the_link(mut self) -> Result<UnixStream, Refusal> {
        self.ask(&Request::Link)?;
        Ok(self.stream)
    }

    fn listen(mut self, request: &Request, files: &[BorrowedFd<'_>]) -> Result<Events, Refusal> {
        self.ask_with(request, files)?;
        Ok(Events(self.stream))
    }
}

/// Waits for each event, and ends with the service.
#[derive(Debug)]
pub struct Events(UnixStream);

impl Events {
    /// Another thread can end the waiting by shutting this one down.
    pub fn stream(&self) -> &UnixStream {
        &self.0
    }
}

impl Iterator for Events {
    type Item = Event;

    fn next(&mut self) -> Option<Event> {
        loop {
            match receive(&self.0, LONGEST) {
                Ok(event) => return event.map(|(event, _)| event),
                // One that nobody here knows is from a newer service.
                Err(error) if error.kind() == ErrorKind::InvalidData => {}
                Err(_) => return None,
            }
        }
    }
}

/// Answers everybody who connects, each in a thread of its own. `who` finds out who it is, with [`Core::who`], and is asked once for each
/// connection. `None` hangs up.
pub fn serve(
    listener: UnixListener,
    core: Arc<dyn Core>,
    who: impl Fn(&Peer) -> Option<Asker> + Send + Sync + 'static,
) -> io::Result<()> {
    let who = Arc::new(who);
    let (all, programs) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
    loop {
        let (stream, core, who) = (next(&listener)?, core.clone(), who.clone());
        let Some(place) = Taken::one_of(&all, EVERYBODY) else {
            continue;
        };
        let programs = programs.clone();
        begin("owner", move || {
            let _place = place;
            let Ok(peer) = Peer::of(&stream) else { return };
            let Some(by) = who(&peer) else { return };
            let mut _among_programs = None;
            if !by.role.is_ours() {
                _among_programs = Taken::one_of(&programs, PROGRAMS);
                if _among_programs.is_none() {
                    return;
                }
            }
            if greet(&stream, &peer).is_ok() {
                // Whoever hangs up has heard enough, and whoever sends nonsense gets no answer.
                let _ = talk(&stream, &*core, &by, Some(&peer));
            }
        });
    }
}

/// Whoever connects next. **Nobody can end this from outside,** because the service ends with each of its front ends: if a program has so many
/// connections open that there is no number left for another file, this waits until some of them are gone.
pub fn next(listener: &UnixListener) -> io::Result<UnixStream> {
    loop {
        let error = match listener.accept() {
            Ok((stream, _)) => return Ok(stream),
            Err(error) => error,
        };
        match Errno::from_io_error(&error) {
            Some(Errno::CONNABORTED | Errno::INTR) => {}
            Some(Errno::MFILE | Errno::NFILE | Errno::NOBUFS | Errno::NOMEM) => {
                // Asking again at once would keep a processor busy.
                thread::sleep(Duration::from_millis(200));
            }
            _ => return Err(error),
        }
    }
}

/// A thread for one connection. Without room for one, it hangs up.
pub fn begin(name: &str, work: impl FnOnce() + Send + 'static) {
    let _ = thread::Builder::new().name(name.into()).spawn(work);
}

/// A place at the socket, until it is dropped.
struct Taken(Arc<AtomicUsize>);

impl Taken {
    fn one_of(taken: &Arc<AtomicUsize>, most: usize) -> Option<Taken> {
        let place = Taken(taken.clone());
        (taken.fetch_add(1, Ordering::Relaxed) < most).then_some(place)
    }
}

impl Drop for Taken {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

/// One connection, until its end. Every message has to be from `peer`.
pub fn talk(
    stream: &UnixStream,
    core: &dyn Core,
    by: &Asker,
    peer: Option<&Peer>,
) -> io::Result<()> {
    let longest = match by.role {
        Role::Window | Role::Carrier => LONGEST,
        _ => LONGEST_OF_A_PROGRAM,
    };
    loop {
        let (request, files) = match receive_from::<Request>(stream, longest, peer) {
            Ok(Some(request)) => request,
            Ok(None) => return Ok(()),
            // From a newer program. It can ask for something else.
            Err(error) if error.kind() == ErrorKind::InvalidData => {
                send(stream, &Err::<Reply, _>(Refusal::NotKnown), &[])?;
                continue;
            }
            Err(error) => return Err(error),
        };
        let feed = match (&request, may(by.role, &request)) {
            (_, May::No) => None,
            (Request::Watch, _) => Some(core.watch()),
            (Request::Desk, _) => Some(core.desk(files)),
            (Request::Link, _) => {
                send(stream, &Ok::<_, Refusal>(Reply::Done), &[])?;
                core.link(crate::link::Link::new(stream.try_clone()?, peer.cloned()));
                // The other way round from here on.
                return Ok(());
            }
            // The process of `gh` is the one that asks. Without it, nobody could say who that is.
            (Request::GitHubToken { .. }, _) => {
                let gh = files.into_iter().next().map(Arc::new);
                let gh = gh
                    .and_then(|process| core.who(process))
                    .map(Asker::for_github);
                let answer = match gh {
                    Some(gh) => answer(core, &gh, request),
                    None => Err(Refusal::NotForYou),
                };
                send(stream, &answer, &[])?;
                continue;
            }
            _ => None,
        };
        let Some(feed) = feed else {
            send(stream, &answer(core, by, request), &[])?;
            continue;
        };
        send(stream, &Ok::<_, Refusal>(Reply::Done), &[])?;
        feed.send(Event::Status(core.status()));
        let is_program = !by.role.is_ours();
        return thread::scope(|scope| {
            scope.spawn(|| {
                while let Some(event) = feed.next() {
                    // When something is used or changed is nobody else's business.
                    if is_program && !matches!(event, Event::Status(_)) {
                        continue;
                    }
                    if send(stream, &event, &[]).is_err() {
                        break;
                    }
                }
                let _ = stream.shutdown(std::net::Shutdown::Both);
            });
            // Nothing more comes, so this is the end.
            let _ = receive::<Request>(stream, 0);
            feed.close();
            Ok(())
        });
    }
}

/// Whether this can be answered now. **What is new needs it open,** unless somebody has thought about it.
fn works_now(core: &dyn Core, request: &Request) -> bool {
    match request {
        Request::Status
        | Request::Unlock { .. }
        | Request::Lock
        | Request::Watch
        | Request::Desk
        | Request::Chosen { .. }
        | Request::Link
        | Request::Look
        // Something can be ready for the repository.
        | Request::Exchange { .. }
        | Request::Sent { .. } => true,
        // These two find only what a permission still covers.
        Request::Give { .. } | Request::GitHubToken { .. } => true,
        // An app that starts with the session.
        Request::RoomKey { .. } => core.wait_open(true, Duration::from_secs(20)),
        Request::StartAnew => core.status().is_stuck(),
        // They repair what no password opens. While it is only locked, the password does that.
        Request::Words { .. } if core.status().is_stuck() => true,
        _ => core.wait_open(false, Duration::from_secs(5)),
    }
}

/// What comes of a request. **This is the only way from the socket to an entry,** in the real service and in the made-up one.
pub fn answer(core: &dyn Core, by: &Asker, request: Request) -> Result<Reply, Refusal> {
    let may = may(by.role, &request);
    if may == May::No {
        return Err(Refusal::NotForYou);
    }
    if !works_now(core, &request) {
        return Err(Refusal::Locked);
    }
    match request {
        Request::Status => Ok(Reply::Status(core.status())),
        Request::Names => {
            let rows = core.rows().into_iter();
            let rows = rows.filter(|row| row.deleted.is_none() && row.kind.is_for_programs());
            let name = |row: Row| Name {
                kind: row.kind,
                title: row.title,
                values: row.values,
                ends: row.ends,
                from: row.from,
                was_in: row.was_in,
            };
            Ok(Reply::Names(rows.map(name).collect()))
        }
        // While it is locked, a permission that still runs counts, and `rows` has nothing else then.
        Request::Give {
            find,
            fields,
            wants,
        } => give(core, by, &find, &fields, wants),
        Request::Keep { entry, replaces } => keep(core, by, entry, replaces),
        Request::Compare { entry } => core.compare(&entry).map(Reply::Compared),
        Request::Rows { apps: false } => Ok(Reply::Rows(core.rows())),
        Request::Rows { apps: true } => {
            let apps = core.apps()?.into_iter();
            Ok(Reply::Rows(apps.map(|details| details.row).collect()))
        }
        Request::Details { id } => Ok(Reply::Details(Box::new(core.details(&id)?))),
        Request::Show {
            id,
            field,
            since: None,
            why,
        } => {
            let mut values = core.click(by, &id, &shown(why, &field), &[&field])?;
            let (_, value) = values.pop().ok_or(Refusal::NoSuchEntry)?;
            Ok(Reply::Secret(apps::shown(&field, value)))
        }
        // An earlier value.
        Request::Show { ref field, .. } => {
            let field = field.clone();
            match core.more(by, request)? {
                Reply::Secret(value) => Ok(Reply::Secret(apps::shown(&field, value))),
                other => Ok(other),
            }
        }
        Request::Change { id, fields } => {
            let names = fields.iter().map(|(name, _)| name.clone()).collect();
            let what = Use::Change { fields: names };
            let fields = fields.into_iter().map(|(name, value)| {
                let value = value.map(|value| apps::typed(&name, value));
                (name, value)
            });
            core.change(by, &id, fields.collect(), &what)
                .map(|()| Reply::Done)
        }
        Request::Delete { ids } => core.delete(by, &ids).map(|()| Reply::Done),
        Request::RoomKey { app } => room_key(core, by, &app).map(Reply::Secret),
        Request::GitHubToken {
            command,
            method,
            path,
            query,
        } => {
            let does = github::does(&method, &path, query.as_deref());
            if does == Does::Unclear {
                let why = "Doma Keys can't tell what this would do at GitHub, so it doesn't let it through.";
                return Err(Refusal::Other(why.into()));
            }
            let what = Use::GitHub { command, does };
            let row = found(core, &Find::From(github::TOKEN.into()));
            if let Err(Refusal::Locked) = row {
                core.is_locked_for(by, None, &what);
            }
            let row = row?;
            let mut values = core.use_it(by, &row.id, &what, &[field::TOKEN])?;
            let (_, token) = values.pop().ok_or(Refusal::NoSuchEntry)?;
            Ok(Reply::Secret(token))
        }
        // The window of the guard asks these, in place of a warning of the window itself.
        Request::Export { how } => {
            let is_open = how == crate::How::Table;
            core.consent(by, &Use::Export { is_open })?;
            core.more(by, Request::Export { how })
        }
        Request::LetIn { name, code } => {
            let what = Use::LetIn {
                name: name.clone(),
                code: code.clone(),
            };
            core.consent(by, &what)?;
            core.more(by, Request::LetIn { name, code })
        }
        Request::StartAnew => {
            core.consent(by, &Use::StartAnew)?;
            core.more(by, Request::StartAnew)
        }
        Request::OnePassword(Wish::Begin) => {
            let state = core.more(by, Request::OnePassword(Wish::State))?;
            let Reply::OnePassword(state) = state else {
                return Err(Refusal::NotKnown);
            };
            let Now::First(first) = &state.now else {
                return Err(Refusal::Other("There is nothing to begin.".into()));
            };
            let what = Use::ToOnePassword {
                account: state.account().into(),
                logins: first.go,
            };
            core.consent(by, &what)?;
            core.more(by, Request::OnePassword(Wish::Begin))
        }
        Request::NewWords { words } => {
            core.consent(by, &Use::SetWords)?;
            core.more(by, Request::NewWords { words })
        }
        // Later on, wrong words open nothing. The first time, they are the ones from then on.
        Request::Words { words }
            if core.status().state == State::Open && core.status().travel == Travel::NoWords =>
        {
            core.consent(by, &Use::SetWords)?;
            core.more(by, Request::Words { words })
        }
        other => core.more(by, other),
    }
}

/// What the log says about a value that the window gets.
pub fn shown(why: Reason, field: &str) -> Use {
    let field = field.to_owned();
    match why {
        Reason::Copy => Use::Copy { field },
        Reason::File => Use::ToFile { field },
        Reason::Show | Reason::Edit | Reason::Other => Use::Show { field },
    }
}

/// 64 bytes in Base64, always the same ones for this app.
fn room_key(core: &dyn Core, by: &Asker, app: &str) -> Result<Secret, Refusal> {
    if app.is_empty() || app.len() > 255 {
        return Err(Refusal::NotForYou);
    }
    let own = apps::of_room(app);
    // Two apps of one room can ask at the same moment, and then both take the first one.
    let first = || -> Result<Option<Id>, Refusal> {
        let all = core.apps()?.into_iter().map(|entry| entry.row);
        let own = all.filter(|row| row.deleted.is_none() && row.about == own);
        Ok(own
            .min_by_key(|row| (row.made, row.id.clone()))
            .map(|row| row.id))
    };
    if first()?.is_none() {
        let key =
            Zeroizing::new(random::<64>().map_err(|error| Refusal::Other(error.to_string()))?);
        let key = Secret::new(BASE64_STANDARD.encode(*key));
        let new = NewEntry::new(Kind::App, app)
            .with(field::APP, &own)
            .with_secret(field::SAVED, key);
        let what = Use::Keep {
            fields: vec![field::SAVED.into()],
            changes: false,
        };
        core.keep(by, new, false, &what, None)?;
    }
    let id = first()?.ok_or(Refusal::NoSuchEntry)?;
    core.own_app(by, &id)
}

fn keep(core: &dyn Core, by: &Asker, entry: NewEntry, replaces: bool) -> Result<Reply, Refusal> {
    let is_ours = matches!(by.role, Role::Window | Role::Finder);
    if !is_ours && !entry.kind.is_for_programs() {
        return Err(Refusal::NotForYou);
    }
    let there = core.compare(&entry)?.id;
    let there = there.and_then(|id| core.rows().into_iter().find(|row| row.id == id));
    let what = Use::Keep {
        fields: entry.fields.iter().map(|(name, _)| name.clone()).collect(),
        changes: there.is_some(),
    };
    if is_ours {
        return core.keep(by, entry, replaces, &what, None).map(Reply::Kept);
    }
    // The owner decides these in the window. Otherwise a program could have a key of the owner's fit another site.
    if entry.fields.iter().any(|(name, _)| {
        let is_theirs = [field::ASKS, field::SIGNS].iter().any(|own| name == own);
        let moves = name.starts_with(field::WEBSITE);
        is_theirs
            || there.is_some()
                && moves
                && entry.get(name).map(Secret::reveal) != plain_of(core, &there, name).as_deref()
    }) {
        return Err(Refusal::NotForYou);
    }
    // What is new needs no question if the owner has typed it.
    let is_free = by.role == Role::Typed && there.is_none() && !replaces;
    let row = there.unwrap_or_else(|| Row::of_new(&entry));
    let asks = (!is_free).then_some(&row);
    core.keep(by, entry, replaces, &what, asks).map(Reply::Kept)
}

/// The value of a field that isn't secret.
fn plain_of(core: &dyn Core, row: &Option<Row>, name: &str) -> Option<String> {
    let details = core.details(&row.as_ref()?.id).ok()?;
    let mut fields = details.fields.into_iter();
    fields.find(|field| field.name == name)?.value
}

fn give(
    core: &dyn Core,
    by: &Asker,
    find: &Find,
    fields: &[String],
    wants: Wants,
) -> Result<Reply, Refusal> {
    let row = found(core, find)?;
    // A private key works from in here, and there is no reason for a program to have it.
    if row.kind == Kind::SshKey {
        return Err(Refusal::NotForYou);
    }
    // The name for the program, and the one of the field.
    let value = |name: &String| (name.clone(), format!("{}{name}", field::VALUE));
    let fields: Vec<(String, String)> = match (fields, &row.values[..]) {
        ([], []) => vec![(field::TOKEN.into(), field::TOKEN.into())],
        ([], values) => values.iter().map(value).collect(),
        (some, values) => some
            .iter()
            .map(|name| match values.contains(name) {
                true => value(name),
                false => (name.clone(), name.clone()),
            })
            .collect(),
    };
    let known = |name: &str| {
        name.starts_with(field::VALUE)
            || [field::TOKEN, field::USER, field::WEBSITE].contains(&name)
    };
    if !fields.iter().all(|(_, field)| known(field)) {
        return Err(Refusal::NoSuchEntry);
    }
    // Before anybody is asked for nothing.
    let is_missing = |name: &str| match name {
        field::USER => row.user.is_empty(),
        field::WEBSITE => row.websites.is_empty(),
        _ => false,
    };
    if fields.iter().any(|(_, field)| is_missing(field)) {
        return Err(Refusal::NoSuchEntry);
    }
    // What it is for comes from the entry. A program that says something else gets nothing, and nobody is asked.
    let is_for_a_registry = row.is_for_a_registry();
    let what = match wants {
        Wants::Publish {
            what,
            package,
            server,
        } if is_for_a_registry && server.as_deref().is_none_or(|at| row.is_for(at)) => {
            Use::Publish {
                what,
                package,
                registry: row.server().into(),
            }
        }
        Wants::Print => Use::Print,
        Wants::Start { command } if !is_for_a_registry => Use::Start {
            command,
            values: fields.iter().map(|(name, _)| name.clone()).collect(),
        },
        // Everybody can read from crates.io, so nobody needs a token for that.
        Wants::Server { name } if row.from != "cargo:crates-io" && row.is_for(&name) => Use::Read {
            server: row.server().into(),
        },
        _ => return Err(Refusal::OtherServer),
    };
    let names: Vec<&str> = fields.iter().map(|(_, field)| field.as_str()).collect();
    let values = core.use_it(by, &row.id, &what, &names)?;
    if values.len() < fields.len() {
        return Err(Refusal::NoSuchEntry);
    }
    let names = fields.into_iter().map(|(name, _)| name);
    let values = values.into_iter().map(|(_, value)| value);
    Ok(Reply::Values(names.zip(values).collect()))
}

/// The one that a program means. Only among those that are for programs, so nobody finds out whether there is a login at a bank.
pub fn found(core: &dyn Core, find: &Find) -> Result<Row, Refusal> {
    let mut rows = core.rows();
    rows.retain(|row| row.deleted.is_none() && row.kind.is_for_programs());
    if let Find::Folder(folder) = find {
        // The innermost one.
        let folder = std::path::Path::new(folder);
        rows.retain(|row| !row.folder.is_empty() && folder.starts_with(&row.folder));
        let longest = rows.iter().map(|row| row.folder.len()).max();
        rows.retain(|row| Some(row.folder.len()) == longest);
        // The values of `.env` before those of `.env.production`.
        let is_main = |row: &Row| {
            let from = row.from.strip_prefix("project:").unwrap_or_default();
            from.strip_suffix("/.env").unwrap_or(from) == row.folder
        };
        if rows.iter().any(is_main) {
            rows.retain(is_main);
        }
    } else {
        rows.retain(|row| match find {
            Find::Id(id) => row.id == *id,
            Find::Title(title) => row.title == *title,
            Find::From(from) => row.from == *from,
            Find::Folder(_) => false,
        });
    }
    // Two computers that have made the same entry before they knew of each other. Soon they are one, and until then nothing stands still.
    if let Find::From(_) = find {
        rows.sort_by_key(|row| (row.changed, row.id.clone()));
        rows = rows.pop().into_iter().collect();
    }
    match (rows.pop(), rows.is_empty()) {
        (Some(row), true) => Ok(row),
        (Some(_), false) => Err(Refusal::Several),
        (None, _) if !core.status().is_open() => Err(Refusal::Locked),
        (None, _) => Err(Refusal::NoSuchEntry),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A room knows only the owner, and the kernel says 65534 there about everybody else, also about root.
    #[test]
    fn only_root_makes_the_socket() {
        assert!(may_listen(0, 1000) && may_listen(65534, 1000));
        assert!(!may_listen(1001, 1000));
        // Only in a build for tests.
        assert_eq!(may_listen(1000, 1000), IS_A_TRIAL);
        let (one, _other) = UnixStream::pair().unwrap();
        assert_eq!(listener(&one).unwrap(), rustix::process::getuid().as_raw());
    }
}
