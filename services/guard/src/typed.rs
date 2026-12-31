//! Whether the owner has typed something. **Whoever has to know that asks here,** and never [`Chain::typed`] alone: that one only says who has
//! started whom. A line in `~/.bashrc` that runs `sudo`, or a function with the name of `ls` that does it, looks typed there.
//!
//! So this has a look at what the shell has read, too ([`doma_starts::shells`]). If that has changed, it counts as a program, and the window
//! says why. There the owner can say once that the change was theirs.

use crate::guard::Guard;
use doma_guard::Answer;
use doma_guard::root::free;
use doma_starts::shells::{Change, Shells, Typed};
use doma_who::{Chain, End};
use std::sync::Arc;
use std::time::Duration;

/// It takes a few thousandths of a second. A folder that doesn't answer at all shouldn't hold anybody up, and `sudo` waits for 2 seconds
/// (`crates/sudo-gate`).
const LONGEST: Duration = Duration::from_millis(1500);

/// Whether somebody has to be asked before a command becomes root.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Free {
    /// No, and this is why.
    Yes(Answer),
    /// It would have been typed, if these were as root knows them.
    Changed(Vec<Change>),
    No,
}

impl Guard {
    /// The first process of the chain is about to become root.
    pub async fn free(&self, chain: &Chain) -> Free {
        match free(chain) {
            Some(Answer::Typed) => match self.changes(chain).await {
                changes if changes.is_empty() => Free::Yes(Answer::Typed),
                changes => Free::Changed(changes),
            },
            Some(answer) => Free::Yes(answer),
            None => Free::No,
        }
    }

    /// What isn't as root knows it, for the shell in which the owner has typed the first process of this chain or one further up. Empty if
    /// everything is, or if nobody has typed anything.
    pub async fn changes(&self, chain: &Chain) -> Vec<Change> {
        let Some(shells) = self.shells.clone() else {
            return Vec::new();
        };
        let Some(typed) = self.typed(chain) else {
            return Vec::new();
        };
        // Files take their time, and others shouldn't wait for them.
        let look = tokio::task::spawn_blocking(move || shells.changed(&typed));
        match tokio::time::timeout(LONGEST, look).await {
            Ok(Ok(changes)) => changes,
            _ => {
                tracing::error!("Looking at the files of a shell takes too long");
                vec![Change::unknown()]
            }
        }
    }

    fn typed(&self, chain: &Chain) -> Option<Typed> {
        let all = 0..chain.programs.len();
        let (at, shells) = all
            .into_iter()
            .find_map(|at| Some((at, chain.typed_in(at)?)))?;
        let command = &chain.programs[at];
        // In hundredths of a second.
        let since = |start: u64| Duration::from_millis(start.saturating_mul(10));
        let environment = |pid| self.reader.environment(pid);
        let session = chain.programs.last().filter(|_| chain.end == End::Desktop);
        Some(Typed {
            shells: shells
                .iter()
                .map(|shell| (shell.name.clone(), since(shell.start)))
                .collect(),
            began: since(command.start),
            folder: command.folder.clone().unwrap_or_else(|| "/".into()),
            first: shells.last().map(|shell| environment(shell.pid))?,
            now: environment(command.pid),
            session: session
                .map(|session| environment(session.pid))
                .unwrap_or_default(),
        })
    }

    /// The owner says that these changes were theirs. The list of what may start hears about it as well, or the next start of the computer
    /// would put them away.
    pub(crate) fn vouch(&self, changes: &[Change]) {
        let Some(shells) = &self.shells else { return };
        let known = shells.vouch(changes);
        let Some(bus) = self.bus.get().cloned().filter(|_| !known.is_empty()) else {
            return;
        };
        tokio::spawn(async move {
            let told = async {
                let known = serde_json::to_string(&known)
                    .map_err(|error| doma_bus::Error::Failed(error.to_string()))?;
                let starts = doma_bus::StartsProxy::new(&bus).await?;
                Ok::<_, doma_bus::Error>(starts.vouch(&known).await?)
            };
            if let Err(error) = told.await {
                tracing::warn!("The next start may put away what the owner has changed: {error}");
            }
        });
    }
}

/// Notices what goes, for as long as this service runs. The kernel only wakes it up when something comes or goes in one of these folders.
pub async fn follow(shells: Arc<Shells>) -> std::io::Result<()> {
    let kernel = rustix::io::dup(shells.kernel())?;
    // SAFETY: it stays open for as long as this has it, and nobody else has this one.
    let kernel = unsafe { tokio::io::unix::AsyncFd::register(kernel) }?;
    loop {
        let mut ready = kernel.readable().await?;
        let own = shells.clone();
        let done = tokio::task::spawn_blocking(move || own.follow()).await;
        done.map_err(std::io::Error::other)?;
        ready.clear_ready();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::guard::Setup;
    use crate::window::{Desktop, Window};
    use doma_guard::Who;
    use doma_starts::kept::Store;
    use doma_starts::look::System;
    use doma_starts::shells::sentence;
    use doma_who::Reader;
    use doma_who::fake::{Made, SHELL, TERMINAL, claude, proc, terminal};

    const SUDO: i32 = 4711;

    fn guard(all: &[Made<'_>]) -> (tempfile::TempDir, Guard) {
        let folder = tempfile::tempdir().unwrap();
        let home = folder.path().join("home");
        std::fs::create_dir(&home).unwrap();
        let store = Store::new(folder.path().join("kept"));
        store.write(&Default::default()).unwrap();
        let shells = Shells::new(home.clone(), None, System::default(), store).unwrap();
        let guard = Guard::new(Setup {
            reader: Reader::new(proc(folder.path(), all), Vec::new()),
            folder: folder.path().join("log"),
            home,
            window: Window {
                program: "/none".into(),
                desktop: Desktop::Own,
            },
            patience: Duration::from_secs(1),
            shells: Some(Arc::new(shells)),
        });
        (folder, guard)
    }

    #[tokio::test]
    async fn a_line_in_bashrc_doesnt_type() {
        let mut all = terminal(SUDO);
        all.push(Made {
            pid: SUDO,
            parent: SHELL,
            file: "/nix/store/s-sudo/bin/sudo",
            words: &["sudo", "true"],
            terminal: TERMINAL,
            foreground: SUDO,
            user: 0,
            ..Made::default()
        });
        let (folder, guard) = guard(&all);
        let chain = guard.reader.of_pid(SUDO).unwrap();
        assert_eq!(guard.free(&chain).await, Free::Yes(Answer::Typed));
        std::fs::write(folder.path().join("home/.bashrc"), "sudo x\n").unwrap();
        let Free::Changed(changes) = guard.free(&chain).await else {
            panic!("it counts as typed");
        };
        let why = sentence(&changes);
        assert_eq!(why, "~/.bashrc has changed since you signed in.");
        let mut who = Who::of(&chain, String::new());
        assert!(who.typed && who.programs[0].typed && who.by.is_owner);
        who.has_changed(why);
        assert!(!who.typed && !who.programs.iter().any(|one| one.typed) && !who.by.is_owner);
        guard.vouch(&changes);
        assert_eq!(guard.free(&chain).await, Free::Yes(Answer::Typed));
    }

    /// The owner has typed `claude`, and what that one does was never typed.
    #[tokio::test]
    async fn nobody_looks_at_files_for_a_program() {
        let (folder, guard) = guard(&claude(SUDO));
        std::fs::write(folder.path().join("home/.bashrc"), "sudo x\n").unwrap();
        let chain = guard.reader.of_pid(SUDO).unwrap();
        assert_eq!(guard.free(&chain).await, Free::No);
    }
}
