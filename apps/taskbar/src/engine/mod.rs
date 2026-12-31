//! Everything outside the taskbar: listens to it, and does what the [`model`](crate::model) asks for.
//!
//! Each program on the other side has a task of its own, so one that is late or gone holds up nothing else. Every order gets
//! exactly one answer, at the latest when its deadline has passed. Between two events, nothing here wakes up.

pub mod builds;
mod clock;
pub mod desktop;
pub mod printing;
pub mod received;
pub mod refused;
mod services;
mod system;

pub use clock::fixed as fixed_clock;
pub use services::PATIENCE;
pub use system::System;

use crate::installed::{AsOf, Places};
use crate::model::apps::Catalog;
use crate::model::tray::Wish;
use crate::model::{How, News, Order, Refusal, Reply, Sent, Ticket};
use crate::program::{self, Finder};
use crate::sni;
use doma_platform::region::RegionState;
use doma_profile::{Change, Computers};
use std::os::fd::AsRawFd;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::Interest;
use tokio::io::unix::AsyncFd;
use tokio::sync::{Notify, OnceCell, mpsc, oneshot, watch};
use zbus::Connection;

/// How long the taskbar needs to say that the computer goes down.
const SHOWN_WITHIN: Duration = Duration::from_millis(150);

/// Takes the news to where the model is. Called from many tasks, and never waits.
pub type Tell = Arc<dyn Fn(News) + Send + Sync>;

/// What the engine works with.
pub struct Setup {
    /// The session bus. `None` if there is none, which leaves the taskbar with its windows and its clock.
    pub session_bus: Option<Connection>,
    /// May take its time. `None` if there is no system to ask, which leaves the tray empty.
    pub system: Pin<Box<dyn Future<Output = Option<System>> + Send>>,
    pub places: Places,
    /// The tray icons that were there when the taskbar ended last.
    pub items: Vec<String>,
    /// The clock stands still at this time, on a virtual screen.
    pub clock: Option<jiff::ZonedDateTime>,
    /// How long the profile service may take until the taskbar says that nothing is known. Usually [`PATIENCE`].
    pub patience: Duration,
}

/// Starts to listen and works until the last sender of orders is gone.
pub async fn run(setup: Setup, mut orders: mpsc::UnboundedReceiver<Sent>, tell: Tell) {
    let Setup {
        session_bus,
        system,
        places,
        items,
        clock,
        patience,
    } = setup;
    let places = Arc::new(places);
    let (to_items, requests) = mpsc::unbounded_channel();
    let known = Arc::new(OnceCell::new());

    // They end together with this function.
    let mut tasks = tokio::task::JoinSet::new();
    let (tell_region, region) = watch::channel(RegionState::default());
    tasks.spawn(clock::follow(clock, region, tell.clone()));
    tasks.spawn({
        let (known, tell) = (known.clone(), tell.clone());
        async move {
            let Some(system) = system.await else { return };
            let mut region = system.region.state();
            let mut parts = tokio::task::JoinSet::new();
            system.follow(&mut parts, &tell);
            let _ = known.set(system);
            loop {
                tell_region.send_replace(region.borrow_and_update().clone());
                if region.changed().await.is_err() {
                    break;
                }
            }
            parts.join_all().await;
        }
    });
    // Rings with each status of the profile service.
    let status = Arc::new(Notify::new());
    if let Some(bus) = &session_bus {
        let (rings, tell_profile) = (status.clone(), tell.clone());
        let tell_profile = Arc::new(move |news| {
            let is_status = matches!(news, News::Status(_));
            tell_profile(news);
            if is_status {
                rings.notify_one();
            }
        });
        tasks.spawn(services::follow_profile(
            bus.clone(),
            tell_profile,
            patience,
        ));
        tasks.spawn(services::follow_missed(bus.clone(), tell.clone()));
        tasks.spawn(services::follow_sharing(bus.clone(), tell.clone()));
        tasks.spawn(services::be_called(bus.clone(), tell.clone()));
        tasks.spawn(services::say_version(bus.clone(), tell.clone()));
        let (bus, places, tell) = (bus.clone(), places.clone(), tell.clone());
        tasks.spawn(async move {
            let shown = move |items| tell(News::Items(items));
            if let Err(e) = sni::run(bus, places, items, requests, shown).await {
                tracing::warn!("the icons of other apps can't be shown: {e}");
            }
        });
    }
    let look_for_printers = Arc::new(tokio::sync::Notify::new());
    tasks.spawn(printing::follow(
        session_bus.clone(),
        look_for_printers.clone(),
        tell.clone(),
    ));
    let hands = Arc::new(Hands {
        session_bus,
        system: known,
        places,
        to_items,
        look_for_printers,
        catalog: tokio::sync::Mutex::default(),
        tell: tell.clone(),
    });
    hands.read_apps(Read::Anyway).await;

    loop {
        let hands = hands.clone();
        tokio::select! {
            sent = orders.recv() => {
                let Some(sent) = sent else { break };
                tasks.spawn(async move { hands.answer(sent).await });
            }
            // Another set of apps can count without any job, such as after an Undo.
            () = status.notified() => {
                tasks.spawn(async move { hands.read_apps(Read::IfMoved).await });
            }
        }
        // Finished ones would add up.
        while tasks.try_join_next().is_some() {}
    }
}

/// Does what is asked.
struct Hands {
    session_bus: Option<Connection>,
    system: Arc<OnceCell<System>>,
    places: Arc<Places>,
    to_items: mpsc::UnboundedSender<sni::Request>,
    /// Printing may have been turned on.
    look_for_printers: Arc<tokio::sync::Notify>,
    /// What was told last, and what the disk said then. Held by whoever reads.
    catalog: tokio::sync::Mutex<(AsOf, Option<Catalog>)>,
    tell: Tell,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Read {
    Anyway,
    /// Only if the folders with the apps are others by now, or have changed.
    IfMoved,
}

fn deadline(order: &Order) -> Duration {
    Duration::from_secs(match order {
        // Nobody wants to wait long for a question about waiting.
        Order::AtRisk => 5,
        Order::Open { .. } | Order::Leave { .. } | Order::KeepVersion => 30,
        // Joining a network and pairing have deadlines of their own, and those are shorter.
        Order::System(Wish::Join(_) | Wish::Device { .. } | Wish::Tailscale(_)) => 120,
        _ => 15,
    })
}

impl Hands {
    async fn answer(self: Arc<Self>, Sent { ticket, order }: Sent) {
        let time = deadline(&order);
        let result = tokio::time::timeout(time, self.act(order)).await;
        let result = result.unwrap_or_else(|_| {
            Err(refusal(format!(
                "There was no answer after {} seconds.",
                time.as_secs()
            )))
        });
        if let Err(refusal) = &result {
            tracing::info!("order {ticket} wasn't done: {}", refusal.text);
        }
        self.finish(ticket, result);
    }

    fn tell(&self, news: News) {
        (self.tell)(news);
    }

    fn finish(&self, ticket: Ticket, result: Result<Reply, Refusal>) {
        self.tell(News::Answer(ticket, result));
    }

    fn bus(&self) -> Result<&Connection, Refusal> {
        self.session_bus
            .as_ref()
            .ok_or_else(|| refusal("There is no session bus, so other programs can't be asked."))
    }

    fn system(&self) -> Result<&System, Refusal> {
        self.system
            .get()
            .ok_or_else(|| refusal("The computer isn't ready for this yet."))
    }

    async fn act(&self, order: Order) -> Result<Reply, Refusal> {
        let done = |()| Reply::Done;
        match order {
            // See `desktop::line`: the window has the connection to the compositor.
            Order::Window(..)
            | Order::WindowMenu { .. }
            | Order::Layout(_)
            | Order::ToggleDesktop
            | Order::Project(..)
            | Order::KeepDisplays
            | Order::DropDisplays
            | Order::Copy(_) => Err(refusal("The compositor isn't there.")),
            Order::Open { app, files } => services::open(self.bus()?, &app, &files).await.map(done),
            Order::Ssh(target) => {
                let (app, words) = doma_platform::tailscale::ssh(&target);
                let opened = services::open(self.bus()?, app, &words).await;
                opened
                    .map(done)
                    .map_err(|_| refusal("If there is none on this computer, Software has some."))
            }
            Order::Lock => services::lock(self.bus()?).await.map(done),
            Order::Sleep => services::leave(self.bus()?, "sleep").await.map(done),
            Order::Warn { ups, title, text } => {
                let id = services::warn(self.bus()?, ups, &title, &text).await?;
                Ok(Reply::Warned(id))
            }
            Order::TakeBack(id) => services::take_back(self.bus()?, id).await.map(done),
            Order::ShowProgram { app, process } => {
                let finder = Finder::new((*self.places).clone());
                let look = tokio::task::spawn_blocking(move || finder.look(&app, process));
                let look = look
                    .await
                    .map_err(|_| refusal("Nobody knows where it is."))?;
                let path = look.path.map_err(|why| refusal(why.to_string()))?;
                let shown = program::show(self.bus()?, &path).await;
                shown
                    .map(done)
                    .map_err(|_| refusal("Explorer doesn't answer."))
            }
            Order::End(pid) => services::end(self.bus()?, pid).await.map(done),
            Order::AtRisk => services::at_risk(self.bus()?).await.map(Reply::AtRisk),
            Order::Keep(folders) => {
                let keep = |folder| Change::Keep {
                    folder,
                    computers: Computers::All,
                };
                let changes: Vec<Change> = folders.into_iter().map(keep).collect();
                services::apply(self.bus()?, &changes).await.map(done)
            }
            Order::LetGo(paths) => services::let_go(self.bus()?, &paths).await.map(done),
            Order::Leave { how, anyway } => {
                let word = match (how, anyway) {
                    (How::Restart, false) => "restart",
                    (How::Restart, true) => "restart-anyway",
                    (How::ShutDown, false) => "shut-down",
                    (How::ShutDown, true) => "shut-down-anyway",
                    (How::SignOut, false) => "sign-out",
                    (How::SignOut, true) => "sign-out-anyway",
                };
                // From then on, the display keeps the picture that it has, and that should be the one that says so.
                tokio::time::sleep(SHOWN_WITHIN).await;
                services::leave(self.bus()?, word).await.map(done)
            }
            Order::Apply(changes) => services::apply(self.bus()?, &changes).await.map(done),
            Order::KeepVersion => services::keep_version(self.bus()?).await.map(done),
            Order::System(Wish::Print(act)) => printing::act(&act).await.map(done),
            Order::System(wish) => self.system()?.make(wish).await.map(done),
            Order::LookForNetworks => self.system()?.look().await.map(done),
            Order::ReadApps => {
                self.look_for_printers.notify_one();
                self.read_apps(Read::Anyway).await;
                Ok(Reply::Done)
            }
            Order::Item(key, what) => {
                let (answer, result) = oneshot::channel();
                let request = sni::Request { key, what, answer };
                let quit = |_| refusal("The app has quit.");
                self.to_items
                    .send(request)
                    .map_err(|_| refusal("The app has quit."))?;
                result.await.map_err(quit)?.map(done).map_err(refusal)
            }
            Order::AnswerMissed(id, key) => services::answer_missed(self.bus()?, id, &key)
                .await
                .map(done),
            Order::ForgetMissed(ids) => services::forget_missed(self.bus()?, &ids).await.map(done),
            Order::MarkRead(ids) => services::mark_read(self.bus()?, &ids).await.map(done),
            Order::StopSharing(id) => services::stop_sharing(self.bus()?, &id).await.map(done),
            Order::Tell { title, text } => {
                services::notify(self.bus()?, &title, &text).await.map(done)
            }
        }
    }

    /// Looks which apps are installed, and says so if that is different from the last time.
    async fn read_apps(&self, when: Read) {
        let mut known = self.catalog.lock().await;
        let (places, before) = (self.places.clone(), known.0.clone());
        let read = tokio::task::spawn_blocking(move || {
            // First, or a change while it reads would be missed.
            let now = places.as_of();
            let reads = when == Read::Anyway || now != before;
            reads.then(|| (now, places.read(), places.recent()))
        });
        let Ok(Some((now, catalog, recent))) = read.await else {
            return;
        };
        self.tell(News::Recent(recent));
        let is_new = known.1.as_ref() != Some(&catalog);
        *known = (now, Some(catalog.clone()));
        if is_new {
            self.tell(News::Apps(catalog));
        }
    }
}

fn refusal(text: impl Into<String>) -> Refusal {
    Refusal {
        busy: false,
        text: text.into(),
    }
}

/// Something that wakes a task when it is readable.
fn readable<T: AsRawFd>(inner: T) -> std::io::Result<AsyncFd<T>> {
    // SAFETY: both users, a timer and a socket, own their descriptor. It is the same one for as long as they exist, and they
    // move into the `AsyncFd`, which lets go of it before it drops them.
    let registered = unsafe { AsyncFd::register_with_interest(inner, Interest::READABLE) };
    registered.map_err(std::io::Error::from)
}
