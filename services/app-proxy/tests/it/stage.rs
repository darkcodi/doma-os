//! Both ends of the proxy, speaking Wayland as a script says.
//!
//! Messages are written as text, such as `wl_surface#5.commit()`. Numbers of objects are those of the side that hears
//! them. Nothing here waits without a deadline.

use std::collections::{HashMap, VecDeque};
use std::os::fd::{AsFd, AsRawFd, OwnedFd};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::rc::Rc;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use doma_app_proxy::protocol::{
    Arg, Class, Interface, Interfaces, Message, OWN_PROTOCOL, Req, array, text,
};
use doma_app_proxy::wire::{
    Arrived, FIRST_SERVER_ID, HEADER, Header, Inbox, Outbox, Unreadable, word,
};
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::io::{Errno, FdFlags, fcntl_setfd};

/// Longer than anything here takes, even on a busy computer.
pub const PATIENCE: Duration = Duration::from_secs(5);

/// What a usual compositor offers: number, interface and version.
pub const GLOBALS: &[(u32, &str, u32)] = &[
    (1, "wl_compositor", 6),
    (2, "wl_subcompositor", 1),
    (3, "wl_shm", 1),
    (4, "xdg_wm_base", 6),
    (5, "wl_seat", 9),
    (6, "wl_output", 4),
    (7, "wl_data_device_manager", 3),
];

/// The running proxy, and the place where compositors listen.
pub struct Stage {
    folder: tempfile::TempDir,
    pub process: Child,
    /// Belongs to the session manager, so it stays while compositors come and go.
    compositors: UnixListener,
    files_at_rest: usize,
}

impl Drop for Stage {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

impl Stage {
    /// Starts the proxy as the session manager does.
    pub fn new() -> Stage {
        let folder = tempfile::tempdir().expect("a folder");
        let compositors = UnixListener::bind(folder.path().join("direct")).expect("a socket");
        compositors.set_nonblocking(true).expect("a socket");
        let apps = UnixListener::bind(folder.path().join("apps")).expect("a socket");
        // The child may have it, and closing it here is enough otherwise.
        fcntl_setfd(&apps, FdFlags::empty()).expect("a descriptor");
        let mut process = Command::new(env!("CARGO_BIN_EXE_doma-app-proxy"))
            .arg("--listen-fd")
            .arg(apps.as_raw_fd().to_string())
            .arg("--compositor")
            .arg(folder.path().join("direct"))
            .env("DOMA_LOG", "debug")
            .stdin(Stdio::null())
            .spawn()
            .expect("the proxy starts");
        assert!(process.try_wait().expect("a process").is_none());
        let mut stage = Stage {
            folder,
            process,
            compositors,
            files_at_rest: 0,
        };
        // Once one app has come and gone, the proxy has open what it always has. Its own end of this connection is the
        // last thing it closes.
        drop(stage.app());
        stage.accept().end();
        stage.files_at_rest = open_files(&stage.process);
        stage
    }

    /// Everything that apps and compositors have brought along is closed again.
    #[track_caller]
    pub fn is_at_rest(&self) {
        let deadline = Instant::now() + PATIENCE;
        while open_files(&self.process) != self.files_at_rest {
            assert!(
                Instant::now() < deadline,
                "{} files are open",
                open_files(&self.process)
            );
            std::thread::yield_now();
        }
    }

    /// What the proxy calls its first window. No other proxy uses this number.
    pub fn first_window(&self) -> i32 {
        self.process.id().wrapping_mul(1024).wrapping_add(1) as i32
    }

    /// Another proxy takes the new apps from now on. Returns once this one lets nobody in any more.
    pub fn retire(&self) {
        let pid = rustix::process::Pid::from_child(&self.process);
        rustix::process::kill_process(pid, rustix::process::Signal::USR1).expect("a process");
        let deadline = Instant::now() + PATIENCE;
        while UnixStream::connect(self.path()).is_ok() {
            assert!(Instant::now() < deadline, "it still listens");
            std::thread::yield_now();
        }
    }

    /// Waits until the proxy has ended by itself. Returns whether it was content.
    pub fn ended(&mut self) -> bool {
        self.process.wait().expect("a process").success()
    }

    pub fn path(&self) -> PathBuf {
        self.folder.path().join("apps")
    }

    /// An app connects.
    pub fn app(&self) -> Side {
        let socket = UnixStream::connect(self.path()).expect("the proxy listens");
        Side::new(socket, true)
    }

    /// The next connection of the proxy arrives at a compositor.
    pub fn accept(&self) -> Side {
        let deadline = Instant::now() + PATIENCE;
        loop {
            match self.compositors.accept() {
                Ok((socket, _)) => return Side::new(socket, false),
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    wait(
                        &[&self.compositors],
                        PollFlags::IN,
                        deadline,
                        "a connection of the proxy",
                    );
                }
                Err(error) => panic!("{error}"),
            }
        }
    }

    /// The same, and the compositor says what it offers.
    pub fn compositor(&self, globals: &[(u32, &'static str, u32)]) -> Side {
        let mut side = self.accept();
        side.announce(globals);
        side
    }

    /// An app and a compositor that know each other. The app has bound everything there is, in order from object 4 on.
    pub fn pair(&self, globals: &[(u32, &'static str, u32)]) -> (Side, Side) {
        let mut app = self.app();
        let mut compositor = self.compositor(globals);
        let registry = app.make("wl_registry");
        app.say(1, "get_registry", &[A::New(registry)]);
        compositor.said_first = round(&mut app, &mut compositor).0;
        for (number, interface, version) in app.offered.clone() {
            if interface != "wl_fixes" {
                let id = app.make(&interface);
                let bind = [A::N(number), A::S(&interface), A::N(version), A::New(id)];
                app.say(registry, "bind", &bind);
            }
        }
        round(&mut app, &mut compositor);
        (app, compositor)
    }
}

/// One argument of a message.
#[derive(Debug)]
pub enum A<'a> {
    N(u32),
    I(i32),
    S(&'a str),
    /// An object made with [`Side::make`].
    New(u32),
    Bytes(&'a [u32]),
    Fd(OwnedFd),
}

/// A message that has arrived.
#[derive(Debug)]
pub struct Said {
    pub object: u32,
    pub name: &'static str,
    /// Every argument that is a number or an object. Text and bytes count as zero.
    pub words: Vec<u32>,
    pub fds: Vec<OwnedFd>,
    pub text: String,
}

/// One end of a connection.
pub struct Side {
    pub socket: UnixStream,
    is_app: bool,
    inbox: Inbox,
    bytes: Vec<u8>,
    arrived: VecDeque<Said>,
    objects: HashMap<u32, &'static Interface>,
    next: u32,
    next_of_server: u32,
    /// The globals an app has heard of, by the app's numbers.
    pub offered: Vec<(u32, String, u32)>,
    /// Everything so far, for whoever has to find out why a test failed.
    log: Vec<String>,
    /// What [`Stage::pair`] has heard before the app bound anything.
    pub said_first: Vec<String>,
}

impl Side {
    fn new(socket: UnixStream, is_app: bool) -> Side {
        let objects = HashMap::from([(1, known("wl_display"))]);
        Side {
            socket,
            is_app,
            inbox: Inbox::default(),
            bytes: Vec::new(),
            arrived: VecDeque::new(),
            objects,
            next: 2,
            next_of_server: FIRST_SERVER_ID,
            offered: Vec::new(),
            log: Vec::new(),
            said_first: Vec::new(),
        }
    }

    /// The number for a new object. Name it in the message that makes it.
    pub fn make(&mut self, interface: &str) -> u32 {
        let next = if self.is_app {
            &mut self.next
        } else {
            &mut self.next_of_server
        };
        let id = *next;
        *next += 1;
        self.objects.insert(id, known(interface));
        id
    }

    /// Sends a message by its name.
    pub fn say(&mut self, object: u32, name: &str, args: &[A<'_>]) {
        let interface = *self
            .objects
            .get(&object)
            .unwrap_or_else(|| panic!("nobody has made {object}"));
        let position = match self.is_app {
            true => interface
                .requests
                .iter()
                .position(|message| message.name == name),
            false => interface
                .events
                .iter()
                .position(|message| message.name == name),
        };
        let opcode = position.unwrap_or_else(|| panic!("{}.{name} doesn't exist", interface.name));
        let mut out = Outbox::default();
        let start = out.begin(object, opcode as u16);
        for arg in args {
            match arg {
                A::N(value) | A::New(value) => out.word(*value),
                A::I(value) => out.word(*value as u32),
                A::S(text) => out.text(text),
                A::Bytes(words) => {
                    out.word(words.len() as u32 * 4);
                    words.iter().for_each(|value| out.word(*value));
                }
                A::Fd(fd) => out.descriptor(start, Rc::new(fd.try_clone().expect("a descriptor"))),
            }
        }
        out.finish(start);
        self.push(&mut out);
        // As libwayland does: a number of the other side is free as soon as the app has let go of it.
        if self.is_app && object >= FIRST_SERVER_ID && interface.requests[opcode].destroys {
            self.objects.remove(&object);
        }
    }

    /// Sends whatever is given, as fast as the other side takes it.
    pub fn push(&mut self, out: &mut Outbox) {
        assert!(self.try_push(out), "the proxy has closed the connection");
    }

    /// False if the connection is closed.
    pub fn try_push(&mut self, out: &mut Outbox) -> bool {
        let deadline = Instant::now() + PATIENCE;
        loop {
            match out.flush(&self.socket) {
                Ok(true) => return true,
                Ok(false) => wait(&[&self.socket], PollFlags::OUT, deadline, "room to write"),
                Err(_) => return false,
            }
        }
    }

    /// The next message, or `None` once the connection is closed.
    pub fn read(&mut self) -> Option<Said> {
        let deadline = Instant::now() + PATIENCE;
        loop {
            if let Some(said) = self.arrived.pop_front() {
                self.log.push(said.text.clone());
                return Some(said);
            }
            match self.take_in() {
                Ok(true) => {}
                Ok(false) => {
                    wait(
                        &[&self.socket],
                        PollFlags::IN,
                        deadline,
                        &format!(
                            "a message after {:#?}",
                            &self.log[self.log.len().saturating_sub(40)..]
                        ),
                    );
                }
                Err(()) => return None,
            }
        }
    }

    /// Reads once, without waiting. False if there is nothing, and an error once the connection is closed.
    fn take_in(&mut self) -> Result<bool, ()> {
        let mut scratch = vec![0; 64 * 1024];
        match self.inbox.receive(&self.socket, &mut scratch) {
            Ok(Arrived::Bytes(length)) => {
                self.bytes.extend_from_slice(&scratch[..length]);
                self.sort();
                Ok(true)
            }
            Ok(Arrived::Nothing) => Ok(false),
            Ok(Arrived::End) | Err(Unreadable::Socket(Errno::CONNRESET)) => Err(()),
            Err(error) => panic!("{error:?}"),
        }
    }

    /// Takes apart what has arrived.
    fn sort(&mut self) {
        let bytes = std::mem::take(&mut self.bytes);
        let mut at = 0;
        while let Some(header) = Header::read(&bytes[at..]).expect("a header") {
            let body = &bytes[at + HEADER..at + header.size];
            at += header.size;
            let said = self.understand(header, body);
            self.arrived.push_back(said);
        }
        self.bytes = bytes[at..].to_vec();
    }

    fn understand(&mut self, header: Header, body: &[u8]) -> Said {
        let id = header.object;
        let interface = *self
            .objects
            .get(&id)
            .unwrap_or_else(|| panic!("a message for {id}, which isn't there"));
        let (name, args, child, destroys, spots) = if self.is_app {
            let message = interface.event(header.opcode).expect("an event");
            (
                message.name,
                &message.args,
                message.child,
                message.destroys,
                message.spots(body),
            )
        } else {
            let message = interface.request(header.opcode).expect("a request");
            (
                message.name,
                &message.args,
                message.child,
                message.destroys,
                message.spots(body),
            )
        };
        let spots =
            spots.unwrap_or_else(|_| panic!("broken arguments for {}.{name}", interface.name));
        let (mut words, mut fds, mut parts) = (Vec::new(), Vec::new(), Vec::new());
        let mut last_text = String::new();
        for (index, arg) in args.iter().enumerate() {
            let spot = spots.at(index);
            words.push(match arg {
                Arg::Fd | Arg::Text { .. } | Arg::Bytes => 0,
                _ => word(body, spot),
            });
            parts.push(match arg {
                Arg::Word | Arg::Serial => (word(body, spot) as i32).to_string(),
                Arg::Text { .. } => {
                    last_text = String::from_utf8_lossy(text(body, spot)).into_owned();
                    format!("{last_text:?}")
                }
                Arg::Bytes => {
                    let words = array(body, spot).as_chunks::<4>().0.iter();
                    format!(
                        "{:?}",
                        words
                            .map(|value| u32::from_ne_bytes(*value))
                            .collect::<Vec<_>>()
                    )
                }
                Arg::Object { .. } => match word(body, spot) {
                    0 => "none".to_owned(),
                    id => {
                        let interface = self
                            .objects
                            .get(&id)
                            .unwrap_or_else(|| panic!("{name} names {id}, which isn't there"));
                        format!("{}#{id}", interface.name)
                    }
                },
                Arg::New => {
                    let id = word(body, spot);
                    let interface = known(child.unwrap_or(&last_text));
                    let first = if self.is_app { FIRST_SERVER_ID } else { 1 };
                    assert!(
                        id >= first && (id < FIRST_SERVER_ID) != self.is_app,
                        "{name} makes {id}"
                    );
                    assert!(
                        self.objects.insert(id, interface).is_none(),
                        "{name} makes {id}, which is there already"
                    );
                    format!("new {}#{id}", interface.name)
                }
                Arg::Fd => {
                    fds.push(
                        self.inbox
                            .descriptors
                            .pop_front()
                            .unwrap_or_else(|| panic!("{name} without its file")),
                    );
                    "file".to_owned()
                }
            });
        }
        if self.is_app && interface.name == "wl_registry" && name == "global" {
            self.offered.push((words[0], last_text.clone(), words[2]));
        }
        if self.is_app && name == "global_remove" {
            self.offered.retain(|(number, _, _)| *number != words[0]);
        }
        if self.is_app && name == "delete_id" {
            self.objects.remove(&words[0]);
        }
        if destroys && self.is_app && id >= FIRST_SERVER_ID {
            self.objects.remove(&id);
        }
        let text = format!("{}#{id}.{name}({})", interface.name, parts.join(", "));
        if destroys && !self.is_app {
            // As libwayland does.
            self.objects.remove(&id);
            if id < FIRST_SERVER_ID {
                self.say(1, "delete_id", &[A::N(id)]);
            }
        }
        Said {
            object: id,
            name,
            words,
            fds,
            text,
        }
    }

    // ---- as a compositor ----

    /// Answers the first two requests of the proxy.
    pub fn announce(&mut self, globals: &[(u32, &'static str, u32)]) {
        let registry = self.read().expect("get_registry");
        assert_eq!(
            registry.text,
            "wl_display#1.get_registry(new wl_registry#2)"
        );
        for (number, interface, version) in globals {
            self.say(
                registry.words[0],
                "global",
                &[A::N(*number), A::S(interface), A::N(*version)],
            );
        }
        let sync = self.read().expect("sync");
        assert_eq!(sync.name, "sync");
        self.answer(sync.words[0]);
    }

    /// Ends a callback.
    pub fn answer(&mut self, callback: u32) {
        self.say(callback, "done", &[A::N(0)]);
        self.objects.remove(&callback);
        self.say(1, "delete_id", &[A::N(callback)]);
    }

    /// Everything up to the next `sync`, which is answered.
    pub fn heard(&mut self) -> Vec<String> {
        self.heard_with_files().0
    }

    pub fn heard_with_files(&mut self) -> (Vec<String>, Vec<OwnedFd>) {
        let (mut all, mut fds) = (Vec::new(), Vec::new());
        loop {
            let said = self
                .read()
                .unwrap_or_else(|| panic!("the proxy has left after {all:#?}"));
            if said.name == "sync" {
                self.answer(said.words[0]);
                return (all, fds);
            }
            all.push(said.text);
            fds.extend(said.fds);
        }
    }

    /// The next message, which has to be this one.
    #[track_caller]
    pub fn expect(&mut self, text: &str) -> Said {
        let said = self
            .read()
            .unwrap_or_else(|| panic!("the connection has ended instead of {text}"));
        assert_eq!(said.text, text);
        said
    }

    /// The connection has to be closed. Returns what was said before.
    pub fn end(&mut self) -> Vec<String> {
        std::iter::from_fn(|| self.read())
            .map(|said| said.text)
            .collect()
    }

    // ---- as an app ----

    /// Waits until the proxy has dealt with everything so far, while no compositor is there to answer.
    pub fn settle_alone(&mut self) {
        let region = self.make("wl_region");
        self.say(COMPOSITOR, "create_region", &[A::New(region)]);
        self.say(region, "destroy", &[]);
        while self.read().expect("an answer").text != format!("wl_display#1.delete_id({region})") {}
    }

    /// Asks for an answer after everything so far. Returns the number of the callback.
    pub fn sync(&mut self) -> u32 {
        let callback = self.make("wl_callback");
        self.say(1, "sync", &[A::New(callback)]);
        callback
    }

    /// Everything up to the answer.
    pub fn until(&mut self, callback: u32) -> Vec<String> {
        let mut all = Vec::new();
        loop {
            let said = self
                .read()
                .unwrap_or_else(|| panic!("the proxy has left after {all:#?}"));
            if said.object == callback && said.name == "done" {
                self.expect(&format!("wl_display#1.delete_id({callback})"));
                return all;
            }
            all.push(said.text);
        }
    }
}

/// Everything that both sides have said so far arrives. Returns what the compositor has heard, and what the app has.
///
/// The proxy may have a question of its own for the compositor meanwhile. That is answered, too.
#[track_caller]
pub fn round(app: &mut Side, compositor: &mut Side) -> (Vec<String>, Vec<String>) {
    let callback = app.sync();
    let (mut requests, mut events) = (Vec::new(), Vec::new());
    let deadline = Instant::now() + PATIENCE;
    loop {
        let heard = compositor
            .take_in()
            .expect("the proxy has left the compositor");
        while let Some(said) = compositor.arrived.pop_front() {
            compositor.log.push(said.text.clone());
            if said.name == "sync" {
                compositor.answer(said.words[0]);
            } else {
                requests.push(said.text);
            }
        }
        let told = app
            .take_in()
            .unwrap_or_else(|()| panic!("the proxy has left the app after {:#?}", app.log));
        while let Some(said) = app.arrived.pop_front() {
            app.log.push(said.text.clone());
            if said.text == format!("wl_display#1.delete_id({callback})") {
                events.pop();
                return (requests, events);
            }
            events.push(said.text);
        }
        if !heard && !told {
            wait(
                &[&app.socket, &compositor.socket],
                PollFlags::IN,
                deadline,
                "an answer",
            );
        }
    }
}

pub fn known(interface: &str) -> &'static Interface {
    static OWN: OnceLock<Interface> = OnceLock::new();
    if interface == OWN_PROTOCOL {
        return OWN.get_or_init(own_protocol);
    }
    Interfaces::get()
        .find(interface)
        .unwrap_or_else(|| panic!("{interface} is unknown"))
}

/// What `protocol/doma-app-proxy-v1.xml` says. Apps never see it, so the proxy has no description of it.
fn own_protocol() -> Interface {
    let object = |interface| Arg::Object {
        optional: false,
        interface: Some(interface),
    };
    let request = |name, args: Vec<Arg>| Message {
        name,
        since: 1,
        destroys: name == "destroy",
        args: args.into(),
        child: None,
        means: Req::Pass,
        has_fd: false,
        plain: false,
    };
    Interface {
        name: OWN_PROTOCOL,
        version: 1,
        class: Class::Plain,
        requests: Box::new([
            request("destroy", vec![]),
            request("set_process", vec![Arg::Word]),
            request(
                "set_window",
                vec![object("xdg_toplevel"), Arg::Word, Arg::Word],
            ),
            request(
                "restore_selection",
                vec![object("wl_data_device"), object("wl_data_source")],
            ),
        ]),
        events: Box::new([]),
        global: true,
    }
}

/// A file with something in it, standing for shared memory or a picture.
pub fn file(content: &str) -> OwnedFd {
    let path = tempfile::NamedTempFile::new().expect("a file");
    std::fs::write(path.path(), content).expect("a file");
    std::fs::File::open(path.path()).expect("a file").into()
}

pub fn content(file: &OwnedFd) -> String {
    std::fs::read_to_string(format!("/proc/self/fd/{}", file.as_raw_fd())).expect("a file")
}

/// How many files a process has open.
fn open_files(process: &Child) -> usize {
    std::fs::read_dir(format!("/proc/{}/fd", process.id()))
        .expect("a process")
        .count()
}

#[track_caller]
fn wait(sockets: &[&dyn AsFd], flags: PollFlags, deadline: Instant, what: &str) {
    let left = deadline.saturating_duration_since(Instant::now());
    let time = Timespec {
        tv_sec: left.as_secs() as i64,
        tv_nsec: left.subsec_nanos().into(),
    };
    let mut sockets: Vec<PollFd<'_>> = sockets
        .iter()
        .map(|socket| PollFd::new(socket, flags))
        .collect();
    match poll(&mut sockets, Some(&time)) {
        Ok(0) => panic!("waited too long for {what}"),
        Ok(_) | Err(Errno::INTR) => {}
        Err(error) => panic!("{error}"),
    }
}

/// What an app makes for a window.
pub struct Window {
    pub surface: u32,
    pub xdg: u32,
    pub toplevel: u32,
}

/// What [`Stage::pair`] has bound with [`GLOBALS`].
pub const COMPOSITOR: u32 = 4;
pub const SUBCOMPOSITOR: u32 = 5;
pub const SHM: u32 = 6;
pub const WM_BASE: u32 = 7;
pub const SEAT: u32 = 8;
pub const OUTPUT: u32 = 9;
pub const DATA_DEVICE_MANAGER: u32 = 10;

impl Side {
    /// The app opens a window and asks for its size.
    pub fn open_window(&mut self) -> Window {
        let surface = self.make("wl_surface");
        self.say(COMPOSITOR, "create_surface", &[A::New(surface)]);
        let xdg = self.make("xdg_surface");
        self.say(WM_BASE, "get_xdg_surface", &[A::New(xdg), A::N(surface)]);
        let toplevel = self.make("xdg_toplevel");
        self.say(xdg, "get_toplevel", &[A::New(toplevel)]);
        self.say(surface, "commit", &[]);
        Window {
            surface,
            xdg,
            toplevel,
        }
    }

    /// The app makes shared memory with one picture in it. Returns the pool and the buffer.
    pub fn make_buffer(&mut self, content: &str) -> (u32, u32) {
        let pool = self.make("wl_shm_pool");
        self.say(
            SHM,
            "create_pool",
            &[
                A::New(pool),
                A::Fd(file(content)),
                A::I(content.len() as i32),
            ],
        );
        let buffer = self.make("wl_buffer");
        self.say(
            pool,
            "create_buffer",
            &[A::New(buffer), A::I(0), A::I(4), A::I(2), A::I(16), A::N(0)],
        );
        (pool, buffer)
    }

    /// The app draws.
    pub fn show(&mut self, surface: u32, buffer: u32) {
        self.say(surface, "attach", &[A::N(buffer), A::I(0), A::I(0)]);
        self.say(
            surface,
            "damage_buffer",
            &[A::I(0), A::I(0), A::I(4), A::I(2)],
        );
        self.say(surface, "commit", &[]);
    }

    /// The compositor says how large a window is.
    pub fn configure(
        &mut self,
        toplevel: u32,
        xdg: u32,
        size: (i32, i32),
        states: &[u32],
        serial: u32,
    ) {
        self.say(
            toplevel,
            "configure",
            &[A::I(size.0), A::I(size.1), A::Bytes(states)],
        );
        self.say(xdg, "configure", &[A::N(serial)]);
    }

    /// The only object of this kind that the other side has made.
    #[track_caller]
    pub fn only(&self, interface: &str) -> u32 {
        let mut found = self
            .objects
            .iter()
            .filter(|(_, known)| known.name == interface)
            .map(|(id, _)| *id);
        let one = found
            .next()
            .unwrap_or_else(|| panic!("there is no {interface}"));
        assert!(found.next().is_none(), "there are several {interface}");
        one
    }
}
