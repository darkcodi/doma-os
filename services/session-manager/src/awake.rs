//! What keeps the computer awake besides windows. Those that say so themselves, over Wayland, are known to the compositor
//! (`thirdparty/idle.rs`).
//!
//! | Who | How it says so | What waits |
//! | --- | --- | --- |
//! | Firefox and Chromium with a video, VLC, games | `org.freedesktop.ScreenSaver` on the session bus | Everything |
//! | Chromium with music or a download, Explorer with a long copy, the installer | `org.freedesktop.PowerManagement` on the session bus | Sleep |
//! | Apps in a sandbox | The portal, which passes it on to one of those two (`services/portal`) | As they wish |
//! | `systemd-inhibit`, and services of the system | logind, `sleep` or `idle`, if it is a `block` | Sleep |
//! | Whatever plays | PipeWire, asked when it is time to sleep and not before | Sleep |
//!
//! **A program that ends holds nothing back any more,** whether it said so or not. And nothing here reaches a session that is
//! covered already: the compositor doesn't open or postpone a lock for anybody.

use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use std::sync::{Arc, Mutex, MutexGuard};
use zbus::message::Header;
use zbus::names::WellKnownName;
use zbus::{Connection, fdo};

/// What has to wait.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum What {
    /// The picture, the password, the displays and sleep.
    Everything,
    /// The computer doesn't sleep. The rest happens.
    Sleep,
}

/// One program that asked.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Asked {
    pub cookie: u32,
    /// Its name on the bus.
    pub who: String,
    pub what: What,
    pub app: String,
    pub why: String,
}

/// More of them can only be a mistake or a trick, and each one costs a little memory.
const MOST: usize = 1000;
/// Of what an app says about itself.
const LONGEST: usize = 200;

/// Everybody who asked on the session bus. Copies are the same list.
#[derive(Clone)]
pub struct Askers {
    list: Arc<Mutex<List>>,
    changed: Arc<dyn Fn() + Send + Sync>,
}

#[derive(Default)]
struct List {
    all: Vec<Asked>,
    last: u32,
}

impl Askers {
    /// `before`: those that the session manager before this one knew. `changed` is called whenever the list is different.
    pub fn new(before: Vec<Asked>, changed: impl Fn() + Send + Sync + 'static) -> Askers {
        let last = before.iter().map(|asked| asked.cookie).max().unwrap_or(0);
        Askers {
            list: Arc::new(Mutex::new(List { all: before, last })),
            changed: Arc::new(changed),
        }
    }

    fn list(&self) -> MutexGuard<'_, List> {
        self.list.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn all(&self) -> Vec<Asked> {
        self.list().all.clone()
    }

    pub fn wants(&self, what: What) -> bool {
        self.list().all.iter().any(|asked| asked.what == what)
    }

    fn add(&self, who: String, what: What, app: &str, why: &str) -> fdo::Result<u32> {
        let short = |text: &str| text.chars().take(LONGEST).collect::<String>();
        let mut list = self.list();
        if list.all.len() >= MOST {
            return Err(fdo::Error::LimitsExceeded("Too many ask for that.".into()));
        }
        // Never 0, which apps take for a no, and never one that somebody still has.
        let taken =
            |cookie: u32| cookie == 0 || list.all.iter().any(|asked| asked.cookie == cookie);
        let mut cookie = list.last.wrapping_add(1);
        while taken(cookie) {
            cookie = cookie.wrapping_add(1);
        }
        let asked = Asked {
            cookie,
            who,
            what,
            app: short(app),
            why: short(why),
        };
        tracing::info!(
            "{} keeps the computer awake ({what:?}): {}",
            asked.app,
            asked.why
        );
        list.last = cookie;
        list.all.push(asked);
        drop(list);
        (self.changed)();
        Ok(cookie)
    }

    /// `cookie`: only this one of theirs.
    fn remove(&self, who: &str, cookie: Option<u32>) {
        let mut list = self.list();
        let before = list.all.len();
        list.all.retain(|asked| {
            asked.who != who || cookie.is_some_and(|cookie| cookie != asked.cookie)
        });
        let changed = list.all.len() != before;
        drop(list);
        if changed {
            (self.changed)();
        }
    }

    /// Forgets a program once it is gone from the bus.
    async fn follow(self, bus: Connection, who: String) {
        let gone = async {
            let dbus = fdo::DBusProxy::new(&bus).await?;
            let mut changes = dbus
                .receive_name_owner_changed_with_args(&[(0, who.as_str())])
                .await?;
            // It may have gone before anybody listened.
            while dbus.name_has_owner(who.as_str().try_into()?).await? {
                if changes.next().await.is_none() {
                    break;
                }
            }
            zbus::Result::Ok(())
        };
        if let Err(e) = gone.await {
            tracing::debug!("nobody knows when {who} ends: {e}");
        }
        self.remove(&who, None);
    }

    async fn ask(
        &self,
        what: What,
        app: &str,
        why: &str,
        bus: &Connection,
        header: &Header<'_>,
    ) -> fdo::Result<u32> {
        let who = header
            .sender()
            .ok_or_else(|| fdo::Error::AccessDenied("Nobody asked.".into()))?
            .to_string();
        let is_known = self.list().all.iter().any(|asked| asked.who == who);
        let cookie = self.add(who.clone(), what, app, why)?;
        if !is_known {
            tokio::spawn(self.clone().follow(bus.clone(), who));
        }
        Ok(cookie)
    }

    /// Only whoever asked can take it back.
    fn take_back(&self, cookie: u32, header: &Header<'_>) {
        if let Some(who) = header.sender() {
            self.remove(who, Some(cookie));
        }
    }
}

struct ScreenSaver(Askers);

#[zbus::interface(name = "org.freedesktop.ScreenSaver")]
impl ScreenSaver {
    #[zbus(out_args("cookie"))]
    async fn inhibit(
        &self,
        application_name: &str,
        reason_for_inhibit: &str,
        #[zbus(connection)] bus: &Connection,
        #[zbus(header)] header: Header<'_>,
    ) -> fdo::Result<u32> {
        let (app, why) = (application_name, reason_for_inhibit);
        self.0.ask(What::Everything, app, why, bus, &header).await
    }

    fn un_inhibit(&self, cookie: u32, #[zbus(header)] header: Header<'_>) {
        self.0.take_back(cookie, &header);
    }
}

struct PowerManagement(Askers);

#[zbus::interface(name = "org.freedesktop.PowerManagement.Inhibit")]
impl PowerManagement {
    #[zbus(out_args("cookie"))]
    async fn inhibit(
        &self,
        application: &str,
        reason: &str,
        #[zbus(connection)] bus: &Connection,
        #[zbus(header)] header: Header<'_>,
    ) -> fdo::Result<u32> {
        self.0
            .ask(What::Sleep, application, reason, bus, &header)
            .await
    }

    fn un_inhibit(&self, cookie: u32, #[zbus(header)] header: Header<'_>) {
        self.0.take_back(cookie, &header);
    }

    #[zbus(out_args("has_inhibit"))]
    fn has_inhibit(&self) -> bool {
        !self.0.list().all.is_empty()
    }
}

/// Offers both on the session bus. Apps look for the names before they ask.
pub async fn serve(bus: &Connection, askers: &Askers) -> zbus::Result<()> {
    let server = bus.object_server();
    // Firefox and VLC know the first of these places, and Chromium the second.
    for path in ["/ScreenSaver", "/org/freedesktop/ScreenSaver"] {
        server.at(path, ScreenSaver(askers.clone())).await?;
    }
    let path = "/org/freedesktop/PowerManagement/Inhibit";
    server.at(path, PowerManagement(askers.clone())).await?;
    for name in [
        "org.freedesktop.ScreenSaver",
        "org.freedesktop.PowerManagement",
    ] {
        match bus.request_name(WellKnownName::try_from(name)?).await {
            // Of the session manager before this one, on the same connection.
            Ok(()) | Err(zbus::Error::NameTaken) => {}
            Err(e) => return Err(e),
        }
    }
    // Those that asked before may have gone while nobody was looking.
    let mut known: Vec<String> = askers.all().into_iter().map(|asked| asked.who).collect();
    known.sort();
    known.dedup();
    for who in known {
        tokio::spawn(askers.clone().follow(bus.clone(), who));
    }
    Ok(())
}
