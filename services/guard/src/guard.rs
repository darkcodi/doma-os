//! Is it allowed, or does somebody have to be asked?

use crate::grants::{Grants, ended};
use crate::log::Log;
use crate::window::Window;
use doma_guard::{Answer, By, Entry, Kind, Question, Shown, Verdict};
use doma_permissions::Patience;
use doma_who::{Chain, Reader};
use jiff::Timestamp;
use std::os::fd::{AsFd, OwnedFd};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};
use tokio::sync::{Mutex as Turn, Notify};

/// How long a question is open. An agent goes on without it, and nobody remembers a longer one.
pub const PATIENCE: Duration = Duration::from_secs(5 * 60);

/// So many questions wait at most. A program that asks in a loop is turned away.
const MOST: usize = 16;

/// Rings when the log or the list of permissions has something new.
#[derive(Clone, Default)]
pub struct Changed(Arc<Notify>);

impl Changed {
    pub fn tell(&self) {
        self.0.notify_one();
    }

    pub async fn wait(&self) {
        self.0.notified().await;
    }
}

/// How it was set up.
pub struct Setup {
    pub reader: Reader,
    /// Where the log is.
    pub folder: PathBuf,
    /// The owner's home, which paths show as `~`.
    pub home: PathBuf,
    pub window: Window,
    pub patience: Duration,
}

pub struct Guard {
    pub reader: Reader,
    pub log: Log,
    pub grants: Grants,
    pub changed: Changed,
    home: PathBuf,
    window: Window,
    /// How long a question is open.
    open: Duration,
    /// Who has heard no three times in a row waits before they may ask again.
    patience: Mutex<Patience>,
    /// One window after the other.
    turn: Turn<()>,
    waiting: AtomicUsize,
}

/// Counts a question for as long as somebody waits for its answer.
struct Waiting<'a>(&'a AtomicUsize);

impl Drop for Waiting<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

impl Guard {
    pub fn new(setup: Setup) -> Guard {
        let changed = Changed::default();
        let log = Log::new(setup.folder);
        log.tidy_up();
        Guard {
            reader: setup.reader,
            log,
            grants: Grants::new(changed.clone()),
            changed,
            home: setup.home,
            window: setup.window,
            open: setup.patience,
            patience: Mutex::default(),
            turn: Turn::new(()),
            waiting: AtomicUsize::new(0),
        }
    }

    /// Adds a line to the log, with the time if it has none.
    pub fn write(&self, mut entry: Entry) {
        if entry.at == Timestamp::default() {
            entry.at = Timestamp::now();
        }
        self.log.write(entry);
        self.changed.tell();
    }

    /// `~/Projects/shop`
    pub fn short(&self, folder: &Path) -> String {
        match folder.strip_prefix(&self.home) {
            Ok(rest) if rest.as_os_str().is_empty() => "~".into(),
            Ok(rest) => format!("~/{}", rest.display()),
            Err(_) => folder.display().to_string(),
        }
    }

    /// For the bus: finds out who that process is, and asks for it.
    pub async fn ask_for(&self, question: &Question, who: OwnedFd) -> Verdict {
        // Nobody has asked if it is gone.
        match self.reader.of_pidfd(who.as_fd()) {
            Some(chain) => self.ask(question, &chain, who).await,
            None => Verdict::default(),
        }
    }

    /// Asks the owner, if nothing allows it yet, and writes the answer into the log. `who` is the first process of the chain. The window
    /// closes when that one ends, or the one that has started it.
    pub async fn ask(&self, question: &Question, chain: &Chain, who: OwnedFd) -> Verdict {
        let verdict = self.decide(question, chain, who).await;
        let folder = chain.first().folder.as_deref();
        self.write(Entry {
            kind: question.kind,
            program: question.program.clone(),
            what: question.what.clone(),
            folder: folder.map(|folder| self.short(folder)).unwrap_or_default(),
            by: self.by(chain),
            answer: verdict.answer,
            until: verdict.until,
            item: question.item.clone(),
            ..Entry::default()
        });
        verdict
    }

    /// Who it was, for the log and for the window.
    pub fn by(&self, chain: &Chain) -> By {
        let by = By::of(chain);
        let asker = chain.asker().folder.as_deref();
        By {
            // Not the name of the owner.
            place: if asker == Some(&self.home) {
                String::new()
            } else {
                by.place
            },
            ..by
        }
    }

    fn patience(&self) -> MutexGuard<'_, Patience> {
        self.patience.lock().unwrap_or_else(PoisonError::into_inner)
    }

    async fn decide(&self, question: &Question, chain: &Chain, who: OwnedFd) -> Verdict {
        let only = |answer| Verdict {
            answer,
            until: None,
        };
        let allowed = || {
            let until = self.grants.covers(question.kind, &question.item, chain)?;
            Some(Verdict {
                answer: Answer::Until,
                until: Some(until),
            })
        };
        if let Some(verdict) = allowed() {
            return verdict;
        }
        let asker = format!("{:?}", chain.asker().key());
        let turned_away = self.patience().pauses(&asker, Instant::now()).is_some();
        if turned_away || self.waiting.load(Ordering::Relaxed) >= MOST {
            return only(Answer::NotAllowed);
        }
        self.waiting.fetch_add(1, Ordering::Relaxed);
        let _waiting = Waiting(&self.waiting);
        let answer = async {
            let _turn = self.turn.lock().await;
            // The answer to the question before can be for this one, too.
            if let Some(verdict) = allowed() {
                return verdict;
            }
            let shown = Shown {
                question: question.clone(),
                by: self.by(chain),
                folder: chain
                    .first()
                    .folder
                    .as_deref()
                    .map(|folder| self.short(folder))
                    .unwrap_or_default(),
            };
            let kind = if question.kind == Kind::Key {
                "key"
            } else {
                "root"
            };
            match self.window.ask(&self.reader, kind, &shown).await {
                Ok(answer @ (Answer::Once | Answer::No)) => only(answer),
                Ok(Answer::Until) if question.minutes > 0 => {
                    let (kind, item) = (question.kind, &question.item);
                    let until =
                        self.grants
                            .give(chain, kind, item, &question.wants, question.minutes);
                    Verdict {
                        answer: Answer::Until,
                        until,
                    }
                }
                Ok(_) => only(Answer::Nobody),
                Err(why) => {
                    tracing::warn!("The owner can't be asked: {why}");
                    only(Answer::Nobody)
                }
            }
        };
        let verdict = tokio::select! {
            verdict = answer => verdict,
            () = tokio::time::sleep(self.open) => only(Answer::Nobody),
            () = gone(chain, who) => only(Answer::Nobody),
        };
        if verdict.answer != Answer::Nobody {
            let yes = verdict.answer.is_yes();
            self.patience().answered(&asker, yes, Instant::now());
        }
        verdict
    }
}

/// Whoever asked has ended, or the program that waits for it. Nobody can end a `sudo` that waits, because it belongs to root, but an
/// agent that gives up ends its shell.
async fn gone(chain: &Chain, who: OwnedFd) {
    let above = chain
        .programs
        .get(1)
        .filter(|above| above.user != 0)
        .and_then(|above| doma_who::hold(above.pid));
    match above {
        Some(above) => {
            tokio::select! {
                () = ended(who) => {}
                () = ended(above) => {}
            }
        }
        None => ended(who).await,
    }
}
