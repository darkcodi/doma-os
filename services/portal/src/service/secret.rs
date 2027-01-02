//! `org.freedesktop.impl.portal.Secret`: one key for each app, with which it seals the passwords that it keeps itself. Apps made for Flatpak do
//! that. libsecret does it only where it finds Flatpak or Snap, and Chromium 159 fetches the key without sealing anything with it yet. Doma Keys
//! keeps the key ([`doma_keys::Request::RoomKey`]).
//!
//! A room and a verified launch of the same app use the same key. Never look one up by a name supplied by the app.

use std::collections::HashMap;
use std::io;
use std::os::fd::{AsRawFd, OwnedFd};
use std::sync::Arc;
use std::time::Duration;

use rustix::fs::{OFlags, fcntl_getfl, fstatfs};
use tokio::{
    net::unix::pipe,
    time::{Instant, timeout_at},
};
use zbus::{OwnedObjectPath, fdo, message::Header};
use zeroize::Zeroizing;

use super::{Portal, Reply, ended, only_the_frontend, options::Options};
use crate::rooms::Caller;

/// Finds the key of an app, by the ID of its room.
pub type Keys = Arc<dyn Fn(&str) -> Result<Zeroizing<Vec<u8>>, String> + Send + Sync>;

/// Doma Keys can wait twenty seconds for sign-in before reading the disk.
const LOOKUP: Duration = Duration::from_secs(25);
const PATIENCE: Duration = Duration::from_secs(5);

/// Those of Doma Keys.
pub(super) fn keys() -> Keys {
    Arc::new(|app| {
        let key = doma_keys::Client::connect().and_then(|mut keys| keys.room_key(app));
        key.map_err(|why| why.to_string())
    })
}

pub struct Secret(pub(super) Portal);

fn output(to: OwnedFd) -> io::Result<pipe::Sender> {
    // Only the writing end of an anonymous pipe. A named FIFO also looks like a pipe to fstat.
    const PIPEFS_MAGIC: i64 = 0x5049_5045;
    if fstatfs(&to)?.f_type != PIPEFS_MAGIC || fcntl_getfl(&to)? & OFlags::RWMODE != OFlags::WRONLY
    {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    // Get our own nonblocking file description. A duplicate would let the app turn blocking back on.
    pipe::OpenOptions::new().open_sender(format!("/proc/self/fd/{}", to.as_raw_fd()))
}

async fn give(caller: &Caller, to: OwnedFd, keys: Keys, live: impl Fn(&Caller) -> bool) -> Reply {
    let Some(app) = caller.app() else {
        return ended();
    };
    let Ok(to) = output(to) else {
        return ended();
    };
    if !live(caller) {
        return ended();
    }
    // Closing the request drops the pipe immediately. The blocking task may outlive us,
    // so it can only return a zeroizing value and never gets the pipe.
    let name = app.to_owned();
    let until = Instant::now() + LOOKUP;
    let lookup = tokio::task::spawn_blocking(move || keys(&name));
    let Ok(Ok(Ok(key))) = timeout_at(until, lookup).await else {
        tracing::warn!(app, "The app's key couldn't be retrieved");
        return ended();
    };
    if key.len() != 64 || !live(caller) || Instant::now() >= until {
        return ended();
    }
    let until = Instant::now() + PATIENCE;
    loop {
        if !matches!(timeout_at(until, to.writable()).await, Ok(Ok(())))
            || !live(caller)
            || Instant::now() >= until
        {
            return ended();
        }
        // One write below PIPE_BUF is atomic. Check the launch again after every wait.
        match to.try_write(&key) {
            Ok(64) => return (0, HashMap::new()),
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => continue,
            _ => return ended(),
        }
    }
}

#[zbus::interface(name = "org.freedesktop.impl.portal.Secret")]
impl Secret {
    async fn retrieve_secret(
        &self,
        handle: OwnedObjectPath,
        app_id: &str,
        fd: zbus::OwnedFd,
        _options: Options,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &zbus::Connection,
    ) -> fdo::Result<Reply> {
        only_the_frontend(&header, bus).await?;
        let caller = self.0.caller(bus, handle.as_str(), app_id).await?;
        let work = give(&caller, fd.into(), self.0.keys.clone(), Caller::live);
        Ok(self.0.answer(bus, handle, work).await)
    }

    #[zbus(property(emits_changed_signal = "const"), name = "version")]
    async fn version(&self) -> u32 {
        1
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use doma_keys::{Client, Core, Role, fake::Fake};
    use doma_launch_proof::Identity;
    use std::{
        cell::Cell,
        sync::{Mutex, mpsc},
    };
    use tokio::{sync::Notify, time::timeout};

    fn launch(app: &str, group: u64) -> Caller {
        let who = Identity {
            app: app.into(),
            group,
        };
        Caller::Managed(who, tempfile::tempfile().unwrap().into())
    }

    fn pair() -> (OwnedFd, OwnedFd) {
        let (write, read) = pipe::pipe().unwrap();
        (
            read.into_nonblocking_fd().unwrap(),
            write.into_nonblocking_fd().unwrap(),
        )
    }

    #[tokio::test]
    async fn a_reopened_app_gets_only_its_old_room_key() {
        let folder = tempfile::tempdir().unwrap();
        let socket = folder.path().join("keys");
        let store = Fake::new();
        store.serve(&socket, Role::Portal).unwrap();
        let keys: Keys = Arc::new(move |app| {
            Client::at(&socket)
                .and_then(|mut keys| keys.room_key(app))
                .map_err(|why| why.to_string())
        });
        let get = async |caller: Caller| {
            let (read, write) = pair();
            // Stand in for a live registration, without creating a privileged group.
            let reply = give(&caller, write, keys.clone(), |_| true).await;
            assert_eq!(reply.0, 0);
            let mut key = Zeroizing::new([0; 64]);
            assert_eq!(rustix::io::read(&read, &mut key[..]).unwrap(), 64);
            key
        };
        let old = get(Caller::Room("one".into())).await;
        assert!(get(launch("one", 11)).await == old);
        assert!(get(launch("two", 12)).await != old);
        assert!(get(launch("one", 13)).await == old);
        assert_eq!(store.apps().unwrap().len(), 2);
    }

    #[tokio::test]
    async fn a_bad_caller_or_output_never_reaches_keys() {
        use rustix::fs::{CWD, Mode, mkfifoat};
        use std::fs::OpenOptions;
        let (asked, heard) = mpsc::channel();
        let keys: Keys = Arc::new(move |_| {
            asked.send(()).unwrap();
            Ok(Zeroizing::new(vec![0; 64]))
        });
        let refused = async |caller: Caller, fd| {
            assert_eq!(
                give(&caller, fd, keys.clone(), Caller::live).await.0,
                ended().0
            );
        };
        let (read, write) = pair();
        refused(Caller::Outside, write).await;
        let (_held, write) = pair();
        refused(launch("one", 1), write).await;
        let room = || Caller::Room("one".into());
        refused(room(), read).await;
        refused(room(), tempfile::tempfile().unwrap().into()).await;
        let folder = tempfile::tempdir().unwrap();
        let fifo = folder.path().join("named");
        mkfifoat(CWD, &fifo, Mode::RUSR | Mode::WUSR).unwrap();
        let _reader = OpenOptions::new()
            .read(true)
            .write(true)
            .open(&fifo)
            .unwrap();
        refused(
            room(),
            OpenOptions::new().write(true).open(&fifo).unwrap().into(),
        )
        .await;
        assert!(heard.try_recv().is_err());
    }

    #[tokio::test]
    async fn the_launch_must_match_after_lookup_and_at_the_write() {
        for lost_at in [2, 3] {
            let (read, write) = pair();
            let caller = launch("one", 1);
            let keys: Keys = Arc::new(|_| Ok(Zeroizing::new(vec![0; 64])));
            let checks = Cell::new(0);
            let reply = give(&caller, write, keys, |caller| {
                checks.set(checks.get() + 1);
                let now = if checks.get() < lost_at { 1 } else { 2 };
                matches!(caller, Caller::Managed(who, _) if who.group == now)
            })
            .await;
            assert_eq!(checks.get(), lost_at);
            assert_eq!(reply.0, ended().0);
            assert_eq!(rustix::io::read(&read, &mut [0; 1]).unwrap(), 0);
        }
    }

    #[tokio::test]
    async fn a_full_pipe_gets_no_key_after_the_deadline() {
        let (read, write) = pair();
        let mut filled = 0;
        loop {
            match rustix::io::write(&write, &[0; 4096]) {
                Ok(n) => filled += n,
                Err(rustix::io::Errno::AGAIN) => break,
                Err(error) => panic!("{error}"),
            }
        }
        let keys: Keys = Arc::new(|_| Ok(Zeroizing::new(vec![1; 64])));
        let caller = launch("one", 1);
        let start = Instant::now();
        let reply = timeout(PATIENCE * 2, give(&caller, write, keys, |_| true))
            .await
            .unwrap();
        assert_eq!(reply.0, ended().0);
        assert!(start.elapsed() >= PATIENCE);
        let mut bytes = vec![0; filled];
        assert_eq!(rustix::io::read(&read, &mut bytes[..]).unwrap(), filled);
        assert_eq!(rustix::io::read(&read, &mut [0; 1]).unwrap(), 0);
    }

    #[tokio::test]
    async fn cancellation_closes_the_pipe_while_keys_is_still_waiting() {
        let (read, write) = pair();
        let started = Arc::new(Notify::new());
        let signal = started.clone();
        let (release, wait) = mpsc::channel();
        let wait = Mutex::new(wait);
        let keys: Keys = Arc::new(move |_| {
            signal.notify_one();
            wait.lock().unwrap().recv_timeout(PATIENCE).unwrap();
            Ok(Zeroizing::new(vec![0; 64]))
        });
        let caller = launch("one", 1);
        tokio::select! {
            _ = give(&caller, write, keys, |_| true) => panic!("keys is still waiting"),
            ready = timeout(PATIENCE, started.notified()) => ready.unwrap(),
        }
        assert_eq!(rustix::io::read(&read, &mut [0; 1]).unwrap(), 0);
        release.send(()).unwrap();
    }
}
