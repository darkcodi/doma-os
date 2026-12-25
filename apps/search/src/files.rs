//! The files and folders of the home folder, by name.
//!
//! A thread of its own looks through the home folder once and is told by the kernel about every change after that. At rest
//! it sleeps. It answers questions while it is still looking, with what it has seen so far, and again once it is done.
//!
//! What nobody looks for by name is left out: what is in hidden folders, in `node_modules`, in folders that are marked as
//! caches, and on network drives. A hidden file or folder itself can be found.

mod keeper;
mod mounts;
mod names;

use crate::rank::Query;
use keeper::Keeper;
use rustix::event::{EventfdFlags, eventfd};
use std::collections::HashMap;
use std::io;
use std::os::fd::OwnedFd;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Sender, channel};

/// A file or folder that fits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hit {
    /// `~/Projects/blocks.blend`
    pub path: String,
    pub folder: bool,
    /// How well it fits, with everything that counts for a file.
    pub points: i32,
}

impl Hit {
    pub fn name(&self) -> &str {
        self.path.rsplit('/').next().unwrap_or(&self.path)
    }
}

/// The answer to a question.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    /// The number the question came with.
    pub request: u64,
    /// The best first.
    pub hits: Vec<Hit>,
    /// False while the home folder is still being looked through.
    pub complete: bool,
}

/// How much is kept in memory.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// Files and folders. A quarter of a million takes about 7 MB. The ones deepest down are left out first.
    pub names: usize,
    /// How many hits an answer has.
    pub hits: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            names: 250_000,
            hits: 24,
        }
    }
}

enum Command {
    Ask {
        request: u64,
        query: Query,
        chosen: HashMap<String, i32>,
    },
    Opened,
    Closed,
}

/// The running index.
#[derive(Debug)]
pub struct Files {
    commands: Option<Sender<Command>>,
    wake: Arc<OwnedFd>,
}

impl Files {
    /// Begins to look through the home folder. `tell` gets every answer, on the thread of the index.
    pub fn start(
        home: PathBuf,
        limits: Limits,
        tell: impl Fn(Found) + Send + 'static,
    ) -> io::Result<Files> {
        let wake = Arc::new(eventfd(0, EventfdFlags::CLOEXEC | EventfdFlags::NONBLOCK)?);
        let (commands, receiver) = channel();
        let keeper = Keeper::new(home, limits, Box::new(tell))?;
        let woken = Arc::clone(&wake);
        std::thread::Builder::new()
            .name("files".into())
            .stack_size(256 * 1024)
            .spawn(move || {
                // Looking through the home folder must not slow down anything the owner is doing.
                let _ = rustix::process::nice(10);
                keeper.run(&receiver, &woken);
            })?;
        Ok(Files {
            commands: Some(commands),
            wake,
        })
    }

    /// Asks for the files that fit. `chosen` has points for paths that were chosen before.
    ///
    /// The answer comes through `tell`, and again with the same number when it has become a different one.
    pub fn ask(&self, request: u64, query: Query, chosen: HashMap<String, i32>) {
        self.send(Command::Ask {
            request,
            query,
            chosen,
        });
    }

    /// Search was opened. Folders that the kernel doesn't watch for us are looked at again.
    pub fn opened(&self) {
        self.send(Command::Opened);
    }

    /// Nobody waits for answers any more.
    pub fn closed(&self) {
        self.send(Command::Closed);
    }

    fn send(&self, command: Command) {
        if let Some(commands) = &self.commands {
            let _ = commands.send(command);
        }
        self.wake();
    }

    fn wake(&self) {
        // Full means that it is awake already.
        let _ = rustix::io::write(&self.wake, &1u64.to_ne_bytes());
    }
}

impl Drop for Files {
    fn drop(&mut self) {
        self.commands = None;
        self.wake();
    }
}

#[cfg(test)]
mod tests;
