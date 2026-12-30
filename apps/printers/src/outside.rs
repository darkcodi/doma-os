//! What is outside of the windows: the print service, the profile that says whether printing is on, and other apps.
//!
//! Between two changes, nothing happens. CUPS says on the system bus when something is printed or goes wrong, and the profile
//! service when a setting is different. Only **Add Printer** looks again and again, while its list shows.

use crate::app::Msg;
use crate::bring::{self, Running, Waiting};
use doma_bus::preferences::{Section, Snapshot};
use doma_bus::types::{JobState, Status};
use doma_bus::{ProfileProxy, SessionProxy};
use doma_printing::drivers::Driver;
use doma_printing::{Act, Changes, Cups, Trouble};
use doma_profile::{Change, Computers, PrinterQueues, Setup};
use doma_toolkit::{Cx, Sender};
use futures_util::StreamExt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;
use tokio::sync::Notify;
use zbus::Connection;

/// The setting that switches the print service on.
pub const SETTING: &str = "services.printing";
/// How long one look for printers takes.
const LOOKS: u16 = 8;
const SOON: Duration = Duration::from_secs(10);

/// What the profile says about printing.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Known {
    pub on: bool,
    /// How many changes aren't committed.
    pub uncommitted: usize,
    /// The drivers in the profile that this version of Doma knows.
    pub drivers: Vec<Driver>,
    /// What isn't active yet, and would be activated with a driver.
    pub waits: Vec<Waiting>,
}

pub trait Outside: 'static {
    /// Follows the profile, with [`Msg::Known`].
    fn listen(&mut self, cx: &mut Cx<Msg>);
    /// Whether there is a print service on this computer.
    fn is_there(&self) -> bool;
    /// Follows the print service, with [`Msg::Look`]. If that goes on already, `again` makes it look once more.
    fn follow(&mut self, again: bool, cx: &mut Cx<Msg>);
    /// Ends in [`Msg::Did`]. Taking back a provisional queue never edits the profile.
    fn act(&mut self, act: Act, provisional: bool, cx: &mut Cx<Msg>);
    /// Looks once for printers that are switched on, with [`Msg::Found`].
    fn find(&mut self, turn: u64, cx: &mut Cx<Msg>);
    /// Ends in [`Msg::Added`].
    fn add(&mut self, turn: u64, address: String, name: String, place: String, cx: &mut Cx<Msg>);
    /// The same with a driver that is in the system, by the name of its description.
    fn add_with_driver(
        &mut self,
        turn: u64,
        address: String,
        name: String,
        place: String,
        description: String,
        cx: &mut Cx<Msg>,
    );
    /// Brings a driver into the system, with [`Msg::Brings`] and at the end [`Msg::Brought`]. `agreed` are the keys of what else
    /// may be activated.
    fn bring(&mut self, turn: u64, driver: Driver, agreed: Vec<String>, cx: &mut Cx<Msg>);
    /// Stops that, and takes this driver out of the profile again. Ends in [`Msg::GaveBack`].
    fn stop(&mut self, driver: Option<Driver>, cx: &mut Cx<Msg>);
    /// Takes a driver that nothing prints with any more out of the profile. Ends in [`Msg::GaveBack`].
    fn give_back(&mut self, driver: Driver, cx: &mut Cx<Msg>);
    /// A balloon. A click on it opens the address.
    fn say(&mut self, title: String, text: String, address: String, cx: &mut Cx<Msg>);
    /// Writes into the profile that printing is on, and ends in [`Msg::TurnedOn`].
    fn turn_on(&mut self, cx: &mut Cx<Msg>);
    /// Opens another app of Doma.
    fn open(&mut self, app: &str, what: Vec<String>, cx: &mut Cx<Msg>);
}

/// This computer.
pub struct Here {
    cups: Cups,
    follows: Arc<AtomicBool>,
    again: Arc<Notify>,
    running: Running,
    profile: Arc<Mutex<Option<Snapshot>>>,
    changes: Arc<tokio::sync::Mutex<()>>,
}

impl Here {
    pub fn new() -> Here {
        Here::with(Cups::here())
    }

    pub fn with(cups: Cups) -> Here {
        Here {
            cups,
            follows: Arc::default(),
            again: Arc::default(),
            running: Running::default(),
            profile: Arc::default(),
            changes: Arc::default(),
        }
    }
}

impl Default for Here {
    fn default() -> Here {
        Here::new()
    }
}

impl Outside for Here {
    fn listen(&mut self, cx: &mut Cx<Msg>) {
        let profile = self.profile.clone();
        cx.listen(|sender| async move {
            if let Err(error) = follow_profile(&sender, &profile).await {
                tracing::warn!("nothing is known about the profile: {error}");
            }
        });
    }

    fn is_there(&self) -> bool {
        self.cups.is_there()
    }

    fn follow(&mut self, again: bool, cx: &mut Cx<Msg>) {
        if self.follows.swap(true, Ordering::Relaxed) {
            if again {
                self.again.notify_one();
            }
            return;
        }
        let (cups, follows) = (self.cups.clone(), self.follows.clone());
        let again = self.again.clone();
        cx.listen(|sender| async move {
            let trouble = look_at_changes(&cups, &again, &sender).await;
            follows.store(false, Ordering::Relaxed);
            sender.send(Msg::Look(Err(trouble)));
        });
    }

    fn act(&mut self, act: Act, provisional: bool, cx: &mut Cx<Msg>) {
        let cups = self.cups.clone();
        if provisional
            || !matches!(
                act,
                Act::Describe { .. } | Act::MakeDefault(_) | Act::Remove(_)
            )
        {
            return cx.spawn(async move { Msg::Did(cups.act(&act).await) });
        }
        // Keep the destination of this click. A checkout during the CUPS
        // request invalidates the token instead of redirecting the edit.
        let snapshot = self
            .profile
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        let changes = self.changes.clone();
        cx.spawn(async move {
            let _turn = changes.lock().await;
            let result = cups.act(&act).await;
            if result.is_ok()
                && let Some(snapshot) = snapshot
            {
                let before = serde_json::from_value(snapshot.value.clone()).unwrap_or_default();
                if let Some(after) = changed(&cups, &act, &before).await
                    && let Err(error) = snapshot.apply(&before, &after).await
                {
                    tracing::warn!("Printer settings could not be saved: {error}");
                }
            }
            Msg::Did(result)
        });
    }

    fn find(&mut self, turn: u64, cx: &mut Cx<Msg>) {
        let cups = self.cups.clone();
        cx.listen(|sender| async move {
            let tell = |list| {
                sender.send(Msg::Found {
                    turn,
                    list,
                    over: false,
                })
            };
            match cups.find(LOOKS, tell).await {
                Ok(list) => sender.send(Msg::Found {
                    turn,
                    list,
                    over: true,
                }),
                Err(trouble) => sender.send(Msg::NotFound { turn, trouble }),
            }
        });
    }

    fn add(&mut self, turn: u64, address: String, name: String, place: String, cx: &mut Cx<Msg>) {
        let cups = self.cups.clone();
        cx.spawn(async move { Msg::Added(turn, cups.add(&address, &name, &place).await) });
    }

    fn add_with_driver(
        &mut self,
        turn: u64,
        address: String,
        name: String,
        place: String,
        description: String,
        cx: &mut Cx<Msg>,
    ) {
        let cups = self.cups.clone();
        cx.spawn(async move {
            let added = cups.add_with_driver(&address, &name, &place, &description);
            Msg::AddedWithDriver(turn, added.await)
        });
    }

    fn bring(&mut self, turn: u64, driver: Driver, agreed: Vec<String>, cx: &mut Cx<Msg>) {
        // What was stopped before stays stopped.
        self.running = Running::default();
        let (cups, running) = (self.cups.clone(), self.running.clone());
        cx.listen(|sender| async move {
            let end = bring::bring(&cups, driver, &agreed, &running, turn, &sender).await;
            sender.send(Msg::Brought(turn, end));
        });
    }

    fn stop(&mut self, driver: Option<Driver>, cx: &mut Cx<Msg>) {
        let running = self.running.clone();
        cx.spawn(async move { Msg::GaveBack(bring::stop(driver, &running).await) });
    }

    fn give_back(&mut self, driver: Driver, cx: &mut Cx<Msg>) {
        cx.spawn(async move { Msg::GaveBack(bring::give_back(driver).await) });
    }

    fn say(&mut self, title: String, text: String, address: String, cx: &mut Cx<Msg>) {
        cx.spawn(async move {
            if let Err(error) = bring::say(&title, &text, &address).await {
                tracing::warn!("nobody hears that a printer is ready: {error}");
            }
            Msg::Said
        });
    }

    fn turn_on(&mut self, cx: &mut Cx<Msg>) {
        cx.spawn(async {
            let change = Change::Set {
                key: SETTING.into(),
                value: true.into(),
                computers: Computers::All,
            };
            let work = async {
                let changes = serde_json::to_string(&[change]).unwrap_or_default();
                let bus = Connection::session().await?;
                let profile = ProfileProxy::new(&bus).await?;
                profile.apply(&changes).await?;
                // As with an app: it is made ready, and the owner activates it. Your changes says how that goes.
                if let Err(error) = profile.build().await {
                    tracing::info!("nothing is built yet: {error}");
                }
                Ok(())
            };
            Msg::TurnedOn(match tokio::time::timeout(SOON, work).await {
                Ok(Ok(_)) => Ok(()),
                Ok(Err(zbus::Error::MethodError(_, Some(why), _))) => Err(why),
                Ok(Err(error)) => {
                    tracing::warn!("printing can't be turned on: {error}");
                    Err("Doma's profile service isn't running. It starts again by itself.".into())
                }
                Err(_) => {
                    Err("Doma's profile service doesn't answer. Try it again in a moment.".into())
                }
            })
        });
    }

    fn open(&mut self, app: &str, what: Vec<String>, cx: &mut Cx<Msg>) {
        let app = app.to_owned();
        cx.spawn(async move {
            let opened = async {
                let bus = Connection::session().await?;
                let what: Vec<&str> = what.iter().map(String::as_str).collect();
                SessionProxy::new(&bus).await?.open(&app, &what, "").await
            };
            let opened = tokio::time::timeout(SOON, opened).await;
            if !matches!(opened, Ok(Ok(_))) {
                tracing::warn!("{app} can't be opened: {opened:?}");
            }
            Msg::Opened(matches!(opened, Ok(Ok(_))))
        });
    }
}

/// Looks now, whenever CUPS says that something is different, and when somebody wants it. Returns why it can't any more.
async fn look_at_changes(cups: &Cups, again: &Notify, sender: &Sender<Msg>) -> Trouble {
    let mut changes = match Changes::of(cups).await {
        Ok(changes) => changes,
        Err(trouble) => return trouble,
    };
    let mut last = None;
    loop {
        let look = Some(cups.look().await);
        let is_new = look != last;
        if is_new && let Some(look) = look.clone() {
            sender.send(Msg::Look(look));
        }
        last = look;
        tokio::select! {
            goes_on = changes.next(is_new) => if !goes_on { return Trouble::Gone },
            // The window has nothing to show, so it wants to hear it even if it is the same.
            () = again.notified() => last = None,
        }
    }
}

/// Only a queue the owner just edited, never the entire live CUPS list.
async fn changed(cups: &Cups, act: &Act, before: &PrinterQueues) -> Option<PrinterQueues> {
    let mut after = before.clone();
    match act {
        Act::Remove(id) => {
            after.queues.remove(id);
            if after.default.as_ref() == Some(id) {
                after.default = None;
            }
        }
        Act::Describe { id, .. } | Act::MakeDefault(id) => {
            let queue = cups.look().await.ok()?.printer(id)?.configuration()?;
            after.queues.insert(id.clone(), queue);
            if matches!(act, Act::MakeDefault(_)) {
                after.default = Some(id.clone());
            }
        }
        _ => return None,
    }
    (after != *before).then_some(after)
}

async fn follow_profile(
    sender: &Sender<Msg>,
    target: &Mutex<Option<Snapshot>>,
) -> zbus::Result<()> {
    let bus = Connection::session().await?;
    let profile = ProfileProxy::new(&bus).await?;
    let mut section = Section::subscribe(&bus, "printers").await?;
    // Listening comes first, or a change in between would be missed.
    let mut status = profile.receive_status_changed().await?;
    let mut jobs = profile.receive_job_changed().await?;
    loop {
        let snapshot = section.read().await.ok();
        *target.lock().unwrap_or_else(PoisonError::into_inner) = snapshot;
        let known = async {
            let setup: Setup = serde_json::from_str(&profile.setup().await.ok()?).ok()?;
            let status: Status = serde_json::from_str(&profile.status().await.ok()?).ok()?;
            let drivers = setup.printing.drivers.iter();
            Some(Known {
                on: setup.services.get("printing").copied().unwrap_or(false),
                uncommitted: status.uncommitted.len(),
                drivers: drivers.filter_map(|name| Driver::named(name)).collect(),
                waits: bring::waits(&status),
            })
        };
        sender.send(Msg::Known(known.await));
        loop {
            tokio::select! {
                Some(_) = status.next() => break,
                result = section.changed() => {
                    result?;
                    break;
                }
                Some(job) = jobs.next() => {
                    // The print service is there once the new version runs. Its progress doesn't matter here.
                    let job = job.args().ok().and_then(|args| {
                        serde_json::from_str::<doma_bus::types::Job>(&args.job).ok()
                    });
                    if job.is_some_and(|job| job.state != JobState::Running) {
                        break;
                    }
                }
                else => return Ok(()),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use doma_printing::fake::{FakeCups, World};

    #[tokio::test]
    async fn printer_actions_only_remember_the_selected_queue_and_default() {
        let folder = tempfile::tempdir().unwrap();
        let cups = Cups::at(folder.path().join("cups.sock"));
        let _server = FakeCups::serve(cups.socket(), World::studio()).unwrap();
        let id = "Canon_TS5300".to_owned();
        let prior = PrinterQueues::default();
        let act = Act::Describe {
            id: id.clone(),
            name: "New name".into(),
            place: "Attic".into(),
        };
        cups.act(&act).await.unwrap();
        let saved = changed(&cups, &act, &prior).await.unwrap();
        assert_eq!(saved.queues.len(), 1);
        assert_eq!(saved.queues[&id].place, "Attic");
        assert_eq!(saved.queues[&id].name, "New name");
        assert!(saved.default.is_none());
        assert!(changed(&cups, &Act::Cancel(2), &saved).await.is_none());
        let act = Act::MakeDefault(id.clone());
        cups.act(&act).await.unwrap();
        let saved = changed(&cups, &act, &saved).await.unwrap();
        assert_eq!(saved.default, Some(id.clone()));
        let act = Act::Remove(id);
        cups.act(&act).await.unwrap();
        assert_eq!(changed(&cups, &act, &saved).await, Some(prior));
    }
}
