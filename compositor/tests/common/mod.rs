//! A headless compositor on a thread of its own, for tests that speak to it over the real wire.
//!
//! ```ignore
//! let session = Session::start("1000x600");
//! let mut app = session.app();
//! let window = app.window("One", (400, 300), RED);
//! session.input(motion(10.0, 10.0));
//! app.until("the pointer arrives", |app| app.saw(&Seen::PointerEnter { .. }));
//! ```
//!
//! Nothing here sleeps. Whoever waits, waits for an event and gives up after [`PATIENCE`].

// Every test program uses another part of this.
#![allow(dead_code)]

pub mod app;
pub mod part;

use std::{
    os::fd::AsFd,
    path::{Path, PathBuf},
    sync::mpsc::{Receiver, channel},
    thread::JoinHandle,
    time::{Duration, Instant},
};

use doma_compositor::{
    backend::headless::Headless,
    notice::Notice,
    options::{Listen, Mode, Options, parse_display},
    picture::Picture,
    run::{Compositor, Remote},
    seat::{Input, LEFT},
    state::{State, Stats},
    wm::WindowId,
};
use smithay::{
    backend::input::InputTime,
    utils::{Logical, Point},
};
use tempfile::TempDir;

use app::App;

/// Nothing in a test takes this long, except on a computer that is busy with something else.
pub const PATIENCE: Duration = Duration::from_secs(30);

/// A compositor that is running.
pub struct Session {
    pub remote: Remote,
    pub notices: Receiver<Notice>,
    folder: TempDir,
    thread: Option<JoinHandle<()>>,
    /// Of its thread, as the kernel counts them.
    tid: i32,
}

impl Session {
    /// With one display of this size, written as for `--display`.
    pub fn start(display: &str) -> Session {
        Session::with(&[display], |_| {})
    }

    pub fn with(displays: &[&str], change: impl FnOnce(&mut Options)) -> Session {
        let folder = tempfile::tempdir().expect("a folder for the socket");
        let mut options = Options {
            mode: Mode::Headless,
            displays: displays
                .iter()
                .map(|display| parse_display(display).expect("a display"))
                .collect(),
            wayland: Listen::At(folder.path().join("wayland-app")),
            shell: Listen::At(folder.path().join("wayland-shell")),
            ..Options::default()
        };
        change(&mut options);
        let (ready, started) = channel();
        let (sender, notices) = channel();
        let thread = std::thread::spawn(move || {
            let mut compositor = Compositor::new(options).expect("the compositor starts");
            compositor.state().observe(move |_, notice| {
                // The test may have stopped listening.
                let _ = sender.send(notice.clone());
            });
            let remote = compositor.remote().expect("a way in");
            let tid = rustix::thread::gettid().as_raw_nonzero().get();
            ready.send((remote, tid)).expect("the test waits");
            compositor.run().expect("the compositor runs");
        });
        let (remote, tid) = started
            .recv_timeout(PATIENCE)
            .expect("the compositor didn't start");
        Session {
            remote,
            notices,
            folder,
            thread: Some(thread),
            tid,
        }
    }

    pub fn socket(&self) -> PathBuf {
        self.folder.path().join("wayland-app")
    }

    pub fn shell_socket(&self) -> PathBuf {
        self.folder.path().join("wayland-shell")
    }

    pub fn folder(&self) -> &Path {
        self.folder.path()
    }

    /// A program that connects like any other one.
    pub fn app(&self) -> App {
        App::connect(&self.socket())
    }

    /// Runs something in the compositor. When this returns, everything that follows from it has happened there.
    pub fn call<T: Send + 'static>(
        &self,
        work: impl FnOnce(&mut State) -> T + Send + 'static,
    ) -> T {
        let (answer, result) = channel();
        let sent = self.remote.send(move |state| {
            let result = work(state);
            state.after_turn(move |_| {
                let _ = answer.send(result);
            });
        });
        sent.expect("the compositor is gone");
        result
            .recv_timeout(PATIENCE)
            .expect("the compositor hangs or has crashed")
    }

    pub fn input(&self, input: Input) {
        self.call(move |state| state.input(input));
    }

    pub fn inputs(&self, inputs: impl IntoIterator<Item = Input>) {
        for input in inputs {
            self.input(input);
        }
    }

    pub fn click(&self, x: f64, y: f64) {
        self.inputs([motion(x, y), press(LEFT), release(LEFT)]);
    }

    /// Presses and releases a key.
    pub fn tap(&self, key: u32) {
        self.inputs([key_down(key), key_up(key)]);
    }

    pub fn stats(&self) -> Stats {
        self.call(|state| state.stats)
    }

    /// Waits for a notice and returns it. All others are dropped.
    pub fn until(&self, what: &str, mut wanted: impl FnMut(&Notice) -> bool) -> Notice {
        let deadline = Instant::now() + PATIENCE;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.notices.recv_timeout(left) {
                Ok(notice) if wanted(&notice) => return notice,
                Ok(_) => {}
                Err(_) => panic!("waited in vain until {what}"),
            }
        }
    }

    /// Waits until no display draws or is about to.
    pub fn rest(&self) {
        let deadline = Instant::now() + PATIENCE;
        while !self.call(|state| state.displays.at_rest()) {
            assert!(Instant::now() < deadline, "the displays never rest");
            // The tick after a picture takes one refresh. Whoever asks more often only keeps the compositor busy.
            self.quiet(Duration::from_millis(5));
        }
    }

    /// Lets some time pass, during which the compositor isn't touched.
    pub fn quiet(&self, time: Duration) {
        let deadline = Instant::now() + time;
        while let Some(left) = deadline.checked_duration_since(Instant::now()) {
            std::thread::park_timeout(left);
        }
    }

    /// How often its thread has gone to sleep since it exists. The kernel counts, so asking doesn't wake it.
    pub fn sleeps(&self) -> u64 {
        let path = format!("/proc/self/task/{}/status", self.tid);
        std::fs::read_to_string(path)
            .expect("the thread is there")
            .lines()
            .find_map(|line| line.strip_prefix("voluntary_ctxt_switches:"))
            .and_then(|count| count.trim().parse().ok())
            .expect("the kernel counts")
    }

    /// How long its thread has been at work since it exists, in nanoseconds.
    pub fn processor(&self) -> u64 {
        std::fs::read_to_string(format!("/proc/self/task/{}/schedstat", self.tid))
            .ok()
            .and_then(|text| text.split_whitespace().next()?.parse().ok())
            .expect("the kernel counts")
    }

    /// What a display shows, drawn again. Without the pointer.
    pub fn picture(&self, display: &str) -> Picture {
        let name = display.to_owned();
        self.call(move |state| {
            let view = state.view_of_display(&name, false).expect("the display");
            state.picture(&view).expect("a picture")
        })
    }

    pub fn picture_of(&self, window: WindowId) -> Picture {
        self.call(move |state| {
            let view = state.view_of_window(window).expect("the window");
            state.picture(&view).expect("a picture")
        })
    }

    /// What is really on the panel, put together from everything that was drawn so far. With the pointer.
    pub fn panel(&self, display: &str) -> Picture {
        let name = display.to_owned();
        self.call(move |state| {
            state
                .backend_as::<Headless>()
                .expect("the headless mode")
                .panel(&name)
                .expect("the display")
        })
    }

    /// The window with this title.
    pub fn window(&self, title: &str) -> WindowId {
        let wanted = title.to_owned();
        self.call(move |state| {
            state
                .windows
                .wm
                .windows()
                .find(|info| *info.title == *wanted)
                .map(|info| info.id)
        })
        .unwrap_or_else(|| panic!("no window is called {title}"))
    }

    /// Where the content of a window is: x, y, width and height.
    pub fn place(&self, title: &str) -> (i32, i32, i32, i32) {
        let id = self.window(title);
        self.call(move |state| {
            let content = state.windows.wm.info(id).expect("the window").content;
            (content.x, content.y, content.width, content.height)
        })
    }

    /// Puts the corner of a window's content somewhere.
    pub fn put(&self, title: &str, x: i32, y: i32) {
        let id = self.window(title);
        self.call(move |state| {
            state
                .windows
                .wm
                .move_to(id, doma_compositor::wm::Point::new(x, y));
            state.windows_changed();
        });
    }

    /// Stops it the way a signal does, and waits for the end.
    pub fn stop(mut self) {
        self.end();
    }

    fn end(&mut self) {
        let _ = self.remote.send(State::stop);
        if std::thread::panicking() {
            // It may be the reason, and never come to an end.
            return;
        }
        if let Some(thread) = self.thread.take()
            && thread.join().is_err()
        {
            panic!("the compositor crashed");
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.end();
    }
}

pub fn time() -> InputTime {
    InputTime::now()
}

pub fn motion(x: f64, y: f64) -> Input {
    Input::MotionTo {
        at: Point::<f64, Logical>::from((x, y)),
        time: time(),
    }
}

/// By so much from where it is.
pub fn shift(x: f64, y: f64) -> Input {
    let delta = Point::<f64, Logical>::from((x, y));
    Input::Motion {
        delta,
        unaccelerated: delta,
        time: time(),
    }
}

pub fn press(button: u32) -> Input {
    Input::Button {
        button,
        pressed: true,
        time: time(),
    }
}

pub fn release(button: u32) -> Input {
    Input::Button {
        button,
        pressed: false,
        time: time(),
    }
}

pub fn key_down(key: u32) -> Input {
    Input::Key {
        key,
        pressed: true,
        time: time(),
    }
}

pub fn key_up(key: u32) -> Input {
    Input::Key {
        key,
        pressed: false,
        time: time(),
    }
}

pub fn finger_down(finger: u32, x: f64, y: f64) -> Input {
    Input::FingerDown {
        finger,
        at: (x, y).into(),
        time: time(),
    }
}

pub fn finger_move(finger: u32, x: f64, y: f64) -> Input {
    Input::FingerMove {
        finger,
        at: (x, y).into(),
        time: time(),
    }
}

pub fn finger_up(finger: u32) -> Input {
    Input::FingerUp {
        finger,
        time: time(),
    }
}

/// Waits until a descriptor has something to read. Returns false once the time is up.
pub fn readable(descriptor: impl AsFd, until: Instant) -> bool {
    use rustix::event::{PollFd, PollFlags, Timespec, poll};
    loop {
        let left = until.saturating_duration_since(Instant::now());
        let timeout = Timespec::try_from(left).expect("a short time");
        let mut fds = [PollFd::new(&descriptor, PollFlags::IN)];
        match poll(&mut fds, Some(&timeout)) {
            Ok(0) => return false,
            Ok(_) => return true,
            Err(rustix::io::Errno::INTR) => {}
            Err(error) => panic!("can't wait: {error}"),
        }
    }
}

/// Keys of an American keyboard, as in `linux/input-event-codes.h`.
pub mod keys {
    pub const ESC: u32 = 1;
    pub const DELETE: u32 = 111;
    pub const TAB: u32 = 15;
    pub const RETURN: u32 = 28;
    pub const CTRL: u32 = 29;
    pub const A: u32 = 30;
    pub const SHIFT: u32 = 42;
    pub const B: u32 = 48;
    pub const ALT: u32 = 56;
    pub const SPACE: u32 = 57;
    pub const CAPS_LOCK: u32 = 58;
    pub const D: u32 = 32;
    pub const F2: u32 = 60;
    pub const F4: u32 = 62;
    pub const UP_ARROW: u32 = 103;
    pub const DOWN_ARROW: u32 = 108;
    pub const VOLUME_UP: u32 = 115;
    pub const MUTE: u32 = 113;
    pub const RIGHT_ARROW: u32 = 106;
    pub const LEFT_ARROW: u32 = 105;
    pub const SUPER: u32 = 125;
}

pub const RED: [u8; 4] = [200, 30, 30, 255];
pub const GREEN: [u8; 4] = [30, 160, 60, 255];
pub const BLUE: [u8; 4] = [40, 60, 190, 255];
pub const WHITE: [u8; 4] = [255, 255, 255, 255];
pub const BLACK: [u8; 4] = [0, 0, 0, 255];
/// What shows where there is nothing: the color of the desktop.
pub const DESK: [u8; 4] = [0x3a, 0x6e, 0xa5, 255];
