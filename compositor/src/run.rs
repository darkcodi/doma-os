//! Starting, running and stopping.

use std::{os::unix::net::UnixStream, path::Path, sync::mpsc};

use calloop::signals::{Signal, Signals};
use smithay::reexports::{
    calloop::{
        EventLoop, Interest, Mode, PostAction,
        channel::{Event, Sender, channel},
        generic::Generic,
    },
    wayland_server::Display,
};

use crate::{
    backend::{self, BackendError},
    clients::Kind,
    on_time::OnTime,
    options::{Listen, Options},
    seat::NoSuchLayout,
    sockets::{Socket, SocketError},
    state::State,
};

/// Why the compositor can't start, in words for the owner.
#[derive(Debug, thiserror::Error)]
pub enum StartError {
    #[error(transparent)]
    Socket(#[from] SocketError),
    #[error(transparent)]
    Backend(#[from] BackendError),
    #[error(transparent)]
    Keyboard(#[from] NoSuchLayout),
    #[error(transparent)]
    Screen(#[from] doma_screens::Error),
    #[error("The system refuses what every program needs: {0}")]
    System(String),
}

fn system(error: impl std::fmt::Display) -> StartError {
    StartError::System(error.to_string())
}

/// A compositor that is ready to run.
pub struct Compositor {
    // Dropped in this order. The state holds a handle to the loop and to nothing that would keep it alive.
    state: State,
    event_loop: EventLoop<'static, State>,
    on_time: bool,
}

impl Compositor {
    /// Opens the sockets and the displays. Programs can connect from here on, and are served once it runs.
    pub fn new(options: Options) -> Result<Self, StartError> {
        let event_loop: EventLoop<'static, State> = EventLoop::try_new().map_err(system)?;
        let display: Display<State> = Display::new().map_err(system)?;
        let handle = event_loop.handle();
        let mut state = State::new(
            display.handle(),
            handle.clone(),
            event_loop.get_signal(),
            &options,
        )?;
        handle
            .insert_source(
                Generic::new(display, Interest::READ, Mode::Level),
                |_, display, state| {
                    // SAFETY: the display is neither dropped nor replaced, which is all that is asked for here.
                    let display = unsafe { display.get_mut() };
                    if let Err(error) = display.dispatch_clients(state) {
                        tracing::warn!("Requests of a program were lost: {error}");
                    }
                    Ok(PostAction::Continue)
                },
            )
            .map_err(system)?;

        backend::start(&mut state, &options)?;
        crate::thirdparty::start(&mut state, &options)?;
        crate::desktop::start(&mut state, &options)?;
        crate::screen::start(&mut state, &options)?;

        // Last, so that everything is announced before the first program looks.
        listen(&mut state, options.wayland, None, Kind::App)?;
        let shell = Path::new("doma/wayland-shell");
        listen(&mut state, options.shell, Some(shell), Kind::Part)?;
        crate::desktop::listen(&mut state, options.desktop)?;
        crate::screen::listen(
            &mut state,
            options.screen,
            options.screen_owner,
            options.screen_watch,
        )?;
        Ok(Compositor {
            state,
            event_loop,
            on_time: options.on_time,
        })
    }

    pub fn state(&mut self) -> &mut State {
        &mut self.state
    }

    /// Something to reach it with from other threads.
    pub fn remote(&self) -> Result<Remote, StartError> {
        let (sender, receiver) = channel::<Call>();
        self.event_loop
            .handle()
            .insert_source(receiver, |event, _, state| {
                if let Event::Msg(call) = event {
                    call(state);
                }
            })
            .map_err(system)?;
        Ok(Remote { sender })
    }

    /// Stops on `SIGTERM`, `SIGINT` and `SIGHUP`. Call it before the program has other threads, because they wouldn't leave
    /// these signals alone.
    pub fn stop_on_signals(&self) -> Result<(), StartError> {
        let signals =
            Signals::new(&[Signal::SIGTERM, Signal::SIGINT, Signal::SIGHUP]).map_err(system)?;
        self.event_loop
            .handle()
            .insert_source(signals, |event, _, state| {
                tracing::info!("Stopping, because of {:?}", event.signal());
                state.stop();
            })
            .map_err(system)?;
        Ok(())
    }

    /// Runs until [`State::stop`]. Sleeps whenever there is nothing to do.
    pub fn run(mut self) -> Result<(), StartError> {
        // The first pictures, before anybody asks.
        self.state.settle();
        let mut on_time = self.on_time.then(OnTime::start).flatten();
        let settle = |state: &mut State| {
            state.settle();
            if let Some(on_time) = &mut on_time {
                on_time.settled();
            }
        };
        let result = self
            .event_loop
            .run(None, &mut self.state, settle)
            .map_err(system);
        self.shut_down();
        result
    }

    /// Nobody can connect any more, then the displays are let go. Programs notice when the rest is dropped.
    fn shut_down(&mut self) {
        for listener in std::mem::take(&mut self.state.listeners) {
            self.state.loop_handle.remove(listener);
        }
        if let Some(mut backend) = self.state.backend.take() {
            backend.stop(&mut self.state);
        }
        if let Err(error) = self.state.display_handle.flush_clients() {
            tracing::debug!("The last events were lost: {error}");
        }
    }
}

fn listen(
    state: &mut State,
    listen: Listen,
    default: Option<&Path>,
    kind: Kind,
) -> Result<(), StartError> {
    let Some(socket) = Socket::open(listen, default)? else {
        return Ok(());
    };
    if let Some(name) = socket.name() {
        tracing::info!("Listening at {}", name.display());
        match kind {
            Kind::App | Kind::Sandboxed => state.app_socket = Some(name),
            Kind::Part => state.part_socket = Some(name),
        }
    }
    socket.watch(state, move |state: &mut State, stream: UnixStream| {
        state.add_client(stream, kind);
    })?;
    Ok(())
}

type Call = Box<dyn FnOnce(&mut State) + Send>;

/// Reaches a compositor that runs on another thread. For tests, and for helpers that finish something slow.
#[derive(Clone)]
pub struct Remote {
    sender: Sender<Call>,
}

/// The compositor has stopped.
#[derive(Debug, thiserror::Error)]
#[error("The compositor has stopped.")]
pub struct Gone;

impl Remote {
    /// Runs this in the compositor and waits for the answer. Everything that follows from it has happened by then, except for
    /// what apps do.
    pub fn call<T: Send + 'static>(
        &self,
        work: impl FnOnce(&mut State) -> T + Send + 'static,
    ) -> Result<T, Gone> {
        let (answer, result) = mpsc::sync_channel(1);
        self.send(move |state| {
            let result = work(state);
            state.after_turn(move |_| {
                // Whoever asked may have given up.
                let _ = answer.send(result);
            });
        })?;
        result.recv().map_err(|_| Gone)
    }

    /// The same without waiting.
    pub fn send(&self, work: impl FnOnce(&mut State) + Send + 'static) -> Result<(), Gone> {
        self.sender.send(Box::new(work)).map_err(|_| Gone)
    }
}
