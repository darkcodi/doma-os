//! The connection between the service, which has the entries and no network, and the program that has a network and `op`. Both ends are here, so
//! that nobody has to guess what the other one says.
//!
//! A message is that of [`doma_keys::door`]. There is one [`Job`] at a time, and each has one answer. **The service sends the sign-in only when
//! the program asks for it,** and the program forgets it once `op` has it.

use crate::There;
use doma_keys::Secret;
use doma_keys::door::{LONGEST, receive, send};
use doma_keys::one_password::{
    AT_ONCE, AtApp, Fate, Got, Item, Job, Key, List, Said, SignIn, Trouble, Write,
};
use std::io::{self, ErrorKind};
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::net::UnixStream;

/// The end of the service. When it is dropped, everything of the program ends.
pub struct Line<'a> {
    stream: UnixStream,
    helps: &'a mut dyn Helps,
}

/// What the service has to say in between.
pub trait Helps {
    /// The sign-in out of the vault. `None` if the password isn't kept, or somebody has just turned it off.
    fn sign_in(&mut self) -> Option<SignIn>;
    /// It has worked. `device` belongs into the vault, in place of the one from before.
    fn signed_in(&mut self, account: &str, device: Secret);
    /// It hasn't worked.
    fn is_not_in(&mut self, why: &Trouble) {
        let _ = why;
    }
    /// Why [`Helps::sign_in`] has none.
    fn why_not(&self) -> Trouble {
        Trouble::WrongSignIn
    }
    /// A new connection to the app of 1Password, from [`doma_keys::link::Link::connect`].
    fn connect(&mut self) -> Result<OwnedFd, Trouble> {
        Err(Trouble::App(AtApp::NotYet))
    }
    /// The app of 1Password asks the owner, and nobody has clicked yet.
    fn waits_for_click(&mut self) {}
    /// So many of so many bytes of the program of 1Password are here.
    fn fetches(&mut self, done: u64, all: u64) {
        let _ = (done, all);
    }
}

/// What came of a sign-in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SignedIn {
    Yes,
    /// The second factor, for [`Line::code`].
    WantsCode,
}

const ODD: &str = "The program for 1Password gave another kind of answer.";

fn odd<T>() -> Result<T, Trouble> {
    Err(Trouble::Other(ODD.into()))
}

impl<'a> Line<'a> {
    pub fn new(stream: UnixStream, helps: &'a mut dyn Helps) -> Line<'a> {
        Line { stream, helps }
    }

    /// Somebody has typed it, or the program wants it.
    pub fn sign_in(&mut self, sign_in: SignIn) -> Result<SignedIn, Trouble> {
        let said = self.say(&Job::SignIn(sign_in));
        let said = said.inspect_err(|why| self.helps.is_not_in(why))?;
        self.is_in(said)
    }

    pub fn code(&mut self, code: Secret) -> Result<SignedIn, Trouble> {
        let said = self.say(&Job::Code { code })?;
        self.is_in(said)
    }

    fn is_in(&mut self, said: Said) -> Result<SignedIn, Trouble> {
        match said {
            Said::SignedIn { account, device } => {
                self.helps.signed_in(&account, device);
                Ok(SignedIn::Yes)
            }
            Said::WantsCode => Ok(SignedIn::WantsCode),
            _ => odd(),
        }
    }

    /// One job and its answer. The end of the connection is [`Trouble::Stopped`], because whoever stops something ends it.
    fn say(&mut self, job: &Job) -> Result<Said, Trouble> {
        let stopped = |_: io::Error| Trouble::Stopped;
        send(&self.stream, job, &[]).map_err(stopped)?;
        loop {
            match receive::<Said>(&self.stream, LONGEST) {
                Ok(Some((Said::Trouble(why), _))) => return Err(why),
                Ok(Some((Said::Fetches { done, all }, _))) => self.helps.fetches(done, all),
                // The end of a waiting that this job has ended.
                Ok(Some((Said::Network, _))) => {}
                Ok(Some((Said::WaitsForClick, _))) => self.helps.waits_for_click(),
                Ok(Some((Said::WantsApp, _))) => {
                    let (file, why_not) = match self.helps.connect() {
                        Ok(file) => (Some(file), None),
                        Err(why) => (None, Some(why)),
                    };
                    let along: Vec<_> = file.iter().map(AsFd::as_fd).collect();
                    send(&self.stream, &Job::App { why_not }, &along).map_err(stopped)?;
                }
                Ok(Some((said, _))) => return Ok(said),
                Err(why) if why.kind() == ErrorKind::InvalidData => return odd(),
                Ok(None) | Err(_) => return Err(Trouble::Stopped),
            }
        }
    }

    /// The same for everything that needs a sign-in, which is over after half an hour without a look.
    fn ask(&mut self, job: &Job) -> Result<Said, Trouble> {
        let said = self.say(job)?;
        if said != Said::WantsSignIn {
            return Ok(said);
        }
        let Some(sign_in) = self.helps.sign_in() else {
            return Err(self.helps.why_not());
        };
        match self.sign_in(sign_in)? {
            SignedIn::Yes => match self.say(job)? {
                Said::WantsSignIn => odd(),
                said => Ok(said),
            },
            // It has forgotten this computer. Only the owner can go on, in the window.
            SignedIn::WantsCode => Err(Trouble::WrongCode),
        }
    }

    /// The program says when there is a network, and [`Line::has_network`] hears it. The next job ends that.
    pub fn waits_for_network(&mut self) -> Result<(), Trouble> {
        send(&self.stream, &Job::WaitForNetwork, &[]).map_err(|_| Trouble::Stopped)
    }

    /// There is something to read on [`Line::stream`] after [`Line::waits_for_network`].
    pub fn has_network(&mut self) -> Result<(), Trouble> {
        match receive::<Said>(&self.stream, LONGEST) {
            Ok(Some((Said::Network, _))) => Ok(()),
            Ok(Some((Said::Trouble(why), _))) => Err(why),
            Ok(Some(_)) => odd(),
            Ok(None) | Err(_) => Err(Trouble::Stopped),
        }
    }

    /// Only to wait for it, together with something else.
    pub fn stream(&self) -> &UnixStream {
        &self.stream
    }
}

impl There for Line<'_> {
    fn list(&mut self) -> Result<List, Trouble> {
        match self.ask(&Job::List)? {
            Said::List(list) => Ok(list),
            _ => odd(),
        }
    }

    fn get(&mut self, keys: &[Key]) -> Result<Vec<Got>, Trouble> {
        match self.ask(&Job::Get { keys: keys.into() })? {
            Said::Items(items) if items.len() == keys.len() => Ok(items),
            _ => odd(),
        }
    }

    fn check(&mut self, keys: &[Key]) -> Result<Vec<Fate>, Trouble> {
        match self.ask(&Job::Check { keys: keys.into() })? {
            Said::Fates(fates) if fates.len() == keys.len() => Ok(fates),
            _ => odd(),
        }
    }

    fn write(&mut self, write: &Write) -> Result<Item, Trouble> {
        match self.ask(&Job::Write(write.clone()))? {
            Said::Items(mut items) if items.len() == 1 => match items.pop() {
                Some(Got::Item(item)) => Ok(*item),
                _ => odd(),
            },
            _ => odd(),
        }
    }
}

// ---- The end of the program ----

/// 1Password, as the program that talks to it has it: [`crate::app::App`], or `op`.
pub trait Account: There {
    /// Whether the session of `op` still goes on, as far as anybody knows without asking the server.
    fn is_signed_in(&self) -> bool;
    fn sign_in(&mut self, sign_in: SignIn, tell: &mut dyn FnMut(Said)) -> Result<Said, Trouble>;
    /// The second factor for the sign-in that waits for it.
    fn code(&mut self, code: Secret) -> Result<Said, Trouble>;
    /// Waits until there is a network, or until somebody says something on this connection.
    fn wait_for_network(&mut self, stream: &UnixStream) -> io::Result<Said>;
}

/// Does what it is told, until the service hangs up. An answer that says that the session is over becomes [`Said::WantsSignIn`]: that is
/// [`Trouble::WrongSignIn`] from anything but a sign-in.
pub fn serve(stream: &UnixStream, account: &mut dyn Account) -> io::Result<()> {
    while let Some((job, _)) = receive::<Job>(stream, LONGEST)? {
        let is_sign_in = matches!(job, Job::SignIn(_) | Job::Code { .. } | Job::WaitForNetwork);
        if !is_sign_in && !account.is_signed_in() {
            send(stream, &Said::WantsSignIn, &[])?;
            continue;
        }
        let said = match job {
            Job::SignIn(sign_in) => {
                // If nobody hears it, the next answer says so.
                let mut tell = |said| drop(send(stream, &said, &[]));
                account.sign_in(sign_in, &mut tell)
            }
            Job::Code { code } => account.code(code),
            // Nobody has asked for it.
            Job::App { .. } => odd(),
            Job::List => account.list().map(Said::List),
            Job::Get { keys } if keys.len() <= AT_ONCE => account.get(&keys).map(Said::Items),
            Job::Get { .. } => odd(),
            Job::Check { keys } => account.check(&keys).map(Said::Fates),
            Job::Write(write) => {
                let item = account.write(&write);
                item.map(|item| Said::Items(vec![Got::Item(Box::new(item))]))
            }
            Job::WaitForNetwork => Ok(account.wait_for_network(stream)?),
        };
        let said = match said {
            Err(Trouble::WrongSignIn) if !is_sign_in => Said::WantsSignIn,
            Err(why) => Said::Trouble(why),
            Ok(said) => said,
        };
        send(stream, &said, &[])?;
    }
    Ok(())
}
