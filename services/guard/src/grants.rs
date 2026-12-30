//! What is allowed for a while: which program, what for, and until when. Only in memory, so a restart of the computer ends all of them.

use crate::guard::Changed;
use doma_guard::{By, Grant, Kind};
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
    #[allow(clippy::too_many_arguments)]
    pub fn give(
        &self,
        chain: &Chain,
        by: By,
        kind: Kind,
        item: &str,
        wants: &str,
        minutes: u32,
    ) -> Option<Timestamp> {
        let asker = chain.asker();
        let who = asker.key();
        let held = doma_who::hold(asker.pid)?;
        // Now its number can't go to another one.
        if !Reader::default().is_there(who) {
            return None;
        }
        let long = Duration::from_secs(u64::from(minutes) * 60);
        let since = Timestamp::now();
        let until = since.saturating_add(i64::from(minutes).minutes()).ok()?;
        let id = self.with(|list| {
            list.last += 1;
            list.given.push(Given {
                grant: Grant {
                    id: list.last,
                    kind,
                    item: item.into(),
                    wants: wants.into(),
                    by,
                    pid: asker.pid,
                    since,
                    until,
                    ..Grant::default()
                },
                who,
                until: now() + long,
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
        Some(until)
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
