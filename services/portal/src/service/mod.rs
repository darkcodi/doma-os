//! The interfaces that xdg-desktop-portal calls, `org.freedesktop.impl.portal.*`.
//!
//! | File | Interface |
//! | --- | --- |
//! | [`settings`] | Settings: the desktop is light. And Doma's own, for the session manager: the pointers have another size |
//! | [`chooser`] | FileChooser |
//! | [`access`] | Access: a question with two answers |
//! | [`screenshot`] | Screenshot |
//! | [`screencast`] | ScreenCast |
//! | [`inhibit`] | Inhibit: an app keeps the computer awake |
//! | [`secret`] | Secret: a key for an app in a room, for its passwords |
//! | [`sharing`] | Doma's own: who sees something right now, for the taskbar |
//! | [`request`] | Request and Session, the objects for a question that is open and for a screen that is shared |
//! | [`options`] | Reads what apps send along |
//!
//! **Only xdg-desktop-portal is answered**, except by [`sharing`] and [`settings`]. It knows which app is asking and what the owner has decided about it before. An
//! app that called these methods directly could say that it is another one.

pub mod access;
pub mod chooser;
pub mod inhibit;
pub mod options;
pub mod request;
pub mod screencast;
pub mod screenshot;
pub mod secret;
pub mod settings;
pub mod sharing;

#[cfg(test)]
mod testing;

use std::{collections::HashMap, future::Future, pin::Pin, sync::Arc, time::Duration};

use tokio::sync::watch;
use zbus::{OwnedVariant, Variant, fdo, message::Header, names::BusName};

use crate::{
    apps,
    cast::Places,
    dialogs::{self, Answer, Asking, Request},
    rooms::{self, Finder},
};

/// The name on the bus.
pub const NAME: &str = "org.freedesktop.impl.portal.desktop.doma";

/// Where all interfaces are.
pub const PATH: &str = "/org/freedesktop/portal/desktop";

/// Who may ask.
pub const FRONTEND: &str = "org.freedesktop.portal.Desktop";

/// What a method returns: 0 for a yes, 1 if the owner said no, 2 if it ended in another way. The rest depends on the method.
pub type Reply = (u32, HashMap<String, OwnedVariant>);

/// The owner said no, or closed the window.
pub const DECLINED: u32 = 1;
/// It didn't work, or the app took its question back.
pub const ENDED: u32 = 2;

pub(crate) fn declined() -> Reply {
    (DECLINED, HashMap::new())
}

pub(crate) fn ended() -> Reply {
    (ENDED, HashMap::new())
}

/// A value of an answer. It can't fail for the kinds that are used here: only descriptors can't be copied.
pub(crate) fn value<'v>(value: impl Into<Variant<'v>>) -> OwnedVariant {
    let value: Variant<'v> = value.into();
    value
        .try_to_owned()
        .unwrap_or_else(|_| OwnedVariant::from(0_u32))
}

type Asked<'a> = Pin<Box<dyn Future<Output = Result<Answer, String>> + Send + 'a>>;

/// Whoever puts questions to the owner. Dropping the future takes the question back.
pub trait Owner: Send + Sync + 'static {
    fn ask<'a>(&'a self, request: &'a Request) -> Asked<'a>;
}

/// The real one: a window in a process of its own.
#[derive(Debug, Clone, Copy, Default)]
pub struct Windows;

impl Owner for Windows {
    fn ask<'a>(&'a self, request: &'a Request) -> Asked<'a> {
        Box::pin(dialogs::ask(request))
    }
}

/// What all interfaces share.
#[derive(Clone)]
pub struct Portal {
    pub(crate) owner: Arc<dyn Owner>,
    pub(crate) places: Places,
    /// Knows the apps in rooms.
    pub(crate) rooms: Finder,
    /// Has a key for each of them.
    pub(crate) keys: secret::Keys,
    /// How often apps in rooms have asked about the screen in vain. Only one of those questions is open at a time.
    about_screen: Arc<tokio::sync::Mutex<doma_permissions::Patience>>,
    /// Counts what is going on. The program ends a while after it was 0 for the last time.
    busy: Arc<watch::Sender<usize>>,
}

/// Something is going on for as long as this exists.
#[derive(Debug)]
pub(crate) struct Busy(Arc<watch::Sender<usize>>);

impl Drop for Busy {
    fn drop(&mut self) {
        self.0.send_modify(|count| *count -= 1);
    }
}

impl Portal {
    pub fn new(owner: impl Owner, places: Places) -> Portal {
        Portal {
            owner: Arc::new(owner),
            places,
            rooms: rooms::finder(),
            keys: secret::keys(),
            about_screen: Arc::default(),
            busy: Arc::new(watch::Sender::new(0)),
        }
    }

    /// Another way to find out which app a process belongs to, for tests.
    pub fn with_rooms(mut self, rooms: Finder) -> Portal {
        self.rooms = rooms;
        self
    }

    /// Other keys than those of Doma Keys, for tests.
    pub fn with_keys(mut self, keys: secret::Keys) -> Portal {
        self.keys = keys;
        self
    }

    pub(crate) async fn caller(
        &self,
        bus: &zbus::Connection,
        handle: &str,
        app: &str,
    ) -> fdo::Result<rooms::Caller> {
        let caller = rooms::behind(bus, handle, &self.rooms).await?;
        if !caller.matches(app) {
            return Err(rooms::denied());
        }
        Ok(caller)
    }

    /// Asks about the screen. An app in a room that has heard no three times in a row doesn't get another question for a while, but a no.
    pub(crate) async fn ask_about_screen(
        &self,
        room: Option<&str>,
        request: Request,
    ) -> Option<Answer> {
        let Some(room) = room else {
            return self.ask(request).await;
        };
        let mut patience = self.about_screen.lock().await;
        if patience.pauses(room, std::time::Instant::now()).is_some() {
            tracing::info!(room, "It has asked about the screen in vain too often");
            return Some(Answer::No);
        }
        let answer = self.ask(request).await;
        if let Some(answer) = &answer {
            let is_yes = *answer != Answer::No;
            patience.answered(room, is_yes, std::time::Instant::now());
        }
        answer
    }

    pub(crate) fn busy(&self) -> Busy {
        self.busy.send_modify(|count| *count += 1);
        Busy(self.busy.clone())
    }

    /// Serves everything on this connection, and takes the name. Returns once it is served.
    pub async fn serve(&self, connection: &zbus::Connection) -> zbus::Result<()> {
        let server = connection.object_server();
        server
            .at(PATH, settings::Settings::new(self.clone()))
            .await?;
        let pointers = settings::Pointers::new(self.clone());
        server.at(doma_bus::POINTERS.path, pointers).await?;
        server.at(PATH, chooser::FileChooser(self.clone())).await?;
        server.at(PATH, access::Access(self.clone())).await?;
        server.at(PATH, inhibit::Inhibit(self.clone())).await?;
        server.at(PATH, secret::Secret(self.clone())).await?;
        server
            .at(PATH, screenshot::Screenshot(self.clone()))
            .await?;
        let screencast = screencast::ScreenCast::new(self.clone(), connection.clone());
        server
            .at(doma_bus::SHARING.path, screencast.sharing())
            .await?;
        server.at(PATH, screencast).await?;
        // Last, because the first question comes as soon as the name is there.
        connection.request_name(NAME).await
    }

    /// Returns when nothing has gone on for this long.
    pub async fn rest(&self, long: Duration) {
        let mut busy = self.busy.subscribe();
        loop {
            // The sender lives in `self`, so waiting can't fail.
            let _ = busy.wait_for(|count| *count == 0).await;
            let again = tokio::time::timeout(long, busy.changed()).await;
            if again.is_err() {
                return;
            }
        }
    }

    /// Returns when something is going on.
    pub async fn is_needed(&self) {
        let _ = self.busy.subscribe().wait_for(|count| *count > 0).await;
    }

    /// Asks the owner. What goes wrong is written down, and counts as an end without an answer.
    pub(crate) async fn ask(&self, request: Request) -> Option<Answer> {
        let answer = self.owner.ask(&request).await;
        answer
            .inspect_err(|error| tracing::warn!("The owner couldn't be asked: {error}"))
            .ok()
    }
}

/// Refuses everybody but xdg-desktop-portal.
pub(crate) async fn only_the_frontend(
    header: &Header<'_>,
    bus: &zbus::Connection,
) -> fdo::Result<()> {
    let denied = || {
        fdo::Error::AccessDenied("Ask xdg-desktop-portal instead. Only it is answered here.".into())
    };
    let sender = header.sender().ok_or_else(denied)?;
    let name = BusName::try_from(FRONTEND).map_err(|_| denied())?;
    let daemon = fdo::DBusProxy::new(bus).await?;
    let frontend = daemon.get_name_owner(name).await;
    match frontend {
        Ok(frontend) if frontend.as_str() == sender.as_str() => {
            if doma_launch_proof::active()
                && rooms::verified(&daemon, sender.clone().into())
                    .await?
                    .1
                    .is_some()
            {
                return Err(denied());
            }
            Ok(())
        }
        _ => Err(denied()),
    }
}

/// Who asks, with a name that the app didn't choose for this question.
pub(crate) fn asking(app: &str, window: &str) -> Asking {
    Asking {
        id: app.to_owned(),
        name: apps::called(app),
        window: window.to_owned(),
    }
}
