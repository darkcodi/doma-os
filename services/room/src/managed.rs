//! A trusted launcher experiment, never selected by a session or an app.
//! See docs/PERMISSIONS_WITHOUT_ROOMS.md. Use on the network broker's LocalSet.

mod capture;
mod client;
pub use client::owner_client;
mod desktop;
pub use desktop::SessionDisplay;
mod exit;
mod launch;
pub use launch::FirstXdg;
mod login;
pub use login::Login;
mod start;
pub use start::{Launcher, Opening, Outcome, ProfileGuest, XdgProfile};
#[cfg(feature = "downloaded-proof")]
mod package;
#[cfg(feature = "downloaded-proof")]
pub use package::read_package;

use crate::gate::{Held, RoomGate};
use anyhow::{Result, bail, ensure};
use doma_bus::PermissionsProxy;
use doma_launch_proof::{Identity, group::Group, picker};
use doma_permissions::{App, Everywhere, Gate, May, Source, Started};
use doma_protected::projects::{Access, Projects};
use doma_room_net::shared::{Network, Queue, Registration, Routes, mark};
use futures_util::StreamExt;
use std::fs::{self, File};
use std::io;
use std::net::IpAddr;
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::{fs::PermissionsExt, net::UnixListener as Listener};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::net::UnixListener;
use tokio::sync::Notify;
use tokio::time::timeout;

const LIMIT: Duration = Duration::from_secs(5);

mod grants;
mod marks;
pub mod network;
mod pair;
mod reads;

/// The service already authenticated this launcher's connection at Start.
/// A run ID supplied on a client socket must never be used here.
pub struct Live {
    who: Identity,
    service: PermissionsProxy<'static>,
    origin: Option<start::Origin>,
    answers: Arc<RoomGate>,
    gate: Arc<dyn Gate>,
    network: Rc<Network>,
    display: Option<doma_launch_proof::launch::Display>,
    build: Option<Listener>,
    ssh: Option<Listener>,
    capture: Option<capture::Capture>,
    refresh_requested: Notify,
}

fn check(id: &str, app: &App) -> Result<()> {
    ensure!(
        id == app.app
            && doma_permissions::is_app(id)
            && app.source == Source::of(id)
            && app.decided
            && !app.everything
            && app.from_before.is_none()
            && !app.files.iter().any(|rule| rule.may == May::EmptyFolder),
        "This app still needs its room."
    );
    Ok(())
}

// Do not leave a grant behind on a held inode, even if it was renamed.
// Picking a project or remembering a Yes may add rights. Ending the
// launch on an uncertain network change also stops one-time connections.
fn revoked((old, all): &(App, Everywhere), (new, now): &(App, Everywhere)) -> bool {
    old.needs_restart(new) || !grants::kept(old, new) || all.closed_folders != now.closed_folders
}

#[derive(Debug, PartialEq, Eq)]
pub enum End {
    Finished,
    Revoked,
}

impl Live {
    pub fn new(who: &Identity, service: PermissionsProxy<'static>, start: Started) -> Result<Self> {
        ensure!(
            who.group != 0 && start.start && !start.run.is_empty(),
            "The app did not start."
        );
        check(&who.app, &start.app)?;
        let answers = RoomGate::snapshot(service.clone(), start.run, start.app, start.everywhere);
        let gate: Arc<dyn Gate> = Arc::new(Held(answers.clone()));
        let network = Rc::new(Network::new(who.group, gate.clone(), LIMIT)?);
        Ok(Self {
            who: who.clone(),
            service,
            origin: None,
            answers,
            gate,
            network,
            display: None,
            build: None,
            ssh: None,
            capture: None,
            refresh_requested: Notify::new(),
        })
    }

    pub fn network(&self) -> &Network {
        &self.network
    }

    /// The offline Firefox check runs the browser under a separate guest
    /// account. Attach its network before starting any process in the group.
    pub fn browser_network<'a>(
        &self,
        group: &Group,
        routes: &'a Routes,
    ) -> Result<(OwnedFd, Registration<'a>)> {
        ensure!(
            group.identity() == &self.who && crate::keys::BROWSERS.contains(&self.who.app.as_str())
        );
        ensure!(group.events()?.empty()?);
        let mark = marks::allocate()?;
        let link = mark::attach(&File::open(group.folder())?, mark)?;
        Ok((link, routes.register(mark, self.network.clone())?))
    }

    pub fn answers(&self) -> tokio::sync::watch::Receiver<(App, Everywhere)> {
        self.answers.answers()
    }

    pub fn gate(&self) -> Arc<dyn Gate> {
        self.gate.clone()
    }

    /// Subscribe first, then reread. Missing service or malformed answers
    /// are terminal. No old answer can authorize another managed launch.
    async fn refresh(&self) -> Result<()> {
        ensure!(
            timeout(LIMIT, self.answers.read_again(&self.who.app)).await?,
            "Lost the answers."
        );
        check(&self.who.app, &self.answers.answers().borrow().0)
    }

    pub async fn supervise(&self, work: impl Future<Output = Result<()>>) -> Result<End> {
        let result = self
            .watch(async { work.await.map(|()| End::Finished) })
            .await;
        self.network.stop();
        result
    }

    async fn watch(&self, work: impl Future<Output = Result<End>>) -> Result<End> {
        if let Some(origin) = &self.origin {
            tokio::select! {
                biased;
                _ = origin.lost() => bail!("The permission service changed."),
                result = self.watch_answers(work) => result,
            }
        } else {
            self.watch_answers(work).await
        }
    }

    async fn watch_answers(&self, work: impl Future<Output = Result<End>>) -> Result<End> {
        let owners = if self.service.inner().connection().is_bus() {
            let mut names = self.service.inner().receive_owner_changed().await?;
            futures_util::future::Either::Left(async move {
                names.next().await;
            })
        } else {
            ensure!(matches!(self.origin, Some(start::Origin::Owner(_))));
            futures_util::future::Either::Right(std::future::pending())
        };
        tokio::pin!(owners);
        let mut changes = client::changes(&self.service).await?;
        let now = self.answers.answers();
        let mut before = now.borrow().clone();
        self.refresh().await?;
        let work = self.with_clipboard(self.with_capture_guard(work));
        tokio::pin!(work);
        loop {
            {
                let after = now.borrow();
                if revoked(&before, &after) {
                    return Ok(End::Revoked);
                }
                before.clone_from(&after);
            }
            tokio::select! {
                biased;
                _ = &mut owners => bail!("The permission service changed."),
                _ = self.refresh_requested.notified() => self.refresh().await?,
                event = changes.next() => {
                    let Some(event) = event else { bail!("Lost permission changes.") };
                    let app = event?;
                    if app.is_empty() || app == self.who.app {
                        self.refresh().await?;
                    }
                }
                done = &mut work => return done,
            }
        }
    }

    /// The trusted launcher keeps a duplicate of the private listener
    /// served by the owner with builds::serve_managed. No app-supplied
    /// path or process ID chooses which listener the kernel permits.
    pub fn with_builds(mut self, group: &Group, listener: Listener) -> Result<Self> {
        ensure!(self.who == *group.identity() && self.build.is_none());
        ensure!(rustix::process::geteuid().is_root());
        self.build = Some(listener);
        Ok(self)
    }

    /// Only for the supervised proof with a matching Doma Keys service.
    /// Its trusted listener creator supplies the SSH agent descriptor.
    /// Never discover an agent from the owner's session or the app.
    pub fn with_ssh_agent(mut self, group: &Group, listener: Listener) -> Result<Self> {
        ensure!(self.who == *group.identity() && self.ssh.is_none());
        ensure!(rustix::process::geteuid().is_root());
        self.ssh = Some(listener);
        Ok(self)
    }
}

/// One launch in a private network namespace. Install nftables without
/// bypass there before admitting a process. The trusted session supplies
/// its portal's pidfd separately, never through a picker connection.
pub struct Broker {
    group: Group,
    // Keep the exclusive profile lock through group teardown, including
    // cancellation and descendants outliving the original program.
    profile: std::sync::OnceLock<crate::workflow::profile::Staged>,
    #[cfg(feature = "downloaded-proof")]
    package: std::sync::OnceLock<package::Package>,
    mark: u32,
    browser: bool,
    _mark: OwnedFd,
    projects: Arc<Policy<Projects>>,
    reads: Vec<doma_protected::projects::ReadFolder>,
    picker: UnixListener,
    _bound: Bound,
    portal: OwnedFd,
    home: PathBuf,
}

// A cancelled picker may still be reading a request on a blocking thread.
// Retire its access under the same lock used for each grant.
struct Policy<T>(Mutex<Option<T>>);

impl<T> Policy<T> {
    fn new(value: T) -> Arc<Self> {
        Arc::new(Self(Mutex::new(Some(value))))
    }

    fn with<R, E: From<io::Error>>(
        &self,
        use_policy: impl FnOnce(&mut T) -> Result<R, E>,
    ) -> Result<R, E> {
        let mut held = self.0.lock().unwrap();
        use_policy(
            held.as_mut()
                .ok_or_else(|| io::Error::from(io::ErrorKind::BrokenPipe))?,
        )
    }

    fn retire(&self) -> T {
        self.0.lock().unwrap().take().unwrap()
    }
}

#[test]
fn an_unfinished_picker_cannot_keep_or_change_the_retired_policy() -> io::Result<()> {
    let broker = Policy::new(vec!["first"]);
    let picker = broker.clone();
    let pick = |path| {
        picker.with(|grants| -> io::Result<()> {
            grants.push(path);
            Ok(())
        })
    };
    pick("second")?;
    let grants = broker.retire();
    assert_eq!(pick("late").unwrap_err().kind(), io::ErrorKind::BrokenPipe);
    assert_eq!(grants, ["first", "second"]);
    Ok(())
}

struct Bound(PathBuf);
impl Drop for Bound {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

impl Broker {
    pub fn install(group: Group, portal: OwnedFd, home: PathBuf) -> Result<Self> {
        Self::marked(group, portal, home, false)
    }

    fn marked(group: Group, portal: OwnedFd, home: PathBuf, browser: bool) -> Result<Self> {
        picker::verify_portal(portal.as_fd(), group.owner())?;
        ensure!(home.is_absolute());
        ensure!(group.events()?.empty()?);
        let mark = marks::allocate()?;
        let link = mark::attach(&File::open(group.folder())?, mark)?;
        let id = group.identity().group;
        let path = picker::socket(id);
        let picker = UnixListener::bind(&path)?;
        let bound = Bound(path);
        fs::set_permissions(&bound.0, fs::Permissions::from_mode(0o622))?;
        let projects = Policy::new(Projects::start(id)?);
        Ok(Self {
            group,
            profile: std::sync::OnceLock::new(),
            #[cfg(feature = "downloaded-proof")]
            package: std::sync::OnceLock::new(),
            mark,
            browser,
            _mark: link,
            projects,
            reads: Vec::new(),
            picker,
            _bound: bound,
            portal,
            home,
        })
    }

    pub fn group(&self) -> &Group {
        &self.group
    }

    /// Register the mark attached at installation for this launch only.
    pub fn register_network<'a>(
        &self,
        live: &Live,
        routes: &'a Routes,
    ) -> Result<Registration<'a>> {
        ensure!(self.group.identity() == &live.who);
        Ok(routes.register(self.mark, live.network.clone())?)
    }

    /// The isolated guest holds the synthetic or signed probe's pidfd
    /// across both handshakes.
    #[cfg(feature = "nested-proof")]
    pub fn map_probe<'a>(
        &self,
        member: std::os::fd::BorrowedFd<'a>,
    ) -> Result<doma_protected::projects::MapProbe<'a>> {
        ensure!(doma_launch_proof::registered(member)?.as_ref() == Some(self.group.identity()));
        let probe = self
            .projects
            .with(|projects| projects.guest_maps(member, self.group.owner()))?;
        ensure!(doma_launch_proof::registered(member)?.as_ref() == Some(self.group.identity()));
        Ok(probe)
    }

    #[cfg(feature = "nested-proof")]
    pub fn zygote_maps<'a>(
        &self,
        member: std::os::fd::BorrowedFd<'a>,
        token: doma_protected::projects::Zygote<'_>,
    ) -> Result<doma_protected::projects::MapProbe<'a>> {
        ensure!(doma_launch_proof::registered(member)?.as_ref() == Some(self.group.identity()));
        let maps = self
            .projects
            .with(|projects| projects.zygote_maps(member, self.group.owner(), token))?;
        ensure!(doma_launch_proof::registered(member)?.as_ref() == Some(self.group.identity()));
        Ok(maps)
    }

    async fn picks(&self, live: &Live) -> Result<()> {
        loop {
            let (stream, _) = self.picker.accept().await?;
            let stream = stream.into_std()?;
            stream.set_nonblocking(false)?;
            let member = self.group.member()?;
            let portal = self.portal.try_clone()?;
            let owner = self.group.owner();
            let who = live.who.clone();
            let gate = live.gate.clone();
            let projects = self.projects.clone();
            let home = self.home.clone();
            // Chosen has returned to the portal. Don't depend on the order
            // in which D-Bus and the new Unix connection became readable.
            let mut fresh = live.answers();
            live.refresh_requested.notify_one();
            fresh.changed().await?;
            let outcome = tokio::task::spawn_blocking(move || {
                picker::serve(
                    &stream,
                    portal.as_fd(),
                    owner,
                    member.as_fd(),
                    &who,
                    |path, access| {
                        let mode = match access {
                            picker::Access::Read => Access::Read,
                            picker::Access::Change => Access::Change,
                        };
                        projects.with(|active| active.pick(&*gate, &home, path, mode))
                    },
                )
            })
            .await?;
            if let Err(error) = outcome {
                tracing::debug!("The picker request was refused: {error}");
            }
        }
    }

    pub async fn run<F, R>(
        &self,
        live: &Live,
        queue: Queue,
        lookup: F,
        work: impl Future<Output = Result<()>>,
    ) -> Result<End>
    where
        F: Fn(String) -> R + Clone + 'static,
        R: Future<Output = io::Result<Vec<IpAddr>>> + 'static,
    {
        queue
            .during(lookup, async |routes| self.run_in(live, routes, work).await)
            .await
    }

    /// Register one independent launch for the duration of its supervised
    /// run. Other apps and sign-in pairs can share these routes concurrently.
    pub async fn run_in(
        &self,
        live: &Live,
        routes: &Routes,
        work: impl Future<Output = Result<()>>,
    ) -> Result<End> {
        ensure!(self.group.identity() == &live.who);
        let mut running = pair::Running::new([(self, live)]);
        let _registration = self.register_network(live, routes)?;
        let result = live.supervise(self.with_files(live, work)).await;
        // Stop even children which have outlived the original process.
        running.stop()?;
        live.answers.tell_used().await;
        result
    }

    /// Reap first. The kernel checks that this exact group is empty before
    /// removing the pinned policies.
    pub fn finish(self) -> Result<()> {
        self.projects.retire().finish(self.group.folder())?;
        Ok(())
    }
}
