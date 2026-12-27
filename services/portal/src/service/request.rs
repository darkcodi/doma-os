//! `org.freedesktop.impl.portal.Request`: a question that is open. The app can take it back at any time.

use std::{future::Future, sync::Arc};

use tokio::sync::Notify;
use zbus::OwnedObjectPath;

use super::{Portal, Reply, ended};

pub(super) struct Request {
    closed: Arc<Notify>,
}

impl Request {
    /// `closed` hears it when the app takes it back.
    pub(super) fn new(closed: Arc<Notify>) -> Request {
        Request { closed }
    }
}

#[zbus::interface(name = "org.freedesktop.impl.portal.Request")]
impl Request {
    /// The app doesn't want an answer any more.
    fn close(&self) {
        self.closed.notify_one();
    }
}

impl Portal {
    /// Does this work while the app can take its question back at `handle`. The work is dropped then, which closes its window.
    pub(crate) async fn answer(
        &self,
        bus: &zbus::Connection,
        handle: OwnedObjectPath,
        work: impl Future<Output = Reply>,
    ) -> Reply {
        let _busy = self.busy();
        let closed = Arc::new(Notify::new());
        let request = Request::new(closed.clone());
        let server = bus.object_server();
        if let Err(error) = server.at(&handle, request).await {
            tracing::warn!("A question can't be taken back: {error}");
        }
        let reply = tokio::select! {
            reply = work => reply,
            () = closed.notified() => ended(),
        };
        if let Err(error) = server.remove::<Request, _>(&handle).await {
            tracing::debug!("A question was gone already: {error}");
        }
        reply
    }
}
