//! The first start of Build server has to download its tools, about 1 GB. Nobody else waits for that: it holds no
//! [`Writer`](crate::service::Writer), and the profile and the settings stay as they are until the tools are here.
//!
//! This remembers what somebody wanted, also if their window is closed long before it is over. Then it does that, and says how
//! it ended in a balloon if no window does. `services/build-server/src/wait.rs` has what the windows see.

use crate::own::{self, Agreed, Outcome, Request};
use crate::{Failure, Result, Service, preferences};
use doma_build_server::{BuildMode, Reason, Settings, State, TOOLS, Wait, Waiting};
use std::collections::HashMap;
use std::process::Stdio;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use tokio::process::Command;
use tokio::sync::Notify;

/// The code of a [`Failure`] that only says that the tools have to come first.
pub(crate) const TOOLS_MISSING: &str = "tools-missing";

pub(crate) enum Wish {
    /// Somebody's own change. The profile gets it once the server runs.
    Change {
        request: Arc<Request>,
        agreed: Agreed,
        target: Option<String>,
    },
    /// The profile says it already, such as one from another computer.
    Profile,
}

#[derive(Default)]
struct Now {
    wish: Option<Wish>,
    shown: Option<Waiting>,
    /// What the profile says needs a network, as at a sign-in before the Wi-Fi is there.
    offline: bool,
}

#[derive(Default)]
pub struct FirstStart {
    now: Mutex<Now>,
    begins: Notify,
}

impl FirstStart {
    fn now(&self) -> MutexGuard<'_, Now> {
        self.now.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The last wish counts. From here on, every window sees the wait.
    pub(crate) fn begin(&self, server: &State, wish: Wish) -> Result<()> {
        let mut now = self.now();
        if now.shown.is_none() {
            let shown = server.begin_wait(Wait::Tools(None)).map_err(failed)?;
            now.shown = Some(shown);
        }
        now.wish = Some(wish);
        now.offline = false;
        self.begins.notify_one();
        Ok(())
    }

    /// The same for a start that has its tools and takes only seconds, as long as somebody has this.
    pub(crate) fn shows_start(&self, server: &State) -> Option<Waiting> {
        let is_shown = self.now().shown.is_some();
        (!is_shown).then(|| server.begin_wait(Wait::Server).ok())?
    }
}

fn failed(error: impl std::fmt::Display) -> Failure {
    Failure::failed(format!("{error:#}"))
}

pub async fn follow(service: Arc<Service>) {
    loop {
        service.first_start.begins.notified().await;
        let Some(server) = service.app_settings.get() else {
            continue;
        };
        if service.first_start.now().shown.is_none() {
            continue;
        }
        let tools = get_tools(server).await;
        let reason = match tools {
            Ok(()) => Reason::Server,
            Err(_) => Reason::Tools,
        };
        let done = match tools {
            Ok(()) => go_on(&service, server).await,
            Err(failure) => Err(failure),
        };
        let (wish, shown) = {
            let mut now = service.first_start.now();
            (now.wish.take(), now.shown.take())
        };
        let Some(shown) = shown else { continue };
        let is_watched = server.is_watched();
        let balloon = match done {
            Ok(()) => {
                drop(shown);
                let mode = server.settings().map(|settings| settings.mode_in_use());
                let text = match mode {
                    Ok(BuildMode::Local) => "From now on, Cargo on this computer uses it.",
                    _ => "From now on, other computers can build here.",
                };
                Some(("The build server is ready", text.to_owned()))
            }
            Err(failure) => {
                // Whoever stopped it knows that. If another setup is selected meanwhile, nobody waits for this one.
                let is_over = failure.is_cancelled() || failure.code == "changed";
                if !is_over {
                    tracing::warn!("The build server couldn't start: {failure}");
                }
                let told = {
                    // Whoever sees the failure can count on the rest, too.
                    let mut now = service.first_start.now();
                    let told = shown.failed((!is_over).then_some(reason));
                    let told = told.unwrap_or(Some(reason));
                    now.offline =
                        told == Some(Reason::Offline) && matches!(wish, Some(Wish::Profile));
                    told
                };
                told.map(|reason| {
                    let (why, help) = reason.words();
                    let (first, rest) = why.split_at(1);
                    let text = format!("{}{rest}. {help}", first.to_uppercase());
                    ("The build server couldn’t start", text)
                })
            }
        };
        if let Some((title, text)) = balloon.filter(|_| !is_watched)
            && let Err(failure) = say(&service, title, &text).await
        {
            tracing::info!("Nobody was told about the build server: {failure}");
        }
    }
}

/// There may be a way to the internet now. Somebody's own click isn't tried again, because they may have changed their mind.
pub(crate) async fn network_changed(service: &Arc<Service>) {
    let Some(server) = service.app_settings.get() else {
        return;
    };
    if !service.first_start.now().offline || service.is_metered().await {
        return;
    }
    // Somebody may have turned it off since then.
    let wants = service.loaded().is_ok_and(|loaded| {
        let host = loaded.setup.build_server.as_ref();
        host.is_some_and(|host| Settings::from(host).serving())
    });
    if !wants {
        return;
    }
    if let Err(failure) = service.first_start.begin(server, Wish::Profile) {
        tracing::warn!("The build server can't be tried again: {failure}");
    }
}

/// Until the unit has ended. Somebody who stops it cancels this.
async fn get_tools(server: &State) -> Result<()> {
    if server.has_tools() {
        return Ok(());
    }
    let ended = Command::new("systemctl")
        .args(["--user", "start", TOOLS])
        .stdin(Stdio::null())
        .process_group(0)
        .kill_on_drop(true)
        .output();
    let ended = ended.await.map_err(failed)?;
    if ended.status.success() && server.has_tools() {
        return Ok(());
    }
    let why = String::from_utf8_lossy(&ended.stderr).trim().to_owned();
    // These words are never translated.
    match why.contains(".service canceled.") {
        true => Err(Failure::cancelled()),
        false => Err(Failure::failed(why)),
    }
}

/// The tools are here.
async fn go_on(service: &Arc<Service>, server: &State) -> Result<()> {
    let wish = {
        let mut now = service.first_start.now();
        let shown = now.shown.as_ref().filter(|shown| shown.is_wanted());
        shown
            .ok_or_else(Failure::cancelled)?
            .starts()
            .map_err(failed)?;
        now.wish.take()
    };
    match wish {
        None => Err(Failure::cancelled()),
        Some(Wish::Profile) => {
            let follows = |service: &Arc<Service>| {
                let writer = service.write()?;
                let loaded = writer.loaded()?;
                preferences::follow_server(service, loaded.setup.build_server.as_ref(), false)
            };
            service.apart(follows).await
        }
        Some(Wish::Change {
            request,
            agreed,
            target,
        }) => {
            let changes = move |service: &Arc<Service>| {
                match own::change_to(service, &request, &agreed, target.as_deref())? {
                    Outcome::Done(_) => Ok(()),
                    // The profile has changed so much that the owner would have to agree again.
                    Outcome::Ask(_) => Err(Failure::cancelled()),
                }
            };
            service.apart(changes).await
        }
    }?;
    match server.settings().map_err(failed)?.serving() {
        true => Ok(()),
        false => Err(Failure::cancelled()),
    }
}

/// A click on it opens the window **Build server**.
async fn say(service: &Service, title: &str, text: &str) -> Result<()> {
    const NAME: &str = "org.freedesktop.Notifications";
    let actions: [&str; 0] = [];
    let hints = HashMap::from([(
        "x-doma-address",
        zbus::Variant::from("doma:builds/settings"),
    )]);
    let body = (
        "Build server",
        0u32,
        "builds",
        title,
        text,
        &actions[..],
        hints,
        -1i32,
    );
    let path = "/org/freedesktop/Notifications";
    let bus = service.session_bus()?;
    bus.call_method(Some(NAME), path, Some(NAME), "Notify", &body)
        .await?;
    Ok(())
}
