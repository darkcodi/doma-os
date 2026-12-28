//! What is around a session: logind, systemd's user manager, and the environment that both buses hand to programs.
//!
//! All of it exists only in a real session. A session in a window or on a virtual screen never touches the computer it runs on.

use crate::machine::{Code, How, Refusal};
use crate::process;
use anyhow::{Context, Result};
use futures_util::StreamExt;
use std::collections::{BTreeMap, HashMap};
use std::os::fd::OwnedFd;
use std::time::Duration;
use zbus::{Connection, OwnedObjectPath, Variant, proxy};

/// How long another program may take to answer before the session goes on without it.
pub const PATIENCE: Duration = Duration::from_secs(5);

/// `SD_LOGIND_SKIP_INHIBITORS`: go ahead although a program asks to wait.
const SKIP_INHIBITORS: u64 = 1 << 4;

/// Pulls in `graphical-session.target`, which the portals and other services wait for.
const TARGET: &str = "doma-session.target";

#[proxy(
    interface = "org.freedesktop.login1.Manager",
    default_service = "org.freedesktop.login1",
    default_path = "/org/freedesktop/login1"
)]
trait Login {
    fn can_reboot(&self) -> zbus::Result<String>;
    fn can_power_off(&self) -> zbus::Result<String>;
    fn can_suspend(&self) -> zbus::Result<String>;
    fn reboot(&self, interactive: bool) -> zbus::Result<()>;
    fn power_off(&self, interactive: bool) -> zbus::Result<()>;
    fn suspend(&self, interactive: bool) -> zbus::Result<()>;
    fn reboot_with_flags(&self, flags: u64) -> zbus::Result<()>;
    fn power_off_with_flags(&self, flags: u64) -> zbus::Result<()>;
    fn suspend_with_flags(&self, flags: u64) -> zbus::Result<()>;
    #[allow(clippy::type_complexity)]
    fn list_inhibitors(&self) -> zbus::Result<Vec<(String, String, String, String, u32, u32)>>;
    fn inhibit(&self, what: &str, who: &str, why: &str, mode: &str) -> zbus::Result<zbus::OwnedFd>;
    fn get_session(&self, id: &str) -> zbus::Result<OwnedObjectPath>;
    #[zbus(name = "GetSessionByPID")]
    fn get_session_by_pid(&self, pid: u32) -> zbus::Result<OwnedObjectPath>;
    /// What is held up at the moment, such as `sleep:handle-lid-switch`.
    #[zbus(property)]
    fn block_inhibited(&self) -> zbus::Result<String>;
    #[zbus(property(emits_changed_signal = "false"))]
    fn preparing_for_sleep(&self) -> zbus::Result<bool>;
    #[zbus(property(emits_changed_signal = "false"))]
    fn preparing_for_shutdown(&self) -> zbus::Result<bool>;
    #[zbus(signal)]
    fn prepare_for_sleep(&self, start: bool) -> zbus::Result<()>;
    #[zbus(signal)]
    fn prepare_for_shutdown(&self, start: bool) -> zbus::Result<()>;
}

#[proxy(
    interface = "org.freedesktop.login1.Session",
    default_service = "org.freedesktop.login1"
)]
trait LoginSession {
    fn set_locked_hint(&self, locked: bool) -> zbus::Result<()>;
    #[zbus(signal)]
    fn lock(&self) -> zbus::Result<()>;
}

#[proxy(
    interface = "org.freedesktop.systemd1.Manager",
    default_service = "org.freedesktop.systemd1",
    default_path = "/org/freedesktop/systemd1"
)]
trait UserManager {
    #[zbus(property(emits_changed_signal = "false"))]
    fn environment(&self) -> zbus::Result<Vec<String>>;
    fn set_environment(&self, assignments: &[String]) -> zbus::Result<()>;
    fn unset_and_set_environment(
        &self,
        names: &[String],
        assignments: &[String],
    ) -> zbus::Result<()>;
    fn start_unit(&self, name: &str, mode: &str) -> zbus::Result<OwnedObjectPath>;
    fn stop_unit(&self, name: &str, mode: &str) -> zbus::Result<OwnedObjectPath>;
    #[allow(clippy::type_complexity)]
    fn start_transient_unit(
        &self,
        name: &str,
        mode: &str,
        properties: &[(&str, Variant<'_>)],
        aux: &[(&str, &[(&str, Variant<'_>)])],
    ) -> zbus::Result<OwnedObjectPath>;
    fn attach_processes_to_unit(
        &self,
        unit: &str,
        subgroup: &str,
        pids: &[u32],
    ) -> zbus::Result<()>;
    fn subscribe(&self) -> zbus::Result<()>;
    #[zbus(signal)]
    fn job_removed(
        &self,
        id: u32,
        job: OwnedObjectPath,
        unit: String,
        result: String,
    ) -> zbus::Result<()>;
}

#[proxy(
    interface = "org.freedesktop.UPower",
    default_service = "org.freedesktop.UPower",
    default_path = "/org/freedesktop/UPower"
)]
trait Upower {
    #[zbus(property)]
    fn on_battery(&self) -> zbus::Result<bool>;
}

/// UPower's own summary of all batteries.
#[proxy(
    interface = "org.freedesktop.UPower.Device",
    default_service = "org.freedesktop.UPower",
    default_path = "/org/freedesktop/UPower/devices/DisplayDevice"
)]
trait Batteries {
    #[zbus(property(emits_changed_signal = "false"))]
    fn is_present(&self) -> zbus::Result<bool>;
}

/// Whether the computer has a battery at all.
pub async fn has_battery(system_bus: &Connection) -> zbus::Result<bool> {
    let batteries = BatteriesProxy::new(system_bus).await?;
    within(PATIENCE, batteries.is_present()).await
}

/// Calls `tell` with whether the computer runs from its battery, now and whenever that changes. What the battery itself says every
/// minute isn't heard here. Without UPower, the computer counts as plugged in.
pub async fn follow_battery(system_bus: Connection, tell: impl Fn(bool)) -> zbus::Result<()> {
    let upower = UpowerProxy::new(&system_bus).await?;
    let mut changes = upower.receive_on_battery_changed().await;
    tell(within(PATIENCE, upower.on_battery()).await?);
    while let Some(change) = changes.next().await {
        if let Ok(on_battery) = change.get().await {
            tell(on_battery);
        }
    }
    Ok(())
}

/// Waits for an answer, but not forever.
pub async fn within<T>(
    time: Duration,
    call: impl Future<Output = zbus::Result<T>>,
) -> zbus::Result<T> {
    match tokio::time::timeout(time, call).await {
        Ok(result) => result,
        Err(_) => Err(zbus::Error::Failure(format!(
            "no answer after {} seconds",
            time.as_secs()
        ))),
    }
}

/// What logind tells the session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoginNews {
    Lock,
    SleepComing,
    Woke,
    ShuttingDown,
}

/// logind, on the system bus.
#[derive(Debug, Clone)]
pub struct Logind {
    manager: LoginProxy<'static>,
    session: Option<LoginSessionProxy<'static>>,
}

impl Logind {
    /// `id` is `XDG_SESSION_ID`.
    pub async fn connect(system_bus: &Connection, id: Option<&str>) -> Result<Logind> {
        let manager = LoginProxy::new(system_bus).await?;
        let path = match id {
            Some(id) => within(PATIENCE, manager.get_session(id)).await,
            None => within(PATIENCE, manager.get_session_by_pid(std::process::id())).await,
        };
        let session = match path {
            Ok(path) => Some(
                LoginSessionProxy::builder(system_bus)
                    .path(path)
                    .build()
                    .await?,
            ),
            Err(e) => {
                tracing::warn!("logind doesn't know this session: {e}");
                None
            }
        };
        Ok(Logind { manager, session })
    }

    /// Calls `tell` for everything that logind announces. Returns once it listens, so that nothing is missed.
    pub async fn listen(&self, tell: impl Fn(LoginNews) + Send + Clone + 'static) -> Result<()> {
        let mut sleep = self.manager.receive_prepare_for_sleep().await?;
        let mut shutdown = self.manager.receive_prepare_for_shutdown().await?;
        tokio::spawn({
            let tell = tell.clone();
            async move {
                while let Some(signal) = sleep.next().await {
                    if let Ok(args) = signal.args() {
                        tell(if args.start {
                            LoginNews::SleepComing
                        } else {
                            LoginNews::Woke
                        });
                    }
                }
            }
        });
        tokio::spawn({
            let tell = tell.clone();
            async move {
                while let Some(signal) = shutdown.next().await {
                    if signal.args().is_ok_and(|args| args.start) {
                        tell(LoginNews::ShuttingDown);
                    }
                }
            }
        });
        // There is no reaction to `Unlock`. Only a sign-in on the lock screen opens a session.
        if let Some(session) = &self.session {
            let mut lock = session.receive_lock().await?;
            tokio::spawn(async move {
                while lock.next().await.is_some() {
                    tell(LoginNews::Lock);
                }
            });
        }
        Ok(())
    }

    /// What logind has announced already and still waits for.
    pub async fn announced(&self) -> Vec<LoginNews> {
        let sleep = within(PATIENCE, self.manager.preparing_for_sleep()).await;
        let shutdown = within(PATIENCE, self.manager.preparing_for_shutdown()).await;
        let news = [
            (sleep, LoginNews::SleepComing),
            (shutdown, LoginNews::ShuttingDown),
        ];
        news.into_iter()
            .filter(|(now, _)| matches!(now, Ok(true)))
            .map(|(_, news)| news)
            .collect()
    }

    /// Keeps logind from turning the computer off when the power button is pressed, until the returned descriptor is closed. It
    /// doesn't count while another console is in front.
    pub async fn hold_the_power_button(&self) -> Option<OwnedFd> {
        let why = "Doma asks what the computer should do";
        let held = self
            .manager
            .inhibit("handle-power-key", "Doma", why, "block");
        match within(PATIENCE, held).await {
            Ok(fd) => Some(fd.into()),
            Err(e) => {
                tracing::warn!("the power button turns the computer off without a question: {e}");
                None
            }
        }
    }

    /// The computer waits with this until the returned descriptor is closed, for a few seconds at most.
    pub async fn delay(&self, what: &str, why: &str) -> Option<OwnedFd> {
        match within(PATIENCE, self.manager.inhibit(what, "Doma", why, "delay")).await {
            Ok(fd) => Some(fd.into()),
            Err(e) => {
                tracing::warn!("the computer won't wait for the session before \"{what}\": {e}");
                None
            }
        }
    }

    /// Calls `tell` with whether a program holds up sleep, now and whenever that changes. `idle` counts, too, because
    /// `systemd-inhibit` says that if nobody tells it what to hold up.
    pub async fn follow_what_blocks_sleep(self, tell: impl Fn(bool)) {
        let blocks = |what: &str| {
            what.split(':')
                .any(|what| what == "sleep" || what == "idle")
        };
        let mut changes = self.manager.receive_block_inhibited_changed().await;
        match within(PATIENCE, self.manager.block_inhibited()).await {
            Ok(what) => tell(blocks(&what)),
            Err(e) => tracing::warn!("nobody knows what keeps the computer from sleeping: {e}"),
        }
        while let Some(change) = changes.next().await {
            if let Ok(what) = change.get().await {
                tell(blocks(&what));
            }
        }
    }

    pub async fn set_locked(&self, locked: bool) {
        if let Some(session) = &self.session
            && let Err(e) = within(PATIENCE, session.set_locked_hint(locked)).await
        {
            tracing::warn!("logind doesn't know that the screen is locked: {e}");
        }
    }

    /// Whether the computer can restart, shut down or sleep now. If not, says who or what is in the way.
    pub async fn may(&self, how: How, anyway: bool) -> Result<(), Refusal> {
        let (what, verb, able) = match how {
            How::SignOut => return Ok(()),
            How::Restart => (
                "shutdown",
                "restart",
                within(PATIENCE, self.manager.can_reboot()).await,
            ),
            How::ShutDown => (
                "shutdown",
                "shut down",
                within(PATIENCE, self.manager.can_power_off()).await,
            ),
            How::Sleep => (
                "sleep",
                "sleep",
                within(PATIENCE, self.manager.can_suspend()).await,
            ),
        };
        if !anyway {
            let inhibitors = within(PATIENCE, self.manager.list_inhibitors())
                .await
                .unwrap_or_default();
            if let Some((_, who, why, ..)) = inhibitors.iter().find(|(whats, _, _, mode, ..)| {
                mode == "block" && whats.split(':').any(|w| w == what)
            }) {
                return Err(Refusal::new(
                    Code::Busy,
                    format!("{who} asks to wait: {}.", why.trim_end_matches('.')),
                ));
            }
        }
        match able.as_deref() {
            Ok("na") => Err(Refusal::new(
                Code::Refused,
                format!("This computer can't {verb}."),
            )),
            Ok("no" | "challenge") => Err(Refusal::new(
                Code::Refused,
                format!("Your account isn't allowed to {verb} this computer."),
            )),
            // `yes`, and what newer versions say about programs that ask to wait. Those have been asked above.
            Ok(_) => Ok(()),
            Err(e) => Err(Refusal::new(
                Code::Unavailable,
                format!("The computer can't {verb}, because logind doesn't answer: {e}."),
            )),
        }
    }

    pub async fn go(&self, how: How, anyway: bool) -> Result<(), Refusal> {
        let manager = &self.manager;
        let result = match (how, anyway) {
            (How::SignOut, _) => return Ok(()),
            (How::Restart, false) => within(PATIENCE, manager.reboot(false)).await,
            (How::ShutDown, false) => within(PATIENCE, manager.power_off(false)).await,
            (How::Sleep, false) => within(PATIENCE, manager.suspend(false)).await,
            (How::Restart, true) => {
                within(PATIENCE, manager.reboot_with_flags(SKIP_INHIBITORS)).await
            }
            (How::ShutDown, true) => {
                within(PATIENCE, manager.power_off_with_flags(SKIP_INHIBITORS)).await
            }
            (How::Sleep, true) => {
                within(PATIENCE, manager.suspend_with_flags(SKIP_INHIBITORS)).await
            }
        };
        result.map_err(|e| Refusal::new(Code::Failed, format!("logind refused: {e}.")))
    }
}

/// Where programs that the session manager doesn't start itself get their environment from: the session bus, and in a real
/// session systemd's user manager, too.
#[derive(Debug, Clone)]
pub struct Shared {
    bus: Connection,
    systemd: Option<UserManagerProxy<'static>>,
    /// What systemd had before, by name. For the end of the session.
    before: BTreeMap<String, Option<String>>,
}

impl Shared {
    /// `before`: from the session manager before.
    pub async fn connect(
        bus: &Connection,
        with_systemd: bool,
        before: BTreeMap<String, Option<String>>,
    ) -> Result<Shared> {
        let systemd = if with_systemd {
            let systemd = UserManagerProxy::new(bus).await?;
            // It says when a scope is there only if somebody wants to know.
            let _ = within(PATIENCE, systemd.subscribe()).await;
            Some(systemd)
        } else {
            None
        };
        Ok(Shared {
            bus: bus.clone(),
            systemd,
            before,
        })
    }

    /// Gives these variables to everything that the bus or systemd starts from now on.
    pub async fn set(&mut self, variables: &BTreeMap<String, String>) {
        let dbus = zbus::fdo::DBusProxy::new(&self.bus).await;
        let for_bus: HashMap<&str, &str> = variables
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        let result = match dbus {
            Ok(dbus) => {
                within(PATIENCE, async {
                    Ok(dbus.update_activation_environment(for_bus).await?)
                })
                .await
            }
            Err(e) => Err(e),
        };
        if let Err(e) = result {
            tracing::warn!("programs started by the bus won't find the desktop: {e}");
        }

        let Some(systemd) = &self.systemd else { return };
        if let Ok(now) = within(PATIENCE, systemd.environment()).await {
            let now: BTreeMap<&str, &str> = now.iter().filter_map(|a| a.split_once('=')).collect();
            for name in variables.keys() {
                let value = now.get(name.as_str()).map(|value| value.to_string());
                self.before.entry(name.clone()).or_insert(value);
            }
        }
        let assignments: Vec<String> = variables.iter().map(|(k, v)| format!("{k}={v}")).collect();
        if let Err(e) = within(PATIENCE, systemd.set_environment(&assignments)).await {
            tracing::warn!("programs started by systemd won't find the desktop: {e}");
        }
    }

    /// Puts back what systemd had before the session. The bus has no way to forget a variable, and gets the next session's.
    pub async fn restore(&mut self) {
        let Some(systemd) = &self.systemd else { return };
        if self.before.is_empty() {
            return;
        }
        let (mut unset, mut set) = (Vec::new(), Vec::new());
        for (name, value) in std::mem::take(&mut self.before) {
            match value {
                Some(value) => set.push(format!("{name}={value}")),
                None => unset.push(name),
            }
        }
        if let Err(e) = within(PATIENCE, systemd.unset_and_set_environment(&unset, &set)).await {
            tracing::warn!("systemd still has the environment of this session: {e}");
        }
    }

    /// What systemd had before the session.
    pub fn before(&self) -> BTreeMap<String, Option<String>> {
        self.before.clone()
    }

    /// Tells the services that wait for a desktop that there is one.
    pub async fn desktop_is_up(&self) {
        if let Some(systemd) = &self.systemd
            && let Err(e) = within(PATIENCE, systemd.start_unit(TARGET, "replace")).await
        {
            tracing::warn!("{TARGET} doesn't start: {e}");
        }
    }

    pub async fn desktop_is_going(&self) {
        if let Some(systemd) = &self.systemd
            && let Err(e) = within(PATIENCE, systemd.stop_unit(TARGET, "replace")).await
        {
            tracing::warn!("{TARGET} doesn't stop: {e}");
        }
    }

    /// Puts an app into a scope of its own, so that running out of memory ends that app and not the session, and so that Doma can
    /// see and lower all of an app at once.
    ///
    /// The app runs already. What it has started before the scope was there stays where it was, so those are fetched afterwards.
    pub async fn separate(&self, app: &str, pid: u32) {
        let Some(systemd) = &self.systemd else { return };
        let name: String = app
            .chars()
            .map(|c| match c {
                'a'..='z' | 'A'..='Z' | '0'..='9' | '_' | '.' => c,
                _ => '_',
            })
            .take(100)
            .collect();
        let properties = [
            ("Description", Variant::from(app)),
            ("PIDs", Variant::from(vec![pid])),
            ("Slice", Variant::from("app.slice")),
            ("CollectMode", Variant::from("inactive-or-failed")),
            // Or systemd takes nobody in later.
            ("Delegate", Variant::from(true)),
        ];
        let unit = format!("app-doma-{name}-{pid}.scope");
        let started = async {
            let mut done = systemd.receive_job_removed().await?;
            let job = systemd
                .start_transient_unit(&unit, "fail", &properties, &[])
                .await?;
            while let Some(removed) = done.next().await {
                if removed.args()?.job == job {
                    break;
                }
            }
            Ok(())
        };
        if let Err(e) = within(PATIENCE, started).await {
            return tracing::debug!("{unit} doesn't start: {e}");
        }
        // Those may have started others meanwhile. What starts from now on is in the scope by itself.
        for _ in 0..3 {
            let looking = tokio::task::spawn_blocking(move || process::started_by(pid));
            let left = looking.await.unwrap_or_default();
            if left.is_empty() {
                break;
            }
            let attached = systemd.attach_processes_to_unit(&unit, "", &left);
            if let Err(e) = within(PATIENCE, attached).await {
                return tracing::debug!("{left:?} don't get into {unit}: {e}");
            }
        }
    }
}

/// Opens the system bus.
pub async fn system_bus() -> Result<Connection> {
    within(PATIENCE, Connection::system())
        .await
        .context("There is no system bus.")
}
