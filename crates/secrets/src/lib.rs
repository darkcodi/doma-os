//! Secrets (docs/SECURITY.md): each computer has a key of its own, a recovery key opens everything, and a new computer
//! is let in by comparing a short code on both screens.
//!
//! This crate works on files and nothing else. It never runs Git, never talks to another program and never asks
//! anybody. The profile service calls it, commits what it has changed and shows what it returns.
//!
//! # The files
//!
//! | Where | What | Who can read it |
//! | --- | --- | --- |
//! | `~/.local/state/doma/key` | This computer's private key, as an age key in text form | You |
//! | `~/.local/state/doma/key.trusted` | The public keys that this computer trusts, and the ones that were removed | You |
//! | `secrets/keys.toml` | The public keys of your computers and of the recovery key, and who asks to be let in | Whoever has the repository |
//! | `secrets/<name>.age` | A password for all your computers | They, and the recovery key |
//! | `secrets/home/<path>.age` | The file `~/<path>` | The same |
//! | `secrets/links/<path>.age` | Where the symbolic link `~/<path>` points | The same |
//! | `hosts/<computer>/secrets/…` | The same three, for one computer | That one, and the recovery key |
//!
//! # A key's life
//!
//! ```
//! use doma_secrets::{Access, For, RecoveryKey, Replace, Secrets};
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! # let (repository, desktop, laptop) = (tempfile::tempdir()?, tempfile::tempdir()?, tempfile::tempdir()?);
//! # let home = tempfile::tempdir()?;
//! # let (repository, home) = (repository.path(), home.path());
//! // The first computer. The owner writes the words down and types them back before anything is encrypted.
//! let recovery = RecoveryKey::generate();
//! let typed_back = recovery.words();
//! let recovery = RecoveryKey::parse(&typed_back)?;
//! let desktop = Secrets::open(repository, &desktop.path().join("key"))?;
//! desktop.set_up("desktop", &recovery)?;
//! desktop.encrypt_password("wifi-home", b"correct horse", &For::All)?;
//!
//! // A second one. It can't read anything until the first one allows it.
//! let mut laptop = Secrets::open(repository, &laptop.path().join("key"))?;
//! assert!(laptop.read_password("wifi-home").is_err());
//! let on_the_laptop = laptop.ask("laptop")?.code;
//!
//! // Commit, push, get changes. Then the desktop shows the same code, and the owner compares.
//! let request = &desktop.asking()?[0];
//! assert_eq!(request.computer, "laptop");
//! assert_eq!(request.code, on_the_laptop);
//! desktop.allow(request)?;
//!
//! assert_eq!(*laptop.read_password("wifi-home")?, b"correct horse");
//! # std::fs::write(home.join("note"), "x")?;
//! # laptop.encrypt_file(home, "~/note", &For::All)?;
//! # assert_eq!(laptop.open_file(home, "~/note", Replace::Never)?, doma_secrets::Opened::Unchanged);
//! # assert!(matches!(laptop.access()?, Access::Allowed { .. }));
//! # Ok(())
//! # }
//! ```
//!
//! # When to call what
//!
//! | When | Call |
//! | --- | --- |
//! | At every start, and after **Get changes** | [`Secrets::refresh`], then [`Secrets::open_file`] for each of [`Secrets::files`] |
//! | A file that is included with encryption was saved | [`Secrets::encrypt_file`]. [`Error::Unseen`] is about this file only, so go on with the others |
//! | Before a commit | [`Secrets::unfinished`] has to be empty |
//! | For the status | [`Secrets::notices`], which also says what this computer can't open |
//! | Next to each question about a computer, and on that computer | [`Asking::code`] and [`Secrets::code`] |
//! | For the diff | [`Secrets::changed`] |
//! | To put two sides together | [`merge_keys`], [`Secrets::merge`], then [`Secrets::refresh`] |
//! | Before a build | [`Secrets::for_agenix`] |
//! | Before sharing | Leave out every path for which [`is_secret`] says yes |
//!
//! Encrypting, codes and anything that writes takes a moment. Do it away from whatever has to answer quickly.
//!
//! # Whom a computer trusts
//!
//! Somebody who can write to the repository could put a key of their own into `secrets/keys.toml`, and the next
//! computer that encrypts something would encrypt it for them as well. So that list isn't believed as it is:
//!
//! - Each private key also makes signatures. A computer that lets in another one signs its name and its keys.
//! - Each computer remembers, outside the repository, whom it trusts. Another entry on the list only counts if
//!   somebody from that circle has signed it, directly or through others. One click is therefore enough for all your
//!   computers. If a computer is on the list and that memory is gone, it trusts nobody and has to be let in again.
//! - Whenever the recovery key is typed in, it signs all of them, so that a computer that comes in with it knows them.
//! - Everything else on the list gets nothing. It shows up in [`Secrets::asking`] with a [`Reason`], and the owner
//!   decides. If the key of a known computer was swapped, Doma goes on encrypting for the right one.
//! - The code on both screens is made from both public keys, so it notices a swapped key. It has twelve digits and takes a
//!   while to compute. Otherwise somebody could try keys until one has the same code.
//! - A key that was removed is never trusted again, even if the list from before comes back with all its signatures.
//!   A removed computer that asks again gets a new key. If you bring back the old key on purpose, each computer that
//!   knows about the removal asks for itself. Until then it leaves files alone that the key can open already.
//!
//! Some limits remain, and no code here can do away with them:
//!
//! - **A computer that has just been let in** knows nothing but the list. It trusts whoever signed its entry, so somebody
//!   who controls the repository at that moment can pretend to be your other computer. The recovery key rules that out.
//!   Doma Keys does, too: there both sides show a code for both, see `pair.rs`.
//!   Either way, it can't know about a removal that somebody has erased from the list. The computers that were there
//!   before do.
//! - **Removing a computer doesn't take back what it has read.** Change those passwords.
//! - **Encrypted files aren't signed.** Somebody can replace one, which is why [`Secrets::changed`] names every one that
//!   changed.
//! - **Who can write to the repository can also lock computers out,** by deleting entries or files. Nothing leaks that
//!   way, and the recovery key and earlier commits still work.
//!
//! # When the power fails
//!
//! Every file is written in full next to its place, made safe on the disk and then put there in one step. The unfinished
//! file has no name until then, so nothing is left behind. In between is one short moment in which it does have one:
//! [`is_leftover`] recognizes it.
//!
//! Letting a computer in or removing one changes many files. The list goes first. Each encrypted file says in its header
//! who can read it, so [`Secrets::unfinished`] can tell what is still missing, and [`Secrets::refresh`] does the rest.
//! [`Secrets::recover`] does it the other way round, because only the recovery key could open the rest. If it is
//! interrupted, this computer isn't let in yet, and the owner types the key once more.
//!
//! # Formats
//!
//! Keys are age's hybrid keys (ML-KEM-768 with X25519). An encrypted file in a repository can be copied today and kept
//! for as long as somebody likes, so it has to withstand the computers of the future as well. Each reader adds about
//! 1.6 kB to a file. Other programs need age 1.3 or newer, and agenix gets a newer one from nixpkgs. The recovery key is
//! an ordinary age key too, so `age --decrypt` opens everything without Doma.

mod agenix;
mod cipher;
mod compare;
mod computers;
mod content;
mod disk;
mod drawer;
mod error;
mod key;
mod keys;
mod pair;
mod place;
mod recovery;
mod sign;
pub mod stops;
mod trust;

pub use agenix::{AGENIX_LIST, ForAgenix};
pub use cipher::readers_of;
pub use compare::{Changed, Merged, Version, What};
pub use computers::{Access, Asking, Renewed};
pub use content::{Opened, Replace, Secret, Stored};
pub use disk::is_leftover;
pub use drawer::{COMPUTER, Drawer, InMemory, TRUSTS, forget_damaged};
pub use error::{Error, Result};
pub use keys::{add_keys, is_usable, merge_keys};
pub use place::{For, describe, is_secret};
pub use recovery::RecoveryKey;
pub use sign::{Circle, GitKey, names_on};
pub use trust::Reason;

use disk::Folder;
use drawer::Private;
use key::Own;
use std::path::Path;
use std::sync::{Arc, OnceLock};
use trust::Memory;

/// The secrets of one profile repository, as this computer sees them.
///
/// There should be one at a time that writes, which is the profile service. It reads everything again for each call, so
/// it can stay open while files change. Open it again if the folder of the repository itself was replaced.
pub struct Secrets {
    root: Folder,
    private: Private,
    me: Own,
    /// Its code, once somebody has asked for it.
    my_code: OnceLock<String>,
    codes: pair::Codes,
}

impl std::fmt::Debug for Secrets {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Secrets")
            .field("root", &self.root)
            .field("me", &self.me.public)
            .finish_non_exhaustive()
    }
}

impl Secrets {
    /// `root` is the profile repository. `key` is this computer's private key file, readable by its owner only.
    ///
    /// Makes the key if there is none yet, because every installation has one of its own. Refuses a key that others can
    /// read, and one inside the repository, from where it would be pushed.
    pub fn open(root: &Path, key: &Path) -> Result<Secrets> {
        let folder = Folder::open(root)?;
        let inside = |path: &Path| {
            let root = root.canonicalize().ok()?;
            // The folder of a new key may not exist yet.
            path.ancestors()
                .find_map(|part| part.canonicalize().ok())
                .map(|path| path.starts_with(root))
        };
        if inside(key).unwrap_or(false) {
            return Err(Error::Other(format!(
                "{} is inside your repository. The key of this computer has to stay out of it.",
                key.display()
            )));
        }
        let memory = |name: &str| format!("{name}.trusted");
        let me = key::load_or_make(key, |state, name| Memory::begin(state, &memory(name)))?;
        let (state, name) = key::split(key)?;
        Ok(Secrets {
            root: folder,
            private: Private::Files {
                state,
                key: key.to_owned(),
                memory: memory(&name),
            },
            me,
            my_code: OnceLock::new(),
            codes: pair::Codes::default(),
        })
    }

    /// The same with the key of this computer in a [`Drawer`] and not in a file.
    pub fn open_with(root: &Path, drawer: Arc<dyn Drawer>) -> Result<Secrets> {
        let root = Folder::open(root)?;
        let (private, me) = Private::in_drawer(drawer)?;
        Ok(Secrets {
            root,
            private,
            me,
            my_code: OnceLock::new(),
            codes: pair::Codes::default(),
        })
    }
}
