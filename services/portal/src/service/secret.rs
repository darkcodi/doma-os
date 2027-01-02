//! `org.freedesktop.impl.portal.Secret`: one key for each app, with which it seals the passwords that it keeps itself. Apps made for Flatpak do
//! that. libsecret does it only where it finds Flatpak or Snap, and Chromium 159 fetches the key without sealing anything with it yet. Doma Keys
//! keeps the key ([`doma_keys::Request::RoomKey`]).
//!
//! **Only for apps in rooms.** The group of a room says for certain which app it is. Outside of a room nobody can say that, so all programs
//! would share one key. They have the Secret Service, and hear here that there is nothing.

use std::collections::HashMap;
use std::fs::File;
use std::io::Write;
use std::sync::Arc;

use rustix::event::{PollFd, PollFlags, Timespec, poll};
use zbus::{OwnedFd, OwnedObjectPath, fdo, message::Header};
use zeroize::Zeroizing;

use super::{Portal, Reply, ended, only_the_frontend, options::Options};

/// Finds the key of an app, by the ID of its room.
pub type Keys = Arc<dyn Fn(&str) -> Result<Zeroizing<Vec<u8>>, String> + Send + Sync>;

/// How long an app may take to make room for 64 bytes.
const PATIENCE: Timespec = Timespec {
    tv_sec: 5,
    tv_nsec: 0,
};

/// Those of Doma Keys.
pub(super) fn keys() -> Keys {
    Arc::new(|app| {
        let key = doma_keys::Client::connect().and_then(|mut keys| keys.room_key(app));
        key.map_err(|why| why.to_string())
    })
}

pub struct Secret(pub(super) Portal);

fn give(to: File, key: &[u8]) -> std::io::Result<()> {
    let mut to = to;
    let mut waits = [PollFd::new(&to, PollFlags::OUT)];
    if poll(&mut waits, Some(&PATIENCE))? == 0 {
        return Err(std::io::ErrorKind::TimedOut.into());
    }
    to.write_all(key)
}

#[zbus::interface(name = "org.freedesktop.impl.portal.Secret")]
impl Secret {
    async fn retrieve_secret(
        &self,
        handle: OwnedObjectPath,
        _app_id: &str,
        fd: OwnedFd,
        _options: Options,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &zbus::Connection,
    ) -> fdo::Result<Reply> {
        only_the_frontend(&header, bus).await?;
        let crate::rooms::Caller::Room(app) = self.0.caller(bus, handle.as_str(), _app_id).await?
        else {
            return Ok(ended());
        };
        let keys = self.0.keys.clone();
        let to = File::from(std::os::fd::OwnedFd::from(fd));
        let work = async {
            let name = app.clone();
            // It waits for somebody to sign in, and for the disk the first time.
            let given = tokio::task::spawn_blocking(move || {
                let key = keys(&name)?;
                give(to, &key).map_err(|error| error.to_string())
            });
            match given.await.unwrap_or_else(|error| Err(error.to_string())) {
                Ok(()) => (0, HashMap::new()),
                Err(why) => {
                    tracing::warn!(app, "It doesn't get its key: {why}");
                    ended()
                }
            }
        };
        Ok(self.0.answer(bus, handle, work).await)
    }

    #[zbus(property(emits_changed_signal = "const"), name = "version")]
    async fn version(&self) -> u32 {
        1
    }
}
