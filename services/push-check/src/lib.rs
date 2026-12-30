//! Looks for keys and passwords in what a push sends away, and asks the owner before one leaves.
//!
//! `doma-push-check` is a `pre-push` hook of Git. `/etc/gitconfig` names it, so it runs for every push on this computer, beside
//! the hooks that a project has of its own. The profile service has the same check for its own pushes, because Git runs no hooks
//! there.
//!
//! | File | What it does |
//! | --- | --- |
//! | `leaving.rs` | Which commits the other side doesn't have |
//! | `added.rs` | Reads the lines that these commits add |
//! | `look.rs` | The keys in there, and the limits for a very long history |
//! | `place.rs` | Where a push goes, and whether everybody can read it there |
//! | `ask.rs` | The window, and what follows from each button |
//! | `pushing.rs` | The `git push` that has started this program |
//! | `words.rs` | What the terminal, or the agent that pushed, gets to read |
//!
//! **It stops nobody who wants to push a key.** `git push --no-verify` goes around it. If something in here doesn't work, the push
//! goes on and says so.

pub mod added;
pub mod ask;
pub mod git;
pub mod leaving;
pub mod look;
pub mod place;
pub mod pushing;
pub mod words;

use ask::Answer;
use doma_key_finder::Remembered;
use git::Git;
use leaving::Leaving;
use look::{Key, Limits};
use place::Place;
use std::env;
use std::os::fd::OwnedFd;
use std::path::PathBuf;

/// What came out of a check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    /// Nothing is in the way. The text, if there is one, says what wasn't looked at.
    Go(Option<String>),
    /// It has to stay here. The text says why, and how to go on.
    Stop(String),
}

/// Everything that a check needs to know.
pub struct Check<'a> {
    pub git: &'a Git,
    pub place: Place,
    pub leaving: Leaving,
    pub limits: Limits,
    /// Where to ask who can read a repository of GitHub. Tests have a server of their own.
    pub github: &'a str,
    /// Becomes readable when nobody waits for the answer any more. Then the window closes.
    pub gone: Option<OwnedFd>,
    /// `git push --no-verify` helps whoever has pushed with Git.
    pub is_git_push: bool,
}

impl Check<'_> {
    /// Looks at everything that leaves, and asks if there is a key in it.
    pub fn run(self) -> Verdict {
        if self.place.is_here() || self.leaving.is_nothing() {
            return Verdict::Go(None);
        }
        let looked = match look::look(self.git, &self.leaving, &self.limits) {
            Ok(looked) => looked,
            Err(error) => {
                return Verdict::Go(Some(format!(
                    "Doma couldn't look for keys in this push: {error}"
                )));
            }
        };
        let mut allowed =
            state_folder().and_then(|state| Remembered::open(&state.join("allowed-keys")).ok());
        let is_new = |key: &Key| {
            allowed
                .as_ref()
                .is_none_or(|allowed| !allowed.has(key.value()))
        };
        let keys: Vec<Key> = looked.keys.into_iter().filter(is_new).collect();
        if keys.is_empty() || !is_on() {
            return Verdict::Go(looked.partly);
        }
        let reach = self.place.reach(self.git, self.github);
        let said = words::Said {
            git: self.git,
            place: &self.place,
            reach,
            keys: &keys,
            tips: &self.leaving.new,
            is_git_push: self.is_git_push,
        };
        match ask::ask(&said, self.gone) {
            Answer::Push => {
                if let Some(Err(error)) = allowed
                    .as_mut()
                    .map(|allowed| allowed.add(keys.iter().map(Key::value)))
                {
                    tracing::warn!("this answer can't be remembered: {error}");
                }
                Verdict::Go(None)
            }
            Answer::Stop => Verdict::Stop(said.text(words::Why::No)),
            Answer::Nobody(why) => Verdict::Stop(said.text(why)),
        }
    }
}

/// Doma's own folder for what isn't in the profile, `~/.local/state/doma`.
fn state_folder() -> Option<PathBuf> {
    let folder = |name: &str| {
        env::var_os(name)
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
    };
    folder("DOMA_STATE")
        .or_else(|| Some(folder("XDG_STATE_HOME")?.join("doma")))
        .or_else(|| Some(folder("HOME")?.join(".local/state/doma")))
}

/// `security.keys-in-pushes` in the profile. It is read only when there is a key, so a push without one doesn't wait for it. On, if
/// there is no profile or it can't be read.
fn is_on() -> bool {
    let read = || {
        let root = env::var_os("DOMA_PROFILE")
            .map(PathBuf::from)
            .or_else(|| Some(PathBuf::from(env::var_os("HOME")?).join(".config/doma")))
            .filter(|root| root.is_dir())?;
        let folder =
            doma_profile::local_profile(&root, &state_folder()?.join("local.toml")).ok()?;
        let setup = doma_profile::Profile::load(&folder, None)
            .ok()?
            .setup(None)
            .ok()?;
        Some(setup.security.keys_in_pushes)
    };
    read().unwrap_or(true)
}
