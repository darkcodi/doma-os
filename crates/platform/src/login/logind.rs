//! The session through logind.

use super::{Before, Event, Events, Held, Hold, Leave, Login, LoginState, words};
use crate::client::{Client, PATIENCE, shows};
use crate::follow::{Following, Listener, Plan, Source};
use crate::mirror::Mirror;
use crate::{Error, Result};
use std::time::Duration;
use tokio::sync::{broadcast, watch};
use zbus::message::Message;
use zbus::{Connection, OwnedObjectPath};

const SERVICE: &str = "org.freedesktop.login1";
const ROOT: &str = "/org/freedesktop/login1";
pub(crate) const MANAGER: &str = "org.freedesktop.login1.Manager";
pub(crate) const SESSION: &str = "org.freedesktop.login1.Session";

/// `SD_LOGIND_SKIP_INHIBITORS`
const SKIP_INHIBITORS: u64 = 1 << 4;

/// logind, on the system bus.
#[derive(Debug)]
pub struct Logind {
    client: Client,
    state: watch::Receiver<LoginState>,
    events: broadcast::Sender<Event>,
    session: Option<String>,
    _following: Following,
}

pub(crate) fn client(system_bus: &Connection, patience: Duration) -> Client {
    Client {
        connection: system_bus.clone(),
        service: SERVICE,
        name: "logind",
        what: "The session",
        patience,
    }
}

/// Where the session is on the bus. `id` is `XDG_SESSION_ID`. Without it, logind takes the session of this program, or the
/// one on screen if this program runs in the background.
pub(crate) async fn session(client: &Client, id: Option<&str>) -> Option<String> {
    let id = id.unwrap_or("auto");
    let path: std::result::Result<OwnedObjectPath, _> =
        client.call(ROOT, MANAGER, "GetSession", &id).await;
    match path {
        Ok(path) => Some(path.to_string()),
        Err(fault) => {
            tracing::warn!("logind doesn't know the session {id}: {}", fault.text);
            None
        }
    }
}

impl Logind {
    /// Returns once the state is known. `session` is `XDG_SESSION_ID`, if there is one.
    pub async fn start(system_bus: &Connection, session: Option<&str>) -> Logind {
        Logind::with_patience(system_bus, session, PATIENCE).await
    }

    /// As [`start`](Logind::start), with another deadline for answers.
    pub async fn with_patience(
        system_bus: &Connection,
        id: Option<&str>,
        patience: Duration,
    ) -> Logind {
        let client = client(system_bus, patience);
        let session = session(&client, id).await;
        let (tell, state) = watch::channel(LoginState::default());
        // Few enough that nobody misses one, even if a program is busy for a while.
        let (events, _) = broadcast::channel(64);
        let mut objects = vec![(ROOT.to_owned(), MANAGER)];
        objects.extend(session.clone().map(|session| (session, SESSION)));
        let plan = Plan {
            service: SERVICE,
            source: Source::Objects(objects),
            interfaces: &[MANAGER, SESSION],
            on_demand: false,
            details: None,
        };
        let news = News {
            state: tell,
            events: events.clone(),
            session: session.clone(),
        };
        let following = Following::start(system_bus, plan, news);
        following.known(patience).await;
        Logind {
            client,
            state,
            events,
            session,
            _following: following,
        }
    }
}

struct News {
    state: watch::Sender<LoginState>,
    events: broadcast::Sender<Event>,
    session: Option<String>,
}

impl Listener for News {
    fn update(&mut self, mirror: Option<&Mirror>) {
        let now = match (mirror, &self.session) {
            (Some(mirror), Some(session)) => {
                let session = mirror.object(session);
                LoginState {
                    available: session.has(SESSION),
                    active: session.flag(SESSION, "Active"),
                    locked: session.flag(SESSION, "LockedHint"),
                    idle: session.flag(SESSION, "IdleHint"),
                    lid_closed: mirror.object(ROOT).flag(MANAGER, "LidClosed"),
                }
            }
            _ => LoginState::default(),
        };
        self.state.send_if_modified(|state| {
            let changed = *state != now;
            *state = now;
            changed
        });
    }

    fn signal(&mut self, message: &Message) {
        let header = message.header();
        let begins = || message.body().deserialize::<bool>();
        let event = match header.member().map(|member| member.as_str()) {
            Some("Lock") => Event::Lock,
            Some("Unlock") => Event::Unlock,
            Some("PrepareForSleep") => match begins() {
                Ok(true) => Event::SleepComing,
                Ok(false) => Event::Woke,
                Err(_) => return,
            },
            Some("PrepareForShutdown") if begins() == Ok(true) => Event::ShuttingDown,
            _ => return,
        };
        // An error means that nobody listens.
        let _ = self.events.send(event);
    }
}

impl Logind {
    async fn tell(&self, method: &str, value: bool, doing: &str) -> Result<()> {
        let session = self.session.as_deref().ok_or_else(words::missing)?;
        self.client
            .ask(session, SESSION, method, &value, doing)
            .await
    }

    async fn shows(&self, what: impl Fn(&LoginState) -> bool) {
        shows(&self.state, self.client.patience, |state| {
            what(state) || !state.available
        })
        .await;
    }
}

#[async_trait::async_trait]
impl Login for Logind {
    fn state(&self) -> watch::Receiver<LoginState> {
        self.state.clone()
    }

    fn events(&self) -> Events {
        Events(self.events.subscribe())
    }

    async fn hold(&self, before: Before, why: &str) -> Result<Hold> {
        let what = match before {
            Before::Sleep => "sleep",
            Before::ShutDown => "shutdown",
        };
        let descriptor: zbus::OwnedFd = self
            .client
            .ask(
                ROOT,
                MANAGER,
                "Inhibit",
                &(what, "Doma", why, "delay"),
                "make the computer wait",
            )
            .await?;
        Ok(Hold {
            _held: Held::Descriptor(descriptor.into()),
        })
    }

    async fn may(&self, leave: Leave) -> Result<()> {
        let (method, what) = match leave {
            Leave::Sleep => ("CanSuspend", "sleep"),
            Leave::Restart => ("CanReboot", "shutdown"),
            Leave::ShutDown => ("CanPowerOff", "shutdown"),
        };
        type Inhibitors = Vec<(String, String, String, String, u32, u32)>;
        let inhibitors: Inhibitors = self
            .client
            .ask(ROOT, MANAGER, "ListInhibitors", &(), leave.verb())
            .await?;
        let blocks = |whats: &str, mode: &str| {
            mode.starts_with("block") && whats.split(':').any(|each| each == what)
        };
        if let Some((_, who, why, ..)) = inhibitors
            .iter()
            .find(|(whats, _, _, mode, ..)| blocks(whats, mode))
        {
            return Err(words::in_the_way(who, why));
        }
        let able: String = self
            .client
            .ask(ROOT, MANAGER, method, &(), leave.verb())
            .await?;
        match able.as_str() {
            "na" => Err(words::cannot(leave)),
            "no" | "challenge" => Err(Error::Denied(format!(
                "Your account isn't allowed to {} this computer.",
                leave.verb()
            ))),
            // `yes`, and what newer versions say about programs that ask to wait. Those have been asked above.
            _ => Ok(()),
        }
    }

    async fn leave(&self, leave: Leave, anyway: bool) -> Result<()> {
        if !anyway {
            self.may(leave).await?;
        }
        let method = match leave {
            Leave::Sleep => "SuspendWithFlags",
            Leave::Restart => "RebootWithFlags",
            Leave::ShutDown => "PowerOffWithFlags",
        };
        let flags = match anyway {
            true => SKIP_INHIBITORS,
            false => 0,
        };
        self.client
            .ask(ROOT, MANAGER, method, &flags, leave.verb())
            .await
    }

    async fn set_locked(&self, locked: bool) -> Result<()> {
        self.tell("SetLockedHint", locked, "say that the screen is locked")
            .await?;
        self.shows(|state| state.locked == locked).await;
        Ok(())
    }

    async fn set_idle(&self, idle: bool) -> Result<()> {
        self.tell("SetIdleHint", idle, "say that nobody is here")
            .await?;
        self.shows(|state| state.idle == idle).await;
        Ok(())
    }
}
