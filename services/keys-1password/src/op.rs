//! `op`, one command after the other. **Nobody has written it yet.** What the real one does is in `crates/one-password` and in its recordings,
//! and `doma-fake-op` does the same.
//!
//! | Job | Command |
//! | --- | --- |
//! | Sign in | `op account add --address … --email … --signin --raw` the first time, with `OP_SECRET_KEY` and the password in a pipe. Later the settings from [`SignIn::device`] and `op signin --raw` |
//! | List | `op item list --include-archive --format json` |
//! | Get | `op item get - --format json`, with the numbers of items and vaults in a pipe |
//! | Check | Up to 10: `op item get` for each, and `op vault list`. More: the list once more, and `op vault list` |
//! | Change | `op item edit <number> --vault <number> --format json`, everything else through [`Hidden`](doma_one_password::hidden::Hidden) |
//! | New | `op item create --format json -`, with JSON in a pipe and [`MARK`](doma_keys::one_password::MARK) in it |
//! | Archive | `op item delete <number> --vault <number> --archive` |

use doma_keys::Secret;
use doma_keys::one_password::{Fate, Got, Item, Key, List, Said, SignIn, Trouble, Write};
use doma_one_password::{Account, There};
use std::io;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;

/// `op` with a session.
#[derive(Debug)]
pub struct Op {
    /// The program of 1Password, or the made-up one.
    pub program: PathBuf,
    /// Its home, its settings and its session. In `/run`, and only for this user.
    pub folder: PathBuf,
}

impl There for Op {
    fn list(&mut self) -> Result<List, Trouble> {
        Err(Trouble::NoProgram)
    }

    fn get(&mut self, _: &[Key]) -> Result<Vec<Got>, Trouble> {
        Err(Trouble::NoProgram)
    }

    fn check(&mut self, _: &[Key]) -> Result<Vec<Fate>, Trouble> {
        Err(Trouble::NoProgram)
    }

    fn write(&mut self, _: &Write) -> Result<Item, Trouble> {
        Err(Trouble::NoProgram)
    }
}

impl Account for Op {
    fn is_signed_in(&self) -> bool {
        false
    }

    fn sign_in(&mut self, _: SignIn, _: &mut dyn FnMut(Said)) -> Result<Said, Trouble> {
        Err(Trouble::NoProgram)
    }

    fn code(&mut self, _: Secret) -> Result<Said, Trouble> {
        Err(Trouble::NoProgram)
    }

    fn wait_for_network(&mut self, _: &UnixStream) -> io::Result<Said> {
        Ok(Said::Trouble(Trouble::NoNetwork))
    }
}
