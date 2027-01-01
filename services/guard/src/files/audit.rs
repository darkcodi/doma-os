//! Allowed checks on protected files. A busy browser must not fill the ring, queue or log of refusals.
//! Everything in here is for the owner's log. Nothing here decides who may open a file or sends a balloon.

use super::{Files, locked};
use doma_guard::{Answer, By, Entry, Kind, clean};
use doma_protected::{Access, AllowedBy, Hook, Protection};
use jiff::Timestamp;
use std::collections::BTreeMap;
use std::io;
use std::os::fd::AsFd;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::Interest;
use tokio::io::unix::AsyncFd;
use tokio::sync::mpsc;

/// At most two batches at once, one on its way to disk. Only a note starts a wait.
const MOST: usize = 2048;
const TOGETHER: Duration = Duration::from_millis(500);

pub(super) fn listen(files: Arc<Files>, protection: &Protection) -> io::Result<()> {
    let mut notes = protection.accesses()?;
    let fd = notes.as_fd().try_clone_to_owned()?;
    // Clear the edge before draining, so a final arrival even between the last read and the wait wakes us.
    // SAFETY: This dedicated descriptor stays with the reader task until it ends.
    let fd = unsafe { AsyncFd::register_with_interest(fd, Interest::READABLE) }?;
    let waiting = Arc::new(Mutex::new(Batch::default()));
    let next = waiting.clone();
    let (send, mut heard) = mpsc::channel(1);
    tokio::spawn(async move {
        let mut lost = 0;
        while let Ok(mut ready) = fd.readable().await {
            ready.clear_ready();
            drop(ready);
            loop {
                let some = notes.read();
                let empty = some.is_empty();
                let missed = notes.missed().unwrap_or(lost);
                if !empty || missed != lost {
                    let mut batch = locked(&next);
                    let first = batch.calls.is_empty() && batch.missed == 0;
                    batch.add(some, missed.saturating_sub(lost));
                    lost = missed;
                    if first {
                        let _ = send.try_send(());
                    }
                }
                if empty {
                    break;
                }
                tokio::task::yield_now().await;
            }
        }
    });
    tokio::spawn(async move {
        while heard.recv().await.is_some() {
            tokio::time::sleep(TOGETHER).await;
            let batch = std::mem::take(&mut *locked(&waiting));
            let files = files.clone();
            if let Err(error) = tokio::task::spawn_blocking(move || batch.write(&files)).await {
                tracing::warn!("Allowed file accesses were lost: {error}");
            }
        }
    });
    Ok(())
}

/// Even if the same tool opens the same file twice, keep its different invocations and callers apart.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct Actor {
    program: PathBuf,
    processes: Vec<(i32, u64, String)>,
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct Call {
    actor: Actor,
    thing: u32,
    file: PathBuf,
    action: &'static str,
    listed: bool,
}

#[derive(Default)]
pub(super) struct Batch {
    calls: BTreeMap<Call, (Timestamp, u32)>,
    missed: u64,
}

impl Batch {
    pub(super) fn add(&mut self, accesses: Vec<Access>, missed: u64) {
        self.missed = self.missed.saturating_add(missed);
        for Access { note, by } in accesses {
            let action = match note.what {
                Hook::Open => "open this file",
                Hook::Change => "change this file",
                Hook::Rename => "rename this file",
                Hook::Link => "add a name for this file",
                Hook::Create => "create this file",
                Hook::CreateFolder => "create this folder",
                Hook::CreateLink => "create this link",
                Hook::CreateOther => "create this item",
                Hook::Delete => "delete this file",
                Hook::DeleteFolder => "delete this folder",
                Hook::Connect => "connect to this socket",
                Hook::LoadCode | Hook::Control | Hook::StartControlled => continue,
            };
            let processes = note
                .processes
                .into_iter()
                .map(|p| (p.id, p.since, p.name))
                .collect();
            let call = Call {
                actor: Actor {
                    program: note.program,
                    processes,
                },
                thing: note.thing,
                file: note.file,
                action,
                listed: by == AllowedBy::Program,
            };
            if let Some((_, times)) = self.calls.get_mut(&call) {
                *times = times.saturating_add(1);
            } else if self.calls.len() < MOST {
                self.calls.insert(call, (Timestamp::now(), 1));
            } else {
                self.missed = self.missed.saturating_add(1);
            }
        }
    }

    pub(super) fn write(self, files: &Files) {
        let mut entries = Vec::new();
        let mut actors = BTreeMap::new();
        for (call, (at, times)) in self.calls {
            let (program, by, folder) = actors
                .entry(call.actor)
                .or_insert_with_key(|actor| actor.describe(files));
            // The owner may have changed the list since the kernel sent the note.
            let item = locked(&files.side)
                .told
                .thing_of(call.thing)
                .map(|(name, _)| name.to_owned())
                .unwrap_or_default();
            let who = if call.listed {
                "The program is on the list and may"
            } else {
                "This process has permission to"
            };
            entries.push(Entry {
                at,
                kind: Kind::File,
                answer: Answer::Allowed,
                private: true,
                what: files.place(&call.file, &item),
                program: program.clone(),
                by: by.clone(),
                folder: folder.clone(),
                item,
                times,
                used: format!("{who} {}.", call.action),
                ..Entry::default()
            });
        }
        if self.missed > 0 {
            entries.push(Entry {
                at: Timestamp::now(),
                kind: Kind::File,
                private: true,
                program: "Doma".into(),
                what: format!(
                    "{} allowed file operations couldn't be recorded.",
                    self.missed
                ),
                used: "More events came at once than the guard could keep.".into(),
                ..Entry::default()
            });
        }
        if entries.is_empty() {
            return;
        }
        entries.sort_by_key(|entry| entry.at);
        match files.guard.log.accesses(&entries) {
            Ok(()) => files.guard.changed.tell(),
            Err(error) => tracing::warn!("Allowed file accesses couldn't be recorded: {error}"),
        }
    }
}

impl Actor {
    /// Look into /proc once per invocation and batch. Command arguments never enter the log.
    fn describe(&self, files: &Files) -> (String, By, String) {
        let Some((pid, since, name)) = self.processes.first() else {
            return ("A program".into(), By::default(), String::new());
        };
        let chain = files.guard.reader.of(*pid, *since);
        if let Some(chain) = chain.filter(|chain| {
            chain
                .first()
                .file
                .as_ref()
                .is_some_and(|file| file == &self.program)
                && self
                    .processes
                    .iter()
                    .take_while(|(id, _, _)| *id > 1)
                    .enumerate()
                    .all(|(at, (pid, since, _))| {
                        chain
                            .programs
                            .get(at)
                            .is_some_and(|one| (*pid, *since) == one.key())
                    })
        }) {
            let folder = chain
                .first()
                .folder
                .as_deref()
                .map(|folder| clean(&files.guard.short(folder), 200))
                .unwrap_or_default();
            return (
                clean(&chain.first().people(), 60),
                files.guard.by(&chain),
                folder,
            );
        }
        // The executable may already have changed or ended. Use the names from that instant, including
        // a parent above a shell that has also ended. They are descriptions, never proof of identity.
        let program = super::refusals::people_without(
            name,
            self.program.is_absolute().then_some(&self.program),
            None,
        )
        .0;
        let mut parents = self
            .processes
            .iter()
            .skip(1)
            .filter(|(id, _, _)| *id > 1)
            .map(|(_, _, name)| name.as_str());
        let mut names: Vec<_> = parents.clone().rev().collect();
        names.push(&program);
        let line = clean(&names.join(" › "), 300);
        let agent = parents.clone().find_map(|name| match name {
            "claude" | "claude-code" => Some("Claude Code"),
            "codex" | "codex-tui" => Some("Codex"),
            _ => None,
        });
        let name = agent.or_else(|| parents.next()).unwrap_or(&program);
        let by = By {
            name: clean(name, 60),
            line,
            ..By::default()
        };
        (program, by, String::new())
    }
}
