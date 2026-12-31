//! How programs use what Doma Keys keeps, without seeing it where that is possible.
//!
//! - [`agent`]: `ssh`, `git push` and signing of commits. They never see a key. [`look`] says what they are about to do, [`hosts`] who a server
//!   is, and [`move_in`] takes the keys out of the files where they are now.
//! - [`github`]: `gh`, which never sees its token either.
//! - [`cargo`]: `cargo publish`, which gets the token.
//! - [`credential`]: Git over https, which gets it, too.
//! - [`run`]: any command with the values of a project, which it and all that it starts can read.
//! - [`moving`]: the token of `gh`, those of Cargo and a [`.env`](env) go into Doma Keys, and back again.
//! - [`mover`]: `doma keys move`, with a program of its own for the file of `gh`, which is protected.
//! - [`prompt`]: asks somebody at a terminal for something secret.
//!
//! None of it decides anything. That is up to the service, which knows who asks. **Only [`agent`] and [`github`] run beside the service. The
//! others are in programs of the owner,** and everything that they say is only said.

pub mod agent;
pub mod cargo;
pub mod credential;
pub mod env;
mod files;
pub mod git;
mod git_host;
pub mod github;
pub mod hosts;
pub mod keys;
pub mod look;
pub mod move_in;
pub mod mover;
pub mod moving;
pub mod prompt;
mod proxy;
pub mod run;
pub mod wire;

/// For a program that has something secret in its memory for a moment. Every program of the owner could make it crash just then, and systemd would
/// keep its memory in a file that they all can read. Nobody may look into it either. Another program that it turns into has its own rules.
pub fn keep_out() {
    // On a virtual screen, the stand-in for the guard is a program of the owner, and has to see who this is. Only a build for tests believes the
    // environment, as in `doma_keys::door`.
    let is_named = |name| std::env::var_os(name).is_some();
    let is_a_trial =
        cfg!(debug_assertions) && ["DOMA_KEYS", "DOMA_SCREEN"].into_iter().any(is_named);
    if !is_a_trial {
        let hidden = rustix::process::DumpableBehavior::NotDumpable;
        let _ = rustix::process::set_dumpable_behavior(hidden);
    }
}

#[cfg(test)]
mod tests {
    use rustix::process::{DumpableBehavior, dumpable_behavior};

    #[test]
    fn nobody_makes_it_crash_to_read_its_memory() {
        assert_eq!(dumpable_behavior().unwrap(), DumpableBehavior::Dumpable);
        super::keep_out();
        assert_eq!(dumpable_behavior().unwrap(), DumpableBehavior::NotDumpable);
    }
}
