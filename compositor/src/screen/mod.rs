//! `doma screen`: tests and agents see and use this session.
//!
//! [`doma_screens::Server`] does the talking on `screen.sock`: it reads requests, finds the control a step means, waits, refuses
//! and answers. This module is its other half. It tells the server what is on the screen, and does what a step wants.
//!
//! | File | Job |
//! | --- | --- |
//! | `desk.rs` | Which windows there are, what is in them, what a click would hit, pictures and counters |
//! | `hand.rs`, `keys.rs` | Input as a person would make it |
//! | `apps.rs` | The trees of Doma's own programs, and whether they have handled what they were sent |
//! | `drawn.rs` | When a window last looked different |
//! | `timing.rs` | What each frame cost, while somebody measures |
//! | `watch.rs` | Watching live, from a window elsewhere |
//!
//! # Who may connect
//!
//! Only programs of the same user, and only in a headless session, which nobody sits in front of. In a window or on real
//! displays, `--allow-screen` has to be given as well. That is for test images: the owner's session never does it.
//!
//! # When a step is done
//!
//! Input goes to apps over Wayland, and nothing there says when it was handled. So Doma's own programs are asked with a `sync` on
//! `desktop.sock`. The answer comes after their tree and after the picture that shows it. An app that says nothing about itself
//! has answered when it has drawn, or after 100 ms.
//!
//! The server runs at the end of every turn of the loop, after windows have moved and displays have drawn. So whatever a step
//! waits for wakes it, and nothing is ever asked on a timer. There is one timer, for the moment when somebody has waited long
//! enough.
//!
//! # For [`crate::desktop`]
//!
//! It has the connections of `desktop.sock` and calls [`program_came`], [`program_went`], [`tree`] and [`done`].

mod apps;
mod desk;
mod drawn;
mod hand;
mod keys;
pub mod timing;
mod watch;

use std::{
    cell::{Cell, RefCell},
    collections::BTreeSet,
    os::{fd::AsFd, unix::net::UnixListener},
    time::Instant,
};

use doma_desktop::{Done, ProgramId, ToProgram};
use doma_screens::{Folders, Server, Who, protocol::Node};
use smithay::reexports::calloop::{
    Interest, Mode, PostAction, RegistrationToken,
    generic::Generic,
    timer::{TimeoutAction, Timer},
};

use crate::{
    notice::Notice,
    options::{Listen, Options},
    run::StartError,
    sockets::runtime_folder,
    state::State,
};
use apps::Apps;
use desk::Desk;
use drawn::Drawn;
use hand::Hand;
use timing::Timing;
use watch::{Status, Watchers};

/// The session manager is on `desktop.sock` like a program with windows, and has none. An old one knows none of our questions.
const SESSION: &str = "session";

/// What this module remembers.
#[derive(Default)]
pub struct Screen {
    folders: Folders,
    /// Whether this session may be seen and used at all.
    allowed: bool,
    /// Empty if nobody can connect, and while it runs.
    served: Option<Box<Served>>,
}

struct Served {
    /// Empty while it runs.
    server: Option<Server>,
    apps: Apps,
    /// The session manager, if it has started this program. Everything on this screen is started by it.
    session: Option<u32>,
    hand: Hand,
    drawn: Drawn,
    /// What frames cost, while somebody measures.
    timing: RefCell<Timing>,
    status: Status,
    watchers: Watchers,
    /// How many numbers of layers have been given away.
    next: Cell<u64>,
    /// Somebody wants to know what programs show now, so they have to be asked.
    looked: Cell<bool>,
    /// Time alone can change something then.
    wake: Cell<Option<Instant>>,
    timer: Option<(Instant, RegistrationToken)>,
}

impl Served {
    fn wake_at(&self, time: Instant) {
        let sooner = self.wake.get().map_or(time, |other| other.min(time));
        self.wake.set(Some(sooner));
    }

    /// Something was sent to whoever got the input before.
    fn sent_more(&mut self, frame: u64) {
        if let Some(sent) = &mut self.hand.sent {
            (sent.frame, sent.at) = (frame, Instant::now());
        }
        self.apps.all_have_news();
    }

    /// Sets the one timer, for the first moment at which time alone changes something.
    fn arm(&mut self, state: &State) {
        let deadline = self.server.as_ref().and_then(Server::deadline);
        let wanted = deadline.into_iter().chain(self.wake.get()).min();
        if self.timer.as_ref().map(|(time, _)| *time) == wanted {
            return;
        }
        if let Some((_, token)) = self.timer.take() {
            state.loop_handle.remove(token);
        }
        let Some(time) = wanted else { return };
        let armed = state
            .loop_handle
            .insert_source(Timer::from_deadline(time), |_, _, state| {
                // The turn that this begins does the rest.
                if let Some(served) = &mut state.screen.served {
                    served.timer = None;
                }
                TimeoutAction::Drop
            });
        match armed {
            Ok(token) => self.timer = Some((time, token)),
            Err(error) => tracing::error!("A step of doma screen lost its deadline: {error}"),
        }
    }
}

impl Screen {
    /// Whether this screen is taken over, paused or covered. For showing it.
    pub fn status(&self) -> Status {
        self.served
            .as_ref()
            .map(|served| served.status)
            .unwrap_or_default()
    }
}

pub(crate) fn start(state: &mut State, options: &Options) -> Result<(), StartError> {
    let headless = state
        .backend
        .as_ref()
        .is_some_and(|backend| backend.name() == "headless");
    state.screen.allowed = headless || options.allow_screen;
    state.screen.folders = options.screen_folders.clone();
    Ok(())
}

/// The sockets for everybody, for the owner of the screen alone, and for watching.
pub(crate) fn listen(
    state: &mut State,
    everybody: Listen,
    owner: Listen,
    watch: Listen,
) -> Result<(), StartError> {
    if matches!((&everybody, &owner), (Listen::Off, Listen::Off)) {
        return Ok(());
    }
    if !state.screen.allowed {
        tracing::warn!(
            "Nobody answers on screen.sock, because somebody could be sitting in front of this session. A test image needs \
             --allow-screen."
        );
        return Ok(());
    }
    let mut server = Server::new(state.screen.folders.clone())?;
    // The owner first, so that agents can never undo what the owner did.
    for (listen, who, name) in [
        (owner, Who::Owner, "doma/screen-owner.sock"),
        (everybody, Who::Agent, "doma/screen.sock"),
    ] {
        match listen {
            Listen::Off => {}
            Listen::Given(socket) => server.adopt(UnixListener::from(socket), who)?,
            Listen::At(path) => server.listen(&watch::folder_for(&path)?, who)?,
            Listen::Free => {
                server.listen(&watch::folder_for(&runtime_folder()?.join(name))?, who)?
            }
        }
    }
    let wakes = server
        .as_fd()
        .try_clone_to_owned()
        .map_err(|error| StartError::System(error.to_string()))?;
    // It only has to end the sleep. The server runs at the end of every turn.
    let source = Generic::new(wakes, Interest::READ, Mode::Level);
    let token = state
        .loop_handle
        .insert_source(source, |_, _, _| Ok(PostAction::Continue))
        .map_err(|error| StartError::System(error.to_string()))?;
    state.listeners.push(token);
    let watchers = Watchers::listen(state, watch);
    state.screen.served = Some(Box::new(Served {
        server: Some(server),
        apps: Apps::default(),
        session: None,
        hand: Hand::default(),
        drawn: Drawn::default(),
        timing: RefCell::default(),
        status: Status::default(),
        watchers,
        next: Cell::new(0),
        looked: Cell::new(false),
        wake: Cell::new(None),
        timer: None,
    }));
    Ok(())
}

pub(crate) fn notice(state: &mut State, notice: &Notice) {
    if let Notice::ClientLeft { .. } = notice {
        let running = state.connected_processes();
        if let Some(served) = &mut state.screen.served {
            served.drawn.keep(&running);
        }
    }
}

/// Moves every request on as far as it goes.
pub(crate) fn settled(state: &mut State) {
    let Some(mut served) = state.screen.served.take() else {
        return;
    };
    let drew = desk::count_pictures(state, &mut served);
    served.timing.get_mut().turn(&drew, state.stats.frames);
    for pid in drew {
        served.apps.drew(pid);
    }
    served.looked.set(false);
    served.wake.set(None);

    let mut desk = Desk {
        state,
        served: &mut served,
    };
    desk.run_server();
    if desk.served.looked.get() {
        desk.go_on();
    }
    if served.server.as_ref().is_some_and(Server::wants_to_quit) {
        // Not from here: everybody has to hear of it first, and that is a turn of its own.
        state.loop_handle.insert_idle(State::stop);
        state.loop_signal.wakeup();
    }
    let status = Status {
        covered: state.is_covered(),
        ..served.status
    };
    served.status = status;
    served.watchers.show(state, status);
    served.arm(state);
    state.screen.served = Some(served);
}

impl Desk<'_> {
    fn run_server(&mut self) {
        // The server gets all of the rest to look at.
        if let Some(mut server) = self.served.server.take() {
            server.dispatch(self);
            self.served.server = Some(server);
        }
    }

    /// Does what a step is waiting for: types on, or asks programs whether they are done.
    fn go_on(&mut self) {
        if self.state.unsettled() {
            // The next turn comes at once.
            return;
        }
        if self.served.hand.is_typing() && self.has_answered_so_far() {
            self.served.hand.type_on(self.state);
            self.served.sent_more(self.state.stats.frames);
            if self.state.unsettled() {
                return;
            }
        }
        let windows: Vec<(u64, u32)> = self
            .list()
            .iter()
            .filter_map(|listed| Some((listed.id, listed.pid?)))
            .collect();
        for program in self.served.apps.to_ask(&windows) {
            let Some(server) = crate::desktop::server(self.state) else {
                break;
            };
            let request = server.ask(program, |request| ToProgram::Sync { request });
            self.served.apps.asked(program, request, Instant::now());
        }
        // Finds out when time alone is enough.
        self.has_answered_so_far();
    }
}

fn with_served(state: &mut State, work: impl FnOnce(&mut State, &mut Served)) {
    if let Some(mut served) = state.screen.served.take() {
        work(state, &mut served);
        state.screen.served = Some(served);
    }
}

/// A program has said hello on `desktop.sock`.
pub(crate) fn program_came(state: &mut State, id: ProgramId, pid: u32, app: &str) {
    with_served(state, |state, served| {
        if app == SESSION {
            if rustix::process::getppid().is_some_and(|p| p.as_raw_pid().cast_unsigned() == pid) {
                served.session = Some(pid);
            }
            return;
        }
        served.apps.came(id, pid, app);
        // Without this, programs say nothing about their windows. In the owner's session they are never asked.
        if let Some(server) = crate::desktop::server(state) {
            server.send(id, &ToProgram::Describe { on: true });
        }
    });
}

pub(crate) fn program_went(state: &mut State, id: ProgramId) {
    with_served(state, |_, served| served.apps.went(id));
}

/// A program describes one of its windows. `window` is the program's own key for it.
pub(crate) fn tree(state: &mut State, id: ProgramId, window: String, root: Node) {
    with_served(state, |state, served| {
        let next = &served.next;
        let keys = |pid| -> BTreeSet<String> {
            desk::list(state, next)
                .into_iter()
                .filter(|listed| listed.pid == Some(pid))
                .filter_map(|listed| match listed.key {
                    apps::Key::Window(key) => Some(key),
                    apps::Key::Cover(_) | apps::Key::Question => None,
                })
                .collect()
        };
        served.apps.tree(id, window, root, keys);
    });
}

/// A program answers a question that wasn't one of [`crate::desktop`].
pub(crate) fn done(state: &mut State, id: ProgramId, done: Done) {
    with_served(state, |state, served| {
        // What it has drawn until now is covered by the answer. What others have drawn isn't.
        let own = served.apps.pid(id);
        for pid in desk::count_pictures(state, served) {
            if Some(pid) != own {
                served.apps.drew(pid);
            }
        }
        let next = &served.next;
        let shown = |pid| {
            desk::list(state, next)
                .into_iter()
                .filter(|listed| listed.pid == Some(pid))
                .map(|listed| listed.id)
                .collect()
        };
        served
            .apps
            .done(id, done, shown, |pid| desk::is_opening(state, pid));
    });
}
