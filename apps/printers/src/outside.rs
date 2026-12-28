//! What is outside of the windows: the print service, the profile that says whether printing is on, and other apps.
//!
//! Between two changes, nothing happens. CUPS says on the system bus when something is printed or goes wrong, and the profile
//! service when a setting is different. Only **Add Printer** looks again and again, while its list shows.

use crate::app::Msg;
use crate::bring::{self, Running, Waiting};
use doma_bus::types::{JobState, Status};
use doma_bus::{ProfileProxy, SessionProxy};
use doma_printing::drivers::Driver;
use doma_printing::{Act, Changes, Cups, Trouble};
use doma_profile::{Change, Computers, Setup};
use doma_toolkit::{Cx, Sender};
use futures_util::StreamExt;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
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
    /// Ends in [`Msg::Did`].
    fn act(&mut self, act: Act, cx: &mut Cx<Msg>);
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
        cx.listen(|sender| async move {
            if let Err(error) = follow_profile(&sender).await {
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

    fn act(&mut self, act: Act, cx: &mut Cx<Msg>) {
        let cups = self.cups.clone();
        cx.spawn(async move { Msg::Did(cups.act(&act).await) });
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

async fn follow_profile(sender: &Sender<Msg>) -> zbus::Result<()> {
    let bus = Connection::session().await?;
    let profile = ProfileProxy::new(&bus).await?;
    // Listening comes first, or a change in between would be missed.
    let mut status = profile.receive_status_changed().await?;
    let mut changed = profile.receive_changed().await?;
    let mut jobs = profile.receive_job_changed().await?;
    loop {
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
                Some(_) = changed.next() => break,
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
