//! The socket of the owner, from both sides. A message is four bytes with its length, in the order of this processor, and then JSON. Firefox
//! does the same.
//!
//! The memory in which a message was is wiped, because there can be secrets in it.

use crate::core::{Core, Values};
use crate::entry::{Details, Id, Kind, NewEntry, field, is_secret};
use crate::request::{Compared, Event, Find, Kept, Name, Reason, Refusal, Reply, Request, Wants};
use crate::{Asker, Hint, May, Row, Secret, Status, Use, may};
use rustix::net::{
    RecvAncillaryBuffer, RecvAncillaryMessage, RecvFlags, SendAncillaryBuffer,
    SendAncillaryMessage, SendFlags,
};
use serde::Serialize;
use serde::de::DeserializeOwned;
use std::io::{self, ErrorKind, IoSlice, IoSliceMut, Read, Write};
use std::mem::MaybeUninit;
use std::os::fd::{BorrowedFd, OwnedFd};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;
use std::time::Duration;
use zeroize::Zeroizing;

/// Where the sockets are. On a virtual screen, it is a folder of that screen, and `DOMA_KEYS` can name another one for a test.
///
/// | Socket | For whom |
/// | --- | --- |
/// | `sign-in` | Root: PAM, with the password |
/// | `owner` | The owner, with the messages of this crate |
/// | `ssh` | The owner: the SSH agent, `SSH_AUTH_SOCK` |
/// | `gh` | The owner: `http_unix_socket` of `gh`. The user `doma-keys-github` answers there |
/// | `github` | That user, with [`Request::GitHubToken`] |
/// | `firefox/socket` | The owner, also in the room of Firefox |
pub fn folder() -> PathBuf {
    let named = |name| {
        let named = std::env::var_os(name).map(PathBuf::from);
        named.filter(|folder| folder.is_absolute())
    };
    let on_a_screen = || {
        std::env::var_os("DOMA_SCREEN")?;
        Some(named("XDG_RUNTIME_DIR")?.join("doma-keys"))
    };
    named("DOMA_KEYS")
        .or_else(on_a_screen)
        .unwrap_or_else(|| "/run/doma-keys".into())
}

/// The whole set for the repository, or everything that 1Password had, fits many times over.
pub const LONGEST: usize = 64 << 20;
/// For everybody whose messages are short: programs, and whoever hasn't said yet who they are.
pub const LONGEST_OF_A_PROGRAM: usize = 1 << 20;
/// The session bus, and more files of oo7 than anybody has.
const FILES: usize = 16;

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

/// The next message with its files, or `None` at the end.
pub fn receive<T: DeserializeOwned>(
    stream: &UnixStream,
    longest: usize,
) -> io::Result<Option<(T, Vec<OwnedFd>)>> {
    let mut files = Vec::new();
    let mut length = [0; 4];
    let mut filled = 0;
    while filled < length.len() {
        let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(FILES))];
        let mut along = RecvAncillaryBuffer::new(&mut space);
        let mut into = [IoSliceMut::new(&mut length[filled..])];
        let got = rustix::net::recvmsg(stream, &mut into, &mut along, RecvFlags::CMSG_CLOEXEC);
        let got = match got {
            Err(rustix::io::Errno::INTR) => continue,
            got => got?.bytes,
        };
        for message in along.drain() {
            if let RecvAncillaryMessage::ScmRights(more) = message {
                files.extend(more);
            }
        }
        match (got, filled) {
            (0, 0) => return Ok(None),
            (0, _) => return Err(ErrorKind::UnexpectedEof.into()),
            (got, _) => filled += got,
        }
    }
    let length = u32::from_ne_bytes(length) as usize;
    if length > longest {
        let why = format!("a message of {length} bytes");
        return Err(io::Error::new(ErrorKind::InvalidData, why));
    }
    let mut text = Zeroizing::new(vec![0; length]);
    let mut stream = stream;
    stream.read_exact(&mut text)?;
    // The usual error repeats what it couldn't read, and that could be a password at the wrong place.
    let message = serde_json::from_slice(&text).map_err(|_| {
        io::Error::new(
            ErrorKind::InvalidData,
            "a message that nobody here can read",
        )
    })?;
    Ok(Some((message, files)))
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
        Client::at(&folder().join("owner"))
    }

    pub fn at(socket: &Path) -> Result<Client, Refusal> {
        let stream = UnixStream::connect(socket).map_err(|_| Refusal::NotThere)?;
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
            self.stream = UnixStream::connect(&self.socket).map_err(|_| Refusal::NotThere)?;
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
            earlier: 0,
            why,
        };
        expect!(self.ask(&show), Secret)
    }

    pub fn hints(&mut self) -> Result<Vec<Hint>, Refusal> {
        expect!(self.ask(&Request::ToLookAt), Hints)
    }

    /// Hears what happens from now on. The first one says how things are.
    pub fn watch(self) -> Result<Events, Refusal> {
        self.listen(&Request::Watch, &[])
    }

    /// For the part on the desktop: `files` are the open connection to the session bus and the files of oo7.
    pub fn be_the_desk(self, files: &[BorrowedFd<'_>]) -> Result<Events, Refusal> {
        self.listen(&Request::Desk, files)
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

/// Answers everybody who connects, each in a thread of its own. `who` finds out who it is, and is asked once for each connection.
/// `None` hangs up.
pub fn serve(
    listener: UnixListener,
    core: Arc<dyn Core>,
    who: impl Fn(&UnixStream) -> Option<Asker> + Send + Sync + 'static,
) -> io::Result<()> {
    let who = Arc::new(who);
    for stream in listener.incoming() {
        let (stream, core, who) = (stream?, core.clone(), who.clone());
        thread::Builder::new().name("owner".into()).spawn(move || {
            if let Some(by) = who(&stream) {
                // Whoever hangs up has heard enough, and whoever sends nonsense gets no answer.
                let _ = talk(&stream, &*core, &by);
            }
        })?;
    }
    Ok(())
}

/// One connection, until its end.
pub fn talk(stream: &UnixStream, core: &dyn Core, by: &Asker) -> io::Result<()> {
    let longest = match by.role {
        crate::Role::Window | crate::Role::Carrier => LONGEST,
        _ => LONGEST_OF_A_PROGRAM,
    };
    while let Some((request, files)) = receive::<Request>(stream, longest)? {
        let feed = match (&request, may(by.role, &request)) {
            (_, May::No) => None,
            (Request::Watch, _) => Some(core.watch()),
            (Request::Desk, _) => Some(core.desk(files)),
            _ => None,
        };
        let Some(feed) = feed else {
            send(stream, &answer(core, by, request), &[])?;
            continue;
        };
        send(stream, &Ok::<_, Refusal>(Reply::Done), &[])?;
        feed.send(Event::Status(core.status()));
        return thread::scope(|scope| {
            scope.spawn(|| {
                while let Some(event) = feed.next() {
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
    Ok(())
}

/// What comes of a request. **This is the only way from the socket to an entry,** in the real service and in the made-up one.
pub fn answer(core: &dyn Core, by: &Asker, request: Request) -> Result<Reply, Refusal> {
    let may = may(by.role, &request);
    if may == May::No {
        return Err(Refusal::NotForYou);
    }
    // Everything else needs it open. **What is new belongs there, too,** unless somebody has thought about it.
    let works_locked = matches!(
        request,
        Request::Status
            | Request::Unlock { .. }
            | Request::Lock
            | Request::Watch
            | Request::Desk
            | Request::Chosen { .. }
            | Request::Stays { .. }
            // These two find only what a permission still covers.
            | Request::Give { .. }
            | Request::GitHubToken { .. }
    );
    if !works_locked && !core.wait_open(false, Duration::from_secs(5)) {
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
            };
            Ok(Reply::Names(rows.map(name).collect()))
        }
        // While it is locked, a permission that still runs counts, and `rows` has nothing else then.
        Request::Give {
            find,
            fields,
            wants,
        } => give(core, by, &find, &fields, wants),
        Request::Keep { entry, replaces } => {
            let asks = may == May::Ask;
            if asks && !entry.kind.is_for_programs() {
                return Err(Refusal::NotForYou);
            }
            let names = entry.fields.iter().map(|(name, _)| name.as_str());
            let values = names.filter(|name| is_secret(&entry.kind, name));
            let what = Use::Keep {
                values: values.map(|name| crate::label(name).to_owned()).collect(),
                replaces,
            };
            let kept = core.keep(by, entry, replaces, &what, asks);
            kept.map(Reply::Kept)
        }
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
            earlier: 0,
            why,
        } => {
            let what = match why {
                Reason::Copy => Use::Copy {
                    field: field.clone(),
                },
                Reason::Show | Reason::Edit => Use::Show {
                    field: field.clone(),
                },
            };
            let mut values = core.click(by, &id, &what, &[&field])?;
            let (_, value) = values.pop().ok_or(Refusal::NoSuchEntry)?;
            Ok(Reply::Secret(value))
        }
        Request::Change { id, fields } => core.change(&id, fields).map(|()| Reply::Done),
        Request::Delete { ids } => core.delete(&ids).map(|()| Reply::Done),
        Request::GitHubToken {
            command,
            method,
            path,
            change,
            only_reads,
        } => {
            let row = found(core, &Find::From(GITHUB.into()))?;
            let what = Use::GitHub {
                command,
                only_reads,
                deletes: deleted(&method, &path, change.as_deref()),
            };
            let mut values = core.use_it(by, &row.id, &what, &[field::TOKEN])?;
            let (_, token) = values.pop().ok_or(Refusal::NoSuchEntry)?;
            Ok(Reply::Secret(token))
        }
        other => core.more(by, other),
    }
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
    let what = match wants {
        Wants::Start { command } => Use::Start {
            command,
            values: fields.iter().map(|(name, _)| name.clone()).collect(),
        },
        Wants::Publish {
            what,
            package,
            registry,
        } => Use::Publish {
            what,
            package,
            registry,
        },
        Wants::Server { name } => Use::Read { server: name },
        Wants::Print => Use::Print,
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

/// Where `gh` finds its token: the [`field::FROM`] of that entry.
pub const GITHUB: &str = "gh:github.com";

/// What a request to GitHub deletes, if that is a whole repository. Then it needs a question of its own.
fn deleted(method: &str, path: &str, change: Option<&str>) -> Option<String> {
    if change == Some("deleteRepository") {
        return Some("a repository".into());
    }
    let path = path.split('?').next()?.trim_matches('/');
    let mut parts = path.split('/').filter(|part| !part.is_empty());
    let (repos, owner, name) = (parts.next()?, parts.next()?, parts.next()?);
    let is_one =
        method.eq_ignore_ascii_case("DELETE") && repos == "repos" && parts.next().is_none();
    is_one.then(|| format!("the repository {owner}/{name}"))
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
    } else {
        rows.retain(|row| match find {
            Find::Id(id) => row.id == *id,
            Find::Title(title) => row.title == *title,
            Find::From(from) => row.from == *from,
            Find::Folder(_) => false,
        });
    }
    match (rows.pop(), rows.is_empty()) {
        (Some(row), true) => Ok(row),
        (Some(_), false) => Err(Refusal::Several),
        (None, _) if !core.status().is_open() => Err(Refusal::Locked),
        (None, _) => Err(Refusal::NoSuchEntry),
    }
}
