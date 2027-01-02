//! The way from a room to the build server that the owner has chosen.
//!
//! The Cargo of Doma finds [`SOCKET`] in the room. Each build is one connection, and whoever may start `cargo` may build. Then
//! `doma-build-server for-room` gets the connection, a process of its own outside. It never takes a path or an address from the room, and
//! the compiler runs behind the wall of the build server. See `services/build-server/src/channel.rs`.

use crate::{Extras, INSIDE, Room};
use anyhow::{Context, Result};
use doma_launch_proof::{Identity, registered};
use doma_permissions::{App, Everywhere, From, Gate, Kind, Level, Request, Verdict};
use std::os::fd::{AsFd, OwnedFd};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use tokio::io::AsyncWriteExt;
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::{Semaphore, watch};
use tokio::task::JoinHandle;

/// In [`Room::folder`] and in [`INSIDE`].
pub const SOCKET: &str = "build.sock";
/// So many at once.
const MOST: usize = 16;
/// For the launcher, as in `channel.rs`.
const REFUSED: u8 = 2;

/// Answers until it goes, and the builds go with it.
pub struct Builds(JoinHandle<()>);

impl Drop for Builds {
    fn drop(&mut self) {
        self.0.abort();
    }
}

pub struct Desk {
    pub app: String,
    /// What people call the app.
    pub name: String,
    pub gate: Arc<dyn Gate>,
    pub now: watch::Receiver<(App, Everywhere)>,
    /// The program `doma-build-server`.
    pub server: PathBuf,
}

/// Before the room is made.
pub fn open(room: &Room, extras: &mut Extras) -> Result<Builds> {
    let socket = room.folder.join(SOCKET);
    let _ = std::fs::remove_file(&socket);
    let listener = UnixListener::bind(&socket)
        .with_context(|| format!("The socket {} can't be made", socket.display()))?;
    extras.write(&socket, Path::new(INSIDE).join(SOCKET));
    let desk = Desk {
        app: room.app.clone(),
        name: room.name.clone(),
        gate: room.gate.clone(),
        now: room.now.clone(),
        server: doma_beside::program()?.with_file_name("doma-build-server"),
    };
    Ok(serve(listener, desk))
}

pub fn serve(listener: UnixListener, desk: Desk) -> Builds {
    serve_for(listener, desk, None)
}

/// The launcher owns the socket and supplies a verified launch. A live member
/// of that same group must be at the other end, even after a delayed answer.
/// The owner runs this side. Never spawn the build backend as the root launcher.
#[cfg(feature = "workflow-proof")]
pub fn serve_managed(listener: UnixListener, desk: Desk, who: Identity) -> Result<Builds> {
    anyhow::ensure!(owner().is_some(), "The owner must run the build service.");
    anyhow::ensure!(
        who.group != 0 && who.app == desk.app && desk.offline(Some(&who)).is_some(),
        "No answers for this launch."
    );
    Ok(serve_for(listener, desk, Some(who)))
}

fn build_user(real: u32, effective: u32) -> Option<u32> {
    (real != 0 && real == effective).then_some(real)
}

fn owner() -> Option<u32> {
    use rustix::process::{geteuid, getuid};
    build_user(getuid().as_raw(), geteuid().as_raw())
}

fn serve_for(listener: UnixListener, desk: Desk, who: Option<Identity>) -> Builds {
    Builds(tokio::spawn(async move {
        let desk = Arc::new(desk);
        let places = Arc::new(Semaphore::new(MOST));
        // All of them end with this task.
        let mut builds = tokio::task::JoinSet::new();
        loop {
            tokio::select! {
                Ok((line, _)) = listener.accept() => {
                    let Ok(place) = places.clone().try_acquire_owned() else {
                        continue;
                    };
                    let desk = desk.clone();
                    let who = who.clone();
                    builds.spawn(async move {
                        if let Err(e) = desk.build(line, who.as_ref()).await {
                            tracing::error!("{} can't use the build server: {e:#}", desk.name);
                        }
                        drop(place);
                    });
                }
                Some(_) = builds.join_next() => {}
                else => break,
            }
        }
    }))
}

impl Desk {
    /// None when this is no longer a copy of the managed app's answers.
    fn offline(&self, who: Option<&Identity>) -> Option<bool> {
        let app = &self.now.borrow().0;
        if let Some(who) = who
            && (app.app != who.app || app.everything || self.now.has_changed().is_err())
        {
            return None;
        }
        Some(!goes_everywhere(app))
    }

    async fn build(&self, mut line: UnixStream, who: Option<&Identity>) -> Result<()> {
        let caller = who.map(|_| doma_who::other_end(line.as_fd()));
        let verified = || match &caller {
            None => true, // The ordinary room has a private socket.
            Some(Ok(peer)) => {
                line.peer_cred()
                    .is_ok_and(|cred| owner() == Some(cred.uid()))
                    && matches!(registered(peer.as_fd()), Ok(Some(ref identity)) if Some(identity) == who)
            }
            Some(Err(_)) => false,
        };
        if !verified() || self.offline(who).is_none() {
            return Ok(line.write_all(&[REFUSED]).await?);
        }
        // The same right as for starting it, so nobody is asked about one command twice.
        let request = Request::Program {
            program: "cargo".into(),
            from: From::YourApps,
            command: "cargo".into(),
        };
        if self.gate.may(request.clone()).await != Verdict::Yes
            || !verified()
            || who.is_some()
                && matches!(self.gate.peek(&request), Verdict::No | Verdict::EmptyFolder)
        {
            return Ok(line.write_all(&[REFUSED]).await?);
        }
        let Some(offline) = self.offline(who) else {
            return Ok(line.write_all(&[REFUSED]).await?);
        };
        let line = line.into_std()?;
        line.set_nonblocking(false)?;
        let mut command = tokio::process::Command::new(&self.server);
        command
            .args(["for-room", "--app", &self.app, "--name", &self.name])
            .current_dir("/")
            .stdin(OwnedFd::from(line))
            .stdout(Stdio::null())
            .kill_on_drop(true);
        if offline {
            command.arg("--offline");
        }
        let mut build = command
            .spawn()
            .with_context(|| format!("{} can't start", self.server.display()))?;
        // It has the line now. What is left of it here would keep the other end waiting.
        drop(command);
        build.wait().await?;
        Ok(())
    }
}

/// The build server gets dependencies from every address that a project names, also from one at home. Nobody is asked about those, so it
/// only does that for an app that needs no question for any of them.
fn goes_everywhere(app: &App) -> bool {
    [Kind::Internet, Kind::Home]
        .iter()
        .all(|kind| app.level(*kind) == Level::Yes)
        && (app.everything
            || app
                .addresses
                .iter()
                .chain(&app.at_home)
                .all(|one| one.allow))
}

#[cfg(test)]
mod tests {
    use super::*;
    use doma_permissions::Address;

    #[test]
    fn managed_builds_require_an_unprivileged_owner() {
        for ids in [(0, 0), (0, 1000), (1000, 0), (1000, 1001)] {
            assert_eq!(build_user(ids.0, ids.1), None);
        }
        assert_eq!(build_user(1000, 1000), Some(1000));
    }

    #[test]
    fn only_an_app_that_may_go_everywhere_has_something_downloaded() {
        let mut app = App::default();
        assert!(!goes_everywhere(&app));
        app.levels.insert(Kind::Internet, Level::Yes);
        assert!(!goes_everywhere(&app), "a device at home is left");
        app.levels.insert(Kind::Home, Level::Yes);
        assert!(goes_everywhere(&app));
        app.addresses.push(Address {
            address: "example.org".into(),
            allow: false,
            last_used: None,
            until_closed: false,
        });
        assert!(!goes_everywhere(&app));
    }
}
