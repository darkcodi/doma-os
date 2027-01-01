//! What is allowed for a while: which program, what for, and until when. Only in memory, so a restart of the computer ends all of them.

use crate::guard::Changed;
use doma_guard::{By, Grant, Kind, Question};
use doma_who::{Chain, Reader};
use jiff::{Timestamp, ToSpan};
use rustix::time::{ClockId, clock_gettime};
use std::os::fd::OwnedFd;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;
use tokio::io::Interest;
use tokio::io::unix::AsyncFd;

/// The time since the computer started, also while it slept. Nobody can set this clock.
fn now() -> Duration {
    let now = clock_gettime(ClockId::Boottime);
    Duration::new(now.tv_sec as u64, now.tv_nsec as u32)
}

struct Given {
    grant: Grant,
    /// The program, as [`doma_who::Program::key`].
    who: (i32, u64),
    until: Duration,
}

#[derive(Default)]
struct List {
    last: u64,
    given: Vec<Given>,
}

#[derive(Clone)]
pub struct Grants {
    list: Arc<Mutex<List>>,
    changed: Changed,
}

impl Grants {
    pub fn new(changed: Changed) -> Grants {
        Grants {
            list: Arc::default(),
            changed,
        }
    }

    fn with<T>(&self, change: impl FnOnce(&mut List) -> T) -> T {
        let mut list = self.list.lock().unwrap_or_else(PoisonError::into_inner);
        let now = now();
        list.given.retain(|given| given.until > now);
        change(&mut list)
    }

    /// Until when this is allowed for the first process of the chain, because something in it may do that.
    pub fn covers(&self, kind: Kind, item: &str, chain: &Chain) -> Option<Timestamp> {
        self.with(|list| {
            let mut given = list.given.iter();
            let given = given.find(|given| {
                let grant = &given.grant;
                grant.kind == kind && grant.item == item && chain.is_covered_by(given.who)
            });
            given.map(|given| given.grant.until)
        })
    }

    /// Allows it for the program that asked, until the time is over or the program ends. `None` if it has ended already.
    pub fn give(&self, chain: &Chain, by: By, question: &Question) -> Option<Timestamp> {
        self.give_to(chain.asker().key(), by, question)
            .map(|grant| grant.until)
    }

    /// The same for any process.
    pub fn give_to(&self, who: (i32, u64), by: By, question: &Question) -> Option<Grant> {
        let minutes = question.minutes;
        let since = Timestamp::now();
        let grant = Grant {
            id: 0,
            kind: question.kind,
            item: question.item.clone(),
            wants: crate::always::wants(question),
            by,
            pid: who.0,
            since,
            until: since.saturating_add(i64::from(minutes).minutes()).ok()?,
            always: false,
            at: question.at.clone(),
            private: question.private,
        };
        let long = Duration::from_secs(u64::from(minutes) * 60);
        let id = self.restore(&grant, who, long);
        (id != 0).then_some(Grant { id, ..grant })
    }

    /// Something that was allowed before, for the time that is left. Returns its number, or 0 if that program has ended.
    pub fn restore(&self, grant: &Grant, who: (i32, u64), left: Duration) -> u64 {
        let Some(held) = doma_who::hold(who.0) else {
            return 0;
        };
        // Now its number can't go to another one.
        if !Reader::default().is_there(who) {
            return 0;
        }
        let id = self.with(|list| {
            list.last += 1;
            list.given.push(Given {
                grant: Grant {
                    id: list.last,
                    ..grant.clone()
                },
                who,
                until: now() + left,
            });
            list.last
        });
        let grants = self.clone();
        tokio::spawn(async move {
            tokio::select! {
                () = ended(held) => {}
                () = grants.is_over(id) => {}
            }
            grants.take_back(id);
        });
        id
    }

    /// The clock of tokio stands still while the computer sleeps, so it looks again.
    async fn is_over(&self, id: u64) {
        loop {
            let left = self.with(|list| {
                let given = list.given.iter().find(|given| given.grant.id == id);
                given.map(|given| given.until.saturating_sub(now()))
            });
            match left {
                Some(left) => tokio::time::sleep(left).await,
                None => return,
            }
        }
    }

    pub fn take_back(&self, id: u64) {
        self.with(|list| list.given.retain(|given| given.grant.id != id));
        self.changed.tell();
    }

    pub fn list(&self) -> Vec<Grant> {
        self.with(|list| list.given.iter().map(|given| given.grant.clone()).collect())
    }
}

/// Returns once this process has ended.
pub async fn ended(process: OwnedFd) {
    // SAFETY: an `OwnedFd` always gives the same number, and closes it only once it is dropped.
    match unsafe { AsyncFd::register_with_interest(process, Interest::READABLE) } {
        Ok(process) => {
            let _ = process.readable().await;
        }
        Err(error) => {
            tracing::warn!("A process can't be watched: {error:?}");
            std::future::pending().await
        }
    }
}
