//! A private network that exists only in memory.

use super::{
    Computer, Device, Exit, OWN_SERVER, Offer, Person, Sort, Status, Tailscale, TailscaleState,
    has_no_place, is_an_exit_node, no_exit_node, no_such_device, nobody_signed_in, not_connected,
    not_running, only_disconnected, ran_out, sendable, server_unreachable, settle, sort,
    takes_no_files, unfinished, uses_an_exit_node,
};
use crate::fake::{Script, Stage};
use crate::{Error, Result};
use jiff::Timestamp;
use rustix::fs::inotify::{self, CreateFlags, WatchFlags};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use tokio::sync::{Notify, watch};

/// The computer `thinkpad` of Ana, connected to a network with five other devices: her computers `desktop` and `macbook`, her
/// phone `pixel`, the server `harbor`, which offers itself as an exit node, and `attic` of Mira, which is offline. Their IDs are
/// `n-desktop` and so on.
#[derive(Debug)]
pub struct FakeTailscale {
    stage: Stage<TailscaleState>,
    world: Mutex<World>,
    arrived: Notify,
}

#[derive(Debug, Default)]
struct World {
    /// New computers wait until an admin has let them in.
    approval: bool,
    /// Offers of an exit node count without an admin.
    exit_allowed: bool,
    sent: Vec<(String, String)>,
    /// Files from other devices that nobody has put anywhere yet: names and contents.
    waiting: VecDeque<(String, Vec<u8>)>,
    /// Those that had no place. They are tried again when the next one comes.
    stuck: Vec<(String, Vec<u8>)>,
    /// The state from before the service stopped.
    before: Option<TailscaleState>,
    /// See [`FakeTailscale::following`].
    folder: Option<PathBuf>,
}

const PAGE: &str = "https://login.tailscale.com/a/1f0e2d3c4b5a";
const NETWORK: &str = "olive-heron.ts.net";
const ARRIVES: &str = "arrives";

/// Everything that is there once Ana has signed in.
fn signed_in(before: &TailscaleState) -> TailscaleState {
    let time = |text: &str| text.parse::<Timestamp>().ok();
    let device = |name: &str, system: &str, sort, last| Device {
        id: format!("n-{name}"),
        name: name.into(),
        full_name: format!("{name}.{NETWORK}"),
        address: Some([100, 92, 14, last].into()),
        sort,
        system: system.into(),
        online: true,
        seen: None,
        mine: true,
        owner: Some("Ana Costa".into()),
        exit: false,
        files: true,
    };
    let mut devices = vec![
        device("desktop", "Linux", Sort::Computer, 2),
        device("macbook", "macOS", Sort::Computer, 3),
        device("pixel", "Android", Sort::Phone, 4),
        Device {
            mine: false,
            owner: None,
            exit: true,
            files: false,
            ..device("harbor", "Linux", Sort::Computer, 5)
        },
        Device {
            online: false,
            seen: time("2026-12-20T18:40:00Z"),
            mine: false,
            owner: Some("Mira Lind".into()),
            files: false,
            ..device("attic", "Windows", Sort::Computer, 6)
        },
    ];
    sort(&mut devices);
    TailscaleState {
        available: true,
        status: Status::On,
        network: Some("example.org".into()),
        person: Some(Person {
            name: "Ana Costa".into(),
            login: "ana@example.org".into(),
        }),
        computer: Some(Computer {
            name: "thinkpad".into(),
            full_name: format!("thinkpad.{NETWORK}"),
            address: Some([100, 92, 14, 1].into()),
            until: time("2027-05-14T09:30:00Z"),
        }),
        names: true,
        devices,
        problems: Vec::new(),
        ..before.clone()
    }
}

fn signed_out() -> TailscaleState {
    TailscaleState {
        available: true,
        incoming: true,
        ..TailscaleState::default()
    }
}

/// What follows from the rest: without a connection there are no devices, and an exit node only works while it is online.
fn follow(state: &mut TailscaleState) {
    if state.status != Status::On {
        state.devices.clear();
    }
    sort(&mut state.devices);
    let works = |id: &str| state.device(id).is_some_and(|d| d.online && d.exit);
    let works = state.exit.as_ref().is_some_and(|exit| works(&exit.id));
    if let Some(exit) = &mut state.exit {
        exit.works = works;
    }
}

impl Default for FakeTailscale {
    fn default() -> FakeTailscale {
        FakeTailscale::new()
    }
}

impl FakeTailscale {
    pub fn new() -> FakeTailscale {
        FakeTailscale::with(signed_in(&signed_out()))
    }

    /// Tailscale runs, and nobody has signed in yet. [`signed_in`](FakeTailscale::signed_in) leads to the same network.
    pub fn signed_out() -> FakeTailscale {
        FakeTailscale::with(signed_out())
    }

    /// The switch is off, so nothing runs. [`start`](FakeTailscale::start) turns it on, and nobody has signed in then.
    pub fn absent() -> FakeTailscale {
        FakeTailscale::with(TailscaleState::default())
    }

    /// In any other state, such as for a picture.
    pub fn with(state: TailscaleState) -> FakeTailscale {
        FakeTailscale {
            stage: Stage::new(state),
            world: Mutex::default(),
            arrived: Notify::new(),
        }
    }

    /// The network of a virtual screen, the same for all of its programs. Ana is connected as long as there is a folder
    /// `arrives` in this one, and Tailscale is off without it. A file that is moved into `arrives` comes from another device.
    /// What is sent to the device `desktop` is in `sent/desktop`.
    pub fn following(folder: impl Into<PathBuf>) -> std::io::Result<Arc<FakeTailscale>> {
        let folder = folder.into();
        std::fs::create_dir_all(&folder)?;
        let watched = inotify::init(CreateFlags::CLOEXEC)?;
        let flags = WatchFlags::CREATE | WatchFlags::DELETE | WatchFlags::MOVE;
        inotify::add_watch(&watched, &folder, flags | WatchFlags::ONLYDIR)?;
        let tailscale = Arc::new(FakeTailscale::absent());
        tailscale.world().folder = Some(folder.clone());
        let look = move |tailscale: &FakeTailscale, watched: &std::os::fd::OwnedFd| {
            let arrives = folder.join(ARRIVES);
            let flags = WatchFlags::CLOSE_WRITE | WatchFlags::MOVED_TO | WatchFlags::ONLYDIR;
            let there = inotify::add_watch(watched, &arrives, flags).is_ok();
            if there != tailscale.stage.state.borrow().available {
                tailscale.change(|state| {
                    *state = match there {
                        true => signed_in(&signed_out()),
                        false => TailscaleState::default(),
                    };
                });
            }
            tailscale.arrived.notify_one();
        };
        look(&tailscale, &watched);
        let follower = Arc::downgrade(&tailscale);
        std::thread::Builder::new()
            .name("fake-tailscale".into())
            .spawn(move || {
                let mut buffer = [std::mem::MaybeUninit::uninit(); 4096];
                let mut reader = inotify::Reader::new(&watched, &mut buffer);
                while reader.next().is_ok() {
                    let Some(tailscale) = follower.upgrade() else {
                        return;
                    };
                    look(&tailscale, &watched);
                }
            })?;
        Ok(tailscale)
    }

    /// Takes what has arrived in the folder. Only the program that receives does that.
    fn collect(&self) {
        let mut world = self.world();
        let Some(folder) = world.folder.clone() else {
            return;
        };
        let there = std::fs::read_dir(folder.join(ARRIVES));
        let mut files: Vec<PathBuf> = there
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .collect();
        files.sort();
        for file in files {
            // One without anything in it is still being written.
            let content = std::fs::read(&file).unwrap_or_default();
            if !content.is_empty() && std::fs::remove_file(&file).is_ok() {
                let name = file.file_name().unwrap_or_default().to_string_lossy();
                let stuck = std::mem::take(&mut world.stuck);
                world.waiting.extend(stuck);
                world.waiting.push_back((name.into_owned(), content));
            }
        }
    }

    /// How long a request waits for an answer that never comes.
    pub fn patience(mut self, patience: Duration) -> FakeTailscale {
        self.stage.patience = patience;
        self
    }

    pub fn script(&self) -> &Script {
        &self.stage.script
    }

    /// Changes anything about the network that none of the others here does.
    pub fn change(&self, change: impl FnOnce(&mut TailscaleState)) {
        self.stage.change(|state| {
            change(state);
            follow(state);
        });
    }

    /// The person has signed in on the web page.
    pub fn signed_in(&self) {
        let approval = self.world().approval;
        self.change(|state| {
            *state = signed_in(state);
            if approval {
                state.status = Status::Approval;
            }
        });
    }

    /// Whether new computers in this network wait for an admin.
    pub fn wants_approval(&self, on: bool) {
        self.world().approval = on;
    }

    /// An admin lets this computer in, or allows it as an exit node.
    pub fn approve(&self) {
        self.world().exit_allowed = true;
        self.change(|state| {
            if state.status == Status::Approval {
                *state = signed_in(state);
            }
            if state.offer == Offer::Waiting {
                state.offer = Offer::Yes;
            }
        });
    }

    /// The sign-in runs out.
    pub fn expire(&self) {
        self.change(|state| state.status = Status::Expired);
    }

    /// Whether the server of the network can be reached.
    pub fn reachable(&self, on: bool) {
        self.change(|state| state.unreachable = !on);
    }

    /// A device is switched on or off.
    pub fn online(&self, id: &str, on: bool) {
        self.change(|state| {
            for device in state.devices.iter_mut().filter(|device| device.id == id) {
                device.online = on;
                device.seen = (!on).then(Timestamp::now);
                device.files = on && device.mine;
            }
        });
    }

    /// Another device sends a file.
    pub fn arrives(&self, name: &str, content: &[u8]) {
        let mut world = self.world();
        let stuck = std::mem::take(&mut world.stuck);
        world.waiting.extend(stuck);
        world.waiting.push_back((name.into(), content.into()));
        self.arrived.notify_one();
    }

    /// Every file that was sent: the ID of the device and the name.
    pub fn sent(&self) -> Vec<(String, String)> {
        self.world().sent.clone()
    }

    /// tailscaled ends. What was chosen is still there after [`start`](FakeTailscale::start).
    pub fn stop(&self) {
        let before = self.stage.state.borrow().clone();
        if before.available {
            self.world().before = Some(before);
        }
        self.change(|state| *state = TailscaleState::default());
    }

    pub fn start(&self) {
        let before = self.world().before.take();
        self.change(|state| {
            if !state.available {
                *state = before.unwrap_or_else(signed_out);
            }
        });
    }

    fn world(&self) -> MutexGuard<'_, World> {
        self.world.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Notes a request, does what the script says, and gives the state for it to decide.
    async fn turn(&self, call: String) -> Result<TailscaleState> {
        self.stage.turn(call).await?;
        let state = self.stage.state.borrow().clone();
        state.available.then_some(state).ok_or_else(not_running)
    }
}

fn has_signed_in(state: &TailscaleState) -> Result<()> {
    match state.status {
        Status::SignedOut | Status::SigningIn { .. } => Err(nobody_signed_in()),
        Status::Expired => Err(ran_out()),
        _ => Ok(()),
    }
}

#[async_trait::async_trait]
impl Tailscale for FakeTailscale {
    fn state(&self) -> watch::Receiver<TailscaleState> {
        self.stage.state.subscribe()
    }

    async fn sign_in(&self, server: Option<&str>) -> Result<Option<String>> {
        let state = self
            .turn(
                format!("sign-in {}", server.unwrap_or_default())
                    .trim_end()
                    .into(),
            )
            .await?;
        if state.unreachable {
            return Err(server_unreachable());
        }
        if has_signed_in(&state).is_ok() && server.is_none() {
            return Ok(None);
        }
        let server = server.map(str::to_owned).or(state.server);
        let server = server.filter(|server| server != OWN_SERVER);
        let page = match &server {
            Some(server) => format!("{}/register/1f0e2d3c4b5a", server.trim_end_matches('/')),
            None => PAGE.into(),
        };
        self.change(|state| {
            state.server = server;
            state.status = Status::SigningIn { page: page.clone() };
        });
        Ok(Some(page))
    }

    async fn sign_out(&self) -> Result<()> {
        let state = self.turn("sign-out".into()).await?;
        if state.unreachable {
            self.change(|state| {
                if has_signed_in(state).is_ok() {
                    state.status = Status::Off;
                }
            });
            return Err(only_disconnected());
        }
        self.change(|state| {
            *state = TailscaleState {
                incoming: state.incoming,
                ..signed_out()
            };
        });
        Ok(())
    }

    async fn set_connected(&self, on: bool) -> Result<()> {
        let state = self.turn(format!("set-connected {on}")).await?;
        has_signed_in(&state)?;
        match (on, &state.status) {
            (true, Status::Off) => self.change(|state| *state = signed_in(state)),
            (false, _) => self.change(|state| state.status = Status::Off),
            _ => {}
        }
        Ok(())
    }

    async fn set_exit(&self, id: Option<&str>) -> Result<()> {
        let call = format!("set-exit {}", id.unwrap_or("none"));
        let state = self.turn(call).await?;
        has_signed_in(&state)?;
        let exit = match id {
            None => None,
            Some(id) => {
                let device = state.device(id).ok_or_else(no_such_device)?;
                if !device.exit {
                    return Err(no_exit_node(&device.name));
                }
                if state.offer != Offer::No {
                    return Err(is_an_exit_node());
                }
                Some(Exit {
                    id: id.into(),
                    name: device.name.clone(),
                    works: false,
                })
            }
        };
        self.change(|state| state.exit = exit);
        Ok(())
    }

    async fn set_local_network(&self, on: bool) -> Result<()> {
        let state = self.turn(format!("set-local-network {on}")).await?;
        has_signed_in(&state)?;
        self.change(|state| state.local_network = on);
        Ok(())
    }

    async fn set_offer(&self, on: bool) -> Result<()> {
        let state = self.turn(format!("set-offer {on}")).await?;
        has_signed_in(&state)?;
        if on && state.exit.is_some() {
            return Err(uses_an_exit_node());
        }
        let allowed = self.world().exit_allowed;
        self.change(|state| {
            state.offer = match (on, allowed) {
                (false, _) => Offer::No,
                (true, false) => Offer::Waiting,
                (true, true) => Offer::Yes,
            };
        });
        Ok(())
    }

    async fn send(&self, id: &str, file: &Path, sent: &watch::Sender<u64>) -> Result<()> {
        let name = file.file_name().unwrap_or_default().to_string_lossy();
        let state = self.turn(format!("send {id} {name}")).await?;
        if state.status != Status::On {
            return Err(not_connected());
        }
        let device = state.device(id).ok_or_else(no_such_device)?;
        if !device.files {
            return Err(takes_no_files(device));
        }
        let size = sendable(file)?;
        let folder = self.world().folder.clone();
        if let Some(folder) = folder {
            let there = folder.join("sent").join(&device.name);
            std::fs::create_dir_all(&there)
                .and_then(|()| std::fs::copy(file, there.join(&*name)))
                .map_err(|e| Error::Failed(format!("{name} can't be sent: {e}")))?;
        }
        self.world().sent.push((id.into(), name.into_owned()));
        sent.send_replace(size);
        Ok(())
    }

    async fn receive(&self, folder: &Path) -> Result<PathBuf> {
        loop {
            self.collect();
            if !self.world().waiting.is_empty() {
                break;
            }
            self.arrived.notified().await;
        }
        let allowed = self.stage.turn("receive".into()).await;
        let Some((name, content)) = self.world().waiting.pop_front() else {
            return Err(Error::Busy("Another program takes the files, too.".into()));
        };
        let whole = unfinished(folder);
        let put = allowed.and_then(|()| {
            std::fs::write(&whole, &content)
                .and_then(|()| settle(&whole, folder, &name))
                .map_err(|e| has_no_place(&name, folder, &e))
        });
        if put.is_err() {
            let _ = std::fs::remove_file(&whole);
            self.world().stuck.push((name, content));
        }
        put
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Explorer sends and the taskbar receives, and a test looks at both with nothing but files.
    #[tokio::test]
    async fn the_programs_of_a_virtual_screen_share_one_network() {
        let folder = tempfile::tempdir().unwrap();
        let place = |name: &str| folder.path().join(name);
        let [explorer, taskbar] =
            [0, 1].map(|_| FakeTailscale::following(place("tailscale")).unwrap());
        assert!(!explorer.state().borrow().available);
        std::fs::create_dir(place("tailscale/arrives")).unwrap();
        let wait = Duration::from_secs(10);
        for one in [&explorer, &taskbar] {
            let mut state = one.state();
            let on = state.wait_for(|state| state.status == Status::On);
            tokio::time::timeout(wait, on).await.unwrap().unwrap();
        }

        std::fs::write(place("notes.txt"), "Hello").unwrap();
        let (sent, heard) = watch::channel(0);
        let file = place("notes.txt");
        let sending = explorer.send("n-desktop", &file, &sent);
        sending.await.unwrap();
        assert_eq!(*heard.borrow(), 5);
        let there = std::fs::read_to_string(place("tailscale/sent/desktop/notes.txt"));
        assert_eq!(there.unwrap(), "Hello");

        let received = async {
            let moves = async {
                std::fs::rename(place("notes.txt"), place("tailscale/arrives/notes.txt")).unwrap();
            };
            tokio::join!(taskbar.receive(folder.path()), moves).0
        };
        let received = tokio::time::timeout(wait, received).await.unwrap();
        assert_eq!(received.unwrap(), place("notes.txt"));

        std::fs::remove_dir(place("tailscale/arrives")).unwrap();
        let mut state = explorer.state();
        let off = state.wait_for(|state| !state.available);
        tokio::time::timeout(wait, off).await.unwrap().unwrap();
    }
}
