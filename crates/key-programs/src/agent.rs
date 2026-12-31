//! The SSH agent: the part of Doma Keys that `ssh`, `git` and `ssh-keygen` talk to. It knows what is asked, and [`Store`] decides.
//!
//! `ssh` says at the start of each connection which server it has reached, with a signature of that server
//! (`session-bind@openssh.com`, since OpenSSH 8.9). What it wants signed later has the number of the same connection in it. So a yes
//! for one server is worth nothing at another one, whatever a program says.

use crate::keys::{Key, signed_by};
use crate::wire::{Reader, Writer};
use std::io::{self, Read, Write};

const FAILURE: u8 = 5;
const SUCCESS: u8 = 6;
const WHICH_KEYS: u8 = 11;
const KEYS: u8 = 12;
const SIGN: u8 = 13;
const SIGNED: u8 = 14;
const ADD: u8 = 17;
const ADD_WITH_LIMITS: u8 = 25;
const EXTENSION: u8 = 27;
/// OpenSSH itself takes no longer messages.
const LONGEST: u32 = 256 * 1024;
/// OpenSSH has the same limit for forwarding through one computer after another.
const MOST_SERVERS: usize = 16;

/// A server that has proven who it is, to the program that asks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Server {
    /// Its public key. [`crate::hosts`] finds a name for it.
    pub key: Vec<u8>,
    session: Vec<u8>,
    /// From here on, it is this server that asks and no program of this computer (`ssh -A`).
    pub forwards: bool,
}

/// What somebody wants signed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Use {
    /// Signing in to a server. Without a server, the program didn't say which one, or what it said was wrong.
    SignIn {
        user: String,
        server: Option<Vec<u8>>,
    },
    /// `ssh-keygen -Y sign`, which Git uses for commits and tags. The name says what for, such as `git`.
    Signature {
        purpose: String,
        hash: String,
        sum: Vec<u8>,
    },
}

pub struct Asked<'a> {
    pub key: &'a [u8],
    pub what: &'a Use,
    /// The way that this request came, if it isn't from this computer: the servers in between.
    pub through: &'a [Server],
}

pub trait Store {
    /// The keys for whoever has just reached this server, each with its name. A server refuses after about six wrong ones, and the first one
    /// that fits decides the account, so the right one goes first. `through` as in [`Asked`].
    fn keys(&self, server: Option<&Server>, through: &[Server]) -> Vec<(Vec<u8>, String)>;
    /// Asks the owner if needed, and comes back with the key after a yes.
    fn allow(&self, asked: &Asked) -> Option<Key>;
    /// `ssh-add` hands over a key.
    fn keep(&self, key: Key) -> bool;
}

/// One connection of one program.
#[derive(Default)]
pub struct Talk {
    servers: Vec<Server>,
}

impl Talk {
    /// Answers until the program hangs up.
    pub fn run(mut self, mut stream: impl Read + Write, store: &dyn Store) -> io::Result<()> {
        loop {
            let mut size = [0; 4];
            match stream.read_exact(&mut size) {
                Err(end) if end.kind() == io::ErrorKind::UnexpectedEof => return Ok(()),
                read => read?,
            }
            let size = u32::from_be_bytes(size);
            if size > LONGEST {
                return Err(io::ErrorKind::InvalidData.into());
            }
            let mut message = zeroize::Zeroizing::new(vec![0; size as usize]);
            stream.read_exact(&mut message)?;
            let answer = self.answer(&message, store).unwrap_or(vec![FAILURE]);
            stream.write_all(&Writer::default().string(&answer).0)?;
        }
    }

    pub fn answer(&mut self, message: &[u8], store: &dyn Store) -> Option<Vec<u8>> {
        let mut read = Reader::new(message);
        match read.byte()? {
            WHICH_KEYS => {
                let keys = store.keys(self.servers.last(), self.through());
                let all = Writer::default().byte(KEYS).number(keys.len() as u32);
                let add = |all: Writer, (key, comment): &(Vec<u8>, String)| {
                    all.string(key).string(comment.as_bytes())
                };
                Some(keys.iter().fold(all, add).0)
            }
            SIGN => {
                let (key, data, flags) = (read.string()?, read.string()?, read.number()?);
                let what = self.what(key, data)?;
                let asked = Asked {
                    key,
                    what: &what,
                    through: self.through(),
                };
                let signature = store.allow(&asked)?.sign(data, flags)?;
                Some(Writer::default().byte(SIGNED).string(&signature).0)
            }
            // Limits, such as a time, would be a promise that a vault doesn't keep.
            ADD => {
                let key = Key::read(&mut read).filter(|_| read.done())?;
                store.keep(key).then_some(vec![SUCCESS])
            }
            ADD_WITH_LIMITS => None,
            EXTENSION if read.text()? == "session-bind@openssh.com" => {
                self.reached(&mut read)?;
                Some(vec![SUCCESS])
            }
            // Taking keys away, locking, and what comes in later versions.
            _ => None,
        }
    }

    /// The computers from which this comes, if it isn't this one.
    fn through(&self) -> &[Server] {
        let mut servers = self.servers.iter();
        let count = servers.position(|server| !server.forwards);
        &self.servers[..count.unwrap_or(self.servers.len())]
    }

    fn reached(&mut self, read: &mut Reader) -> Option<()> {
        let (key, session, signature) = (read.string()?, read.string()?, read.string()?);
        let forwards = read.byte()? != 0;
        // After a server that doesn't forward, there can't be another one.
        let goes_on = self
            .servers
            .iter()
            .all(|server| server.forwards && server.session != session);
        let holds = read.done()
            && goes_on
            && self.servers.len() < MOST_SERVERS
            && signed_by(key, signature, session);
        holds.then(|| {
            self.servers.push(Server {
                key: key.into(),
                session: session.into(),
                forwards,
            })
        })
    }

    /// Nothing for anything else, because nobody could say what a yes to that means.
    fn what(&self, key: &[u8], data: &[u8]) -> Option<Use> {
        signature(data).or_else(|| self.sign_in(key, data))
    }

    fn sign_in(&self, key: &[u8], data: &[u8]) -> Option<Use> {
        let mut read = Reader::new(data);
        let session = read.string()?;
        let is_request = read.byte()? == 50;
        let user = read.text()?;
        let is_for_a_session = read.text()? == "ssh-connection";
        let method = read.text()?;
        let has_signature = read.byte()? == 1;
        let (_, same) = (read.text()?, read.string()? == key);
        let named = match method {
            "publickey" => None,
            "publickey-hostbound-v00@openssh.com" => Some(read.string()?),
            _ => return None,
        };
        if !(is_request && is_for_a_session && has_signature && same && read.done()) {
            return None;
        }
        // Whoever says a server and then signs in somewhere else is lying.
        let last = self.servers.last();
        let server = last.filter(|server| server.session == session && !server.forwards);
        if last.is_some() && server.is_none()
            || named
                .zip(server)
                .is_some_and(|(named, server)| named != server.key)
        {
            return None;
        }
        Some(Use::SignIn {
            user: user.into(),
            server: server.map(|server| server.key.clone()),
        })
    }
}

fn signature(data: &[u8]) -> Option<Use> {
    let mut read = Reader::new(data.strip_prefix(b"SSHSIG")?);
    let (purpose, _reserved) = (read.text()?, read.string()?);
    let (hash, sum) = (read.text()?, read.string()?);
    read.done().then(|| Use::Signature {
        purpose: purpose.into(),
        hash: hash.into(),
        sum: sum.into(),
    })
}
