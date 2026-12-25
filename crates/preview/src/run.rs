//! A preview from **Try** to the end.
//!
//! One thread per preview starts everything and then waits: for the machine, for its helpers, and for what the owner
//! wants. It sleeps while nothing happens. QEMU is asked to end when that thread does, so a machine never outlives the
//! program that started it.

use crate::console::Tail;
use crate::control::{Control, Trouble};
use crate::error::{Error, Result, at};
use crate::kept::{Kept, Lock, Places};
use crate::machine::{self, Display, Graphics, Machine};
use crate::process::{Program, ready, timespec};
use crate::programs::Programs;
use crate::system::System;
use crate::usb::{Plugged, UsbDevice};
use crate::yours::Yours;
use doma_snapshot::Snapshot;
use rustix::event::{EventfdFlags, PollFd, PollFlags, eventfd, poll};
use serde_json::{Value, json};
use std::ffi::OsString;
use std::fs::File;
use std::io::{PipeReader, Seek, Write};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd};
use std::os::unix::fs::DirBuilderExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, SyncSender, channel, sync_channel};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// How long QEMU may take to start. It takes a tenth of a second.
const START: Duration = Duration::from_secs(30);
/// How long to wait before the power button is pressed again. A system that is still starting doesn't notice it.
const AGAIN: Duration = Duration::from_secs(1);
/// How long everything may take to end after the machine is off.
const END: Duration = Duration::from_secs(5);

/// What to try, and how.
#[derive(Debug, Clone)]
pub struct Request<'a> {
    /// The name of the snapshot, for whoever finds the preview later.
    pub snapshot: String,
    /// Such as `Mira's desktop`.
    pub title: String,
    pub system: System,
    /// The owner's home folder.
    pub home: &'a Path,
    /// What the other desktop can read of it.
    pub yours: Yours,
    /// Entries among [`Yours::gone`] that the owner has seen and wants to go on with.
    pub seen: Vec<String>,
    /// Whose setup and files are in the home folder inside. Without one, it holds only the copy of the owner's files.
    /// For a profile in a folder of this computer, the files are only there if it was resolved with
    /// `Options { along: Some(true), .. }`.
    pub author: Option<&'a Snapshot>,
    pub options: Options,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Options {
    pub display: Display,
    pub graphics: Graphics,
    /// The size of the screen at the start. A window can change it at any time.
    pub size: (u32, u32),
    pub sound: bool,
    pub network: bool,
    /// In MiB.
    pub memory: u64,
    pub processors: u32,
    /// Offers the controls of the desktop inside on a socket, for tests.
    pub screen: bool,
    /// How long the system inside may take to turn itself off.
    pub patience: Duration,
}

impl Default for Options {
    /// Everything the owner has, but for the [graphics card](Graphics). A quarter of the memory, but at least 2 and at most 8 GiB, and half of the processors.
    fn default() -> Options {
        let info = rustix::system::sysinfo();
        let memory = (info.totalram as u64).saturating_mul(info.mem_unit as u64) / (1024 * 1024);
        let processors = std::thread::available_parallelism().map_or(2, |n| n.get() as u32);
        Options {
            display: Display::default(),
            graphics: Graphics::default(),
            size: (1440, 900),
            sound: true,
            network: true,
            memory: (memory / 4).clamp(2048, 8192),
            processors: (processors / 2).clamp(1, 8),
            screen: false,
            patience: Duration::from_secs(10),
        }
    }
}

/// What this computer could give the preview.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Facts {
    /// The graphics card that draws. `None`: everything is drawn in software.
    pub card: Option<PathBuf>,
    pub sound: bool,
    /// Without it, everything is many times slower. It is usually a setting of the computer's firmware.
    pub virtualization: bool,
}

/// What happens to a preview after its start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum News {
    /// The desktop inside has no network any more. Everything else goes on.
    NetworkLost,
    /// The last one. The machine and its helpers are gone, and the files are still there.
    Ended(Ended),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ended {
    pub how: End,
    /// The last words of the kernel inside, QEMU and its helpers. For whoever looks into a crash.
    pub said: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum End {
    /// The owner closed it.
    Closed,
    /// Somebody turned the computer inside off.
    TurnedOff,
    /// A plain sentence.
    Crashed(String),
}

/// A running preview. Dropping it turns the machine off, and keeps the files.
#[derive(Debug)]
pub struct Preview {
    kept: Kept,
    facts: Facts,
    display: Option<PathBuf>,
    screen: Option<PathBuf>,
    wishes: Sender<Wish>,
    bell: Arc<OwnedFd>,
    thread: Option<JoinHandle<Ended>>,
}

enum Wish {
    /// Press the power button.
    Close,
    /// Pull the plug.
    Stop,
    Attach(UsbDevice, OwnedFd, SyncSender<Result<()>>),
    Detach(UsbDevice, SyncSender<Result<()>>),
}

impl Preview {
    /// Copies what the other desktop may read, and starts it. Returns once the machine runs. The desktop inside then
    /// takes as long as any other computer to show up.
    ///
    /// `news` is called on a thread of the preview's own.
    pub fn start(
        places: &Places,
        programs: &Programs,
        request: Request<'_>,
        news: impl FnMut(News) + Send + 'static,
    ) -> Result<Preview> {
        request.yours.check(&request.seen)?;
        let line = request.system.kernel_line()?;
        let (kept, lock) = Kept::make(
            places,
            &request.snapshot,
            &request.title,
            request.author,
            &request.yours,
            request.home,
        )?;
        let sockets = Sockets::make(places, &kept);
        let start = sockets.and_then(|sockets| {
            let bell = eventfd(0, EventfdFlags::CLOEXEC | EventfdFlags::NONBLOCK);
            let bell = Arc::new(bell.map_err(at("eventfd"))?);
            let (wishes, inbox) = channel();
            let (started, result) = sync_channel(1);
            let starter = Starter {
                programs: programs.clone(),
                system: request.system,
                title: request.title,
                line,
                options: request.options,
                sockets,
                home: kept.home(),
                lock,
            };
            let thread = std::thread::Builder::new().name("preview".into()).spawn({
                let bell = bell.clone();
                move || starter.run(&started, &inbox, &bell, news)
            });
            let thread = thread.map_err(at("preview"))?;
            match result.recv() {
                Ok(Ok(on)) => Ok((on, wishes, bell, thread)),
                Ok(Err(error)) => {
                    _ = thread.join();
                    Err(error)
                }
                Err(_) => Err(Error::NotStarted {
                    said: "Doma made a mistake. Its log says more.".into(),
                }),
            }
        });
        match start {
            Ok((on, wishes, bell, thread)) => Ok(Preview {
                kept,
                facts: on.facts,
                display: on.display,
                screen: on.screen,
                wishes,
                bell,
                thread: Some(thread),
            }),
            Err(error) => {
                // Nobody has made anything in it.
                if let Err(error) = kept.discard() {
                    tracing::warn!(%error, "the folder of a preview that didn't start can't be removed");
                }
                Err(error)
            }
        }
    }

    /// The files inside. They are there until somebody discards them.
    pub fn kept(&self) -> &Kept {
        &self.kept
    }

    pub fn facts(&self) -> &Facts {
        &self.facts
    }

    /// With [`Display::Socket`]: where a window connects to show the desktop. Whoever does speaks D-Bus there at once,
    /// as the client of QEMU's `org.qemu.Display1`. If the window goes away, another one can connect.
    pub fn display(&self) -> Option<&Path> {
        self.display.as_deref()
    }

    /// With [`Options::screen`]: the port `os.doma.screen` of the machine. It takes one connection at a time.
    pub fn screen(&self) -> Option<&Path> {
        self.screen.as_deref()
    }

    /// Hands a USB device to the preview. This computer doesn't have it until it is taken back or the preview ends.
    pub fn attach(&self, device: &UsbDevice) -> Result<()> {
        let open = device.open()?;
        self.ask(|answer| Wish::Attach(device.clone(), open, answer))
    }

    /// Takes a USB device back.
    pub fn detach(&self, device: &UsbDevice) -> Result<()> {
        self.ask(|answer| Wish::Detach(device.clone(), answer))
    }

    fn ask(&self, wish: impl FnOnce(SyncSender<Result<()>>) -> Wish) -> Result<()> {
        let (answer, result) = sync_channel(1);
        self.wish(wish(answer));
        result.recv().unwrap_or(Err(Error::Ended))
    }

    fn wish(&self, wish: Wish) {
        // If nobody listens any more, the preview has ended, and that is what most of them ask for.
        if self.wishes.send(wish).is_ok() {
            ring(&self.bell);
        }
    }

    /// Asks the system inside to turn itself off, and turns the machine off if it doesn't. Returns at once.
    pub fn begin_closing(&self) {
        self.wish(Wish::Close);
    }

    /// Like [`begin_closing`](Preview::begin_closing), and waits until everything has ended.
    pub fn close(self) -> Ended {
        self.begin_closing();
        self.wait()
    }

    /// Turns the machine off at once. What programs inside had not saved is lost.
    pub fn stop(self) -> Ended {
        self.wish(Wish::Stop);
        self.wait()
    }

    /// Waits until it has ended by itself.
    pub fn wait(mut self) -> Ended {
        self.join().unwrap_or_else(|| Ended {
            how: End::Crashed("Doma made a mistake.".into()),
            said: String::new(),
        })
    }

    fn join(&mut self) -> Option<Ended> {
        self.thread.take()?.join().ok()
    }
}

impl Drop for Preview {
    fn drop(&mut self) {
        let here = std::thread::current().id();
        if self
            .thread
            .as_ref()
            .is_some_and(|t| t.thread().id() != here)
        {
            self.wish(Wish::Stop);
            self.join();
        }
    }
}

fn ring(bell: &OwnedFd) {
    // It can only fail if it has been ringing for ages already.
    _ = rustix::io::write(bell, &1u64.to_ne_bytes());
}

/// The folder for sockets of one preview. Only the owner can look into it.
struct Sockets(PathBuf);

impl Sockets {
    fn make(places: &Places, kept: &Kept) -> Result<Sockets> {
        let folder = places.sockets.join(kept.id());
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&folder)
            .map_err(at(&folder))?;
        Ok(Sockets(folder))
    }

    fn listen(&self, name: &str) -> Result<UnixListener> {
        let path = self.0.join(name);
        UnixListener::bind(&path).map_err(at(&path))
    }

    /// Both sides of a connection: one that listens, for the program that serves it, and one that is connected
    /// already. Nobody else can connect afterwards.
    fn pair(&self, name: &str) -> Result<(UnixListener, UnixStream)> {
        let path = self.0.join(name);
        let listener = self.listen(name)?;
        let stream = UnixStream::connect(&path).map_err(at(&path))?;
        std::fs::remove_file(&path).map_err(at(&path))?;
        Ok((listener, stream))
    }
}

impl Drop for Sockets {
    fn drop(&mut self) {
        _ = std::fs::remove_dir_all(&self.0);
    }
}

struct Starter {
    programs: Programs,
    system: System,
    title: String,
    line: String,
    options: Options,
    sockets: Sockets,
    home: PathBuf,
    /// The machine and whoever writes for it hold this as well.
    lock: Lock,
}

struct Started {
    facts: Facts,
    display: Option<PathBuf>,
    screen: Option<PathBuf>,
}

impl Starter {
    fn run(
        self,
        started: &SyncSender<Result<Started>>,
        wishes: &Receiver<Wish>,
        bell: &OwnedFd,
        mut news: impl FnMut(News),
    ) -> Ended {
        let ended = |how| Ended {
            how,
            said: String::new(),
        };
        let listen = |wanted: bool, name: &str| match wanted {
            true => self.sockets.listen(name).map(Some),
            false => Ok(None),
        };
        let running = self.start().and_then(|(running, facts)| {
            let window = listen(self.options.display == Display::Socket, "display.sock")?;
            Ok((running, facts, window))
        });
        let (mut running, facts, window) = match running {
            Ok(running) => running,
            Err(error) => {
                let why = error.to_string();
                _ = started.send(Err(error));
                return ended(End::Crashed(why));
            }
        };
        running.window = window;
        let place = |there: bool, name: &str| there.then(|| self.sockets.0.join(name));
        _ = started.send(Ok(Started {
            facts,
            display: place(running.window.is_some(), "display.sock"),
            screen: place(self.options.screen, "screen.sock"),
        }));
        let how = running.watch(wishes, bell, self.options.patience, &mut news);
        let ended = running.end(how);
        // Whoever hears that it has ended can remove the files.
        drop(self);
        news(News::Ended(ended.clone()));
        ended
    }

    /// Starts everything. If the graphics card or the sound can't be used, it tries again without.
    fn start(&self) -> Result<(Running, Facts)> {
        let card = match &self.options.graphics {
            Graphics::Auto => first_card(),
            Graphics::Card(card) => Some(card.clone()),
            Graphics::Software => None,
        };
        let sound = self.options.sound && has_sound();
        let mut attempts = vec![(card.clone(), sound), (None, sound), (None, false)];
        attempts.dedup();
        let mut first = None;
        for (card, sound) in attempts {
            match self.attempt(card.clone(), sound) {
                Ok(running) => {
                    let facts = Facts {
                        card,
                        sound,
                        virtualization: has_virtualization(),
                    };
                    return Ok((running, facts));
                }
                // Another try can only help if the machine itself gave up.
                Err(error @ Error::NotStarted { .. }) => {
                    tracing::warn!(%error, ?card, sound, "the machine didn't start");
                    first.get_or_insert(error);
                }
                Err(error) => return Err(error),
            }
        }
        Err(first.unwrap_or(Error::Ended))
    }

    fn attempt(&self, card: Option<PathBuf>, sound: bool) -> Result<Running> {
        let me = (
            rustix::process::getuid().as_raw(),
            rustix::process::getgid().as_raw(),
        );
        let pair = || UnixStream::pair().map_err(at("socket"));
        let (read, write) = std::io::pipe().map_err(at("pipe"))?;
        let write = OwnedFd::from(write);
        let programs = &self.programs;
        let run = |name, path: &Path, arguments: &[OsString], fds: &[BorrowedFd], ours| {
            Program::start(path, arguments, fds, &write, ours)
                .map_err(|error| Error::NoProgram { name, error })
        };
        let mut helpers = Vec::new();

        let (serves, store) = self.sockets.pair("store")?;
        let share = machine::share_store(&self.system, &programs.virtiofsd, serves.as_raw_fd(), me);
        let paths = through_a_file(&share.folder)?;
        let mut arguments = vec!["--args".into(), paths.as_raw_fd().to_string().into()];
        arguments.extend(share.command);
        let fds = [serves.as_fd(), paths.as_fd()];
        let program = run("bubblewrap", &programs.bwrap, &arguments, &fds, false)?;
        helpers.push(Helper {
            what: What::Store,
            program,
        });

        let (serves, home) = self.sockets.pair("home")?;
        let arguments = machine::share_home(&self.home, serves.as_raw_fd(), me);
        let fds = [serves.as_fd(), self.lock.as_fd()];
        let program = run("virtiofsd", &programs.virtiofsd, &arguments, &fds, false)?;
        helpers.push(Helper {
            what: What::Home,
            program,
        });

        let network = match self.options.network {
            true => {
                let (serves, network) = pair()?;
                let arguments = machine::network(serves.as_raw_fd());
                let program = run(
                    "passt",
                    &programs.passt,
                    &arguments,
                    &[serves.as_fd()],
                    false,
                )?;
                helpers.push(Helper {
                    what: What::Network,
                    program,
                });
                Some(network)
            }
            false => None,
        };

        let screen = match self.options.screen {
            true => {
                // The machine listens on this one itself, and the last attempt may have left its name.
                _ = std::fs::remove_file(self.sockets.0.join("screen.sock"));
                Some(self.sockets.listen("screen.sock")?)
            }
            false => None,
        };
        let (control, theirs) = pair()?;
        let (console, says) = pair()?;
        let machine = Machine {
            title: &self.title,
            kernel: self.system.path().join("kernel"),
            initrd: self.system.path().join("initrd"),
            kernel_line: self.line.clone(),
            memory: self.options.memory,
            processors: self.options.processors,
            size: self.options.size,
            display: self.options.display,
            card,
            sound,
            control: theirs.as_raw_fd(),
            console: says.as_raw_fd(),
            store: store.as_raw_fd(),
            home: home.as_raw_fd(),
            network: network.as_ref().map(AsRawFd::as_raw_fd),
            screen: screen.as_ref().map(AsRawFd::as_raw_fd),
        };
        let mut fds = vec![
            theirs.as_fd(),
            says.as_fd(),
            store.as_fd(),
            home.as_fd(),
            self.lock.as_fd(),
        ];
        fds.extend(network.as_ref().map(AsFd::as_fd));
        fds.extend(screen.as_ref().map(AsFd::as_fd));
        let qemu = run("QEMU", &programs.qemu, &machine.arguments(), &fds, true)?;
        // Only the programs hold their sides now. When one ends, the others notice.
        drop(fds);
        drop((theirs, says, store, home, network, screen, write));

        let mut messages = Tail::new(read);
        let console = Tail::new(console);
        match Control::open(control, Instant::now() + START) {
            Ok(control) => Ok(Running {
                control,
                qemu,
                helpers,
                console,
                messages,
                window: None,
                usb: Plugged::default(),
                turned_off: None,
                gave_up: false,
            }),
            Err(why) => {
                drop((qemu, helpers));
                messages.drain();
                let said = match messages.text() {
                    text if text.is_empty() => format!("{why}."),
                    text => text,
                };
                Err(Error::NotStarted { said })
            }
        }
    }
}

/// Puts arguments where bubblewrap reads them, each with a zero after it.
fn through_a_file(arguments: &[OsString]) -> Result<File> {
    let mut text = Vec::new();
    for argument in arguments {
        text.extend_from_slice(argument.as_encoded_bytes());
        text.push(0);
    }
    let failed = "the list of store paths";
    let mut file = tempfile::tempfile().map_err(at(failed))?;
    file.write_all(&text).map_err(at(failed))?;
    file.rewind().map_err(at(failed))?;
    Ok(file)
}

/// The first graphics card that this user may draw with.
fn first_card() -> Option<PathBuf> {
    let mut cards: Vec<PathBuf> = std::fs::read_dir("/dev/dri")
        .ok()?
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            name.starts_with("renderD")
        })
        .collect();
    cards.sort();
    cards.into_iter().find(|card| may_use(card))
}

fn may_use(device: &Path) -> bool {
    File::options().read(true).write(true).open(device).is_ok()
}

fn has_virtualization() -> bool {
    may_use(Path::new("/dev/kvm"))
}

fn has_sound() -> bool {
    std::env::var_os("XDG_RUNTIME_DIR")
        .is_some_and(|folder| Path::new(&folder).join("pipewire-0").exists())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum What {
    Store,
    Home,
    Network,
}

struct Helper {
    what: What,
    program: Program,
}

struct Running {
    // In this order, because the machine has to be off before its helpers go.
    control: Control,
    qemu: Program,
    helpers: Vec<Helper>,
    console: Tail<UnixStream>,
    /// What QEMU and the helpers print.
    messages: Tail<PipeReader>,
    window: Option<UnixListener>,
    usb: Plugged,
    /// Why QEMU says that it turned the machine off.
    turned_off: Option<String>,
    gave_up: bool,
}

/// What there is to do.
#[derive(Clone, Copy)]
enum Ready {
    Bell,
    Control,
    Qemu,
    Helper(usize),
    Console,
    Messages,
    Window,
}

impl Running {
    /// Goes on until the machine is off, or has to be.
    fn watch(
        &mut self,
        wishes: &Receiver<Wish>,
        bell: &OwnedFd,
        patience: Duration,
        news: &mut impl FnMut(News),
    ) -> End {
        // Until when the system may turn itself off, and when to press the button again.
        let mut closing: Option<(Instant, Instant)> = None;
        loop {
            self.hear();
            match self.wait(bell, closing.map(|(end, again)| end.min(again))) {
                None => {
                    let end = closing.map(|(end, _)| end);
                    let Some(end) = end.filter(|end| *end > Instant::now()) else {
                        tracing::info!("the system in the preview doesn't turn itself off");
                        return End::Closed;
                    };
                    if !self.press() {
                        return End::Closed;
                    }
                    closing = Some((end, Instant::now() + AGAIN));
                }
                Some(Ready::Bell) => {
                    _ = rustix::io::read(bell, &mut [0; 8]);
                    for wish in wishes.try_iter() {
                        match wish {
                            Wish::Stop => return End::Closed,
                            Wish::Close => {
                                let now = Instant::now();
                                closing.get_or_insert((now + patience, now + AGAIN));
                                if !self.press() {
                                    return End::Closed;
                                }
                            }
                            Wish::Attach(device, open, answer) => {
                                _ = answer.send(self.usb.attach(&mut self.control, &device, &open));
                            }
                            Wish::Detach(device, answer) => {
                                _ = answer.send(self.usb.detach(&mut self.control, &device))
                            }
                        }
                    }
                }
                Some(Ready::Control) => self.control.listen(),
                Some(Ready::Qemu) => return self.why(closing.is_some()),
                Some(Ready::Helper(number)) => {
                    // They end together with the machine. Then it isn't their fault.
                    if self
                        .qemu
                        .wait(Instant::now() + Duration::from_millis(200))
                        .is_some()
                    {
                        return self.why(closing.is_some());
                    }
                    let helper = self.helpers.remove(number);
                    tracing::warn!(what = ?helper.what, "a helper of the preview has ended");
                    match helper.what {
                        What::Network => news(News::NetworkLost),
                        // Every program inside now waits forever for its files.
                        What::Store | What::Home => {
                            return End::Crashed(
                                "The part of Doma that hands files to the preview has stopped."
                                    .into(),
                            );
                        }
                    }
                }
                Some(Ready::Console) => self.console.read(),
                Some(Ready::Messages) => self.messages.read(),
                Some(Ready::Window) => self.show(),
            }
        }
    }

    /// Presses the power button. `false` if there is none any more.
    fn press(&mut self) -> bool {
        let done = self.call("system_powerdown", json!({}));
        if let Err(error) = &done {
            tracing::warn!(%error, "the power button doesn't work");
        }
        done.is_ok()
    }

    /// Sleeps until something happens. `None` if nothing does until then.
    fn wait(&self, bell: &OwnedFd, deadline: Option<Instant>) -> Option<Ready> {
        // Something may happen all the time, such as a kernel that never stops talking.
        if deadline.is_some_and(|deadline| deadline <= Instant::now()) {
            return None;
        }
        let mut sources: Vec<(BorrowedFd, Ready)> = vec![(bell.as_fd(), Ready::Bell)];
        // What it said comes before the news that it is gone.
        if !self.control.is_closed() {
            sources.push((self.control.socket().as_fd(), Ready::Control));
        }
        sources.push((self.qemu.end.as_fd(), Ready::Qemu));
        for (number, helper) in self.helpers.iter().enumerate() {
            sources.push((helper.program.end.as_fd(), Ready::Helper(number)));
        }
        let window = self.window.as_ref().map(AsFd::as_fd);
        sources.extend(window.map(|fd| (fd, Ready::Window)));
        // The first one that is ready gets its turn, so those that can talk without end come last.
        sources.extend(self.messages.source().map(|fd| (fd, Ready::Messages)));
        sources.extend(self.console.source().map(|fd| (fd, Ready::Console)));
        let mut fds: Vec<PollFd> = sources
            .iter()
            .map(|(fd, _)| PollFd::new(fd, PollFlags::IN))
            .collect();
        loop {
            let left = deadline.map(|d| timespec(d.saturating_duration_since(Instant::now())));
            match poll(&mut fds, left.as_ref()) {
                Ok(0) => return None,
                Ok(_) => break,
                Err(rustix::io::Errno::INTR) => {}
                // Without this, there would be no way to notice anything.
                Err(_) => return None,
            }
        }
        let first = fds.iter().position(|fd| !fd.revents().is_empty())?;
        Some(sources[first].1)
    }

    /// Remembers what QEMU said about the end.
    fn hear(&mut self) {
        while let Some(event) = self.control.events.pop_front() {
            match event["event"].as_str() {
                Some("SHUTDOWN") => {
                    self.turned_off = event["data"]["reason"].as_str().map(Into::into);
                }
                Some("GUEST_PANICKED") => self.gave_up = true,
                _ => {}
            }
        }
    }

    /// QEMU has ended. Whose wish was that?
    fn why(&mut self, closing: bool) -> End {
        while !self.control.is_closed() && ready(self.control.socket(), Some(Instant::now())) {
            self.control.listen();
        }
        self.hear();
        let crashed = |why: &str| End::Crashed(why.into());
        match self.turned_off.as_deref() {
            _ if self.gave_up => crashed("The system in the preview has stopped working."),
            Some("guest-panic") => crashed("The system in the preview has stopped working."),
            _ if closing => End::Closed,
            Some("guest-shutdown") => End::TurnedOff,
            // The window of its own was closed.
            Some("host-ui") => End::Closed,
            Some(_) => crashed("Another program has ended the preview."),
            None => crashed("The virtual machine has stopped working."),
        }
    }

    /// Turns off what is still on, and collects the last words.
    fn end(mut self, how: End) -> Ended {
        let deadline = Instant::now() + END;
        if self.qemu.wait(Instant::now()).is_none() {
            // This way it gives USB devices back.
            let quit = self.control.call("quit", json!({}), None, deadline);
            if quit.is_err() || self.qemu.wait(deadline).is_none() {
                tracing::warn!("the machine had to be killed");
                self.qemu.kill();
            }
        }
        // They end by themselves once the machine is off.
        let deadline = Instant::now() + END;
        for helper in &mut self.helpers {
            if helper.program.wait(deadline).is_none() {
                tracing::warn!(what = ?helper.what, "a helper of the preview had to be killed");
                helper.program.kill();
            }
        }
        self.console.drain();
        self.messages.drain();
        let said = [self.console.text(), self.messages.text()];
        let said: Vec<&str> = said
            .iter()
            .map(String::as_str)
            .filter(|s| !s.is_empty())
            .collect();
        Ended {
            how,
            said: said.join("\n\n"),
        }
    }

    fn call(&mut self, command: &str, arguments: Value) -> Result<Value, Trouble> {
        self.control.ask(command, arguments, None)
    }

    /// Joins a window to the machine. QEMU takes a socket only from this side.
    fn show(&mut self) {
        let Some((window, _)) = self.window.as_ref().and_then(|w| w.accept().ok()) else {
            return;
        };
        let name = json!({"fdname": "window"});
        let done = self
            .control
            .ask("getfd", name, Some(window.as_fd()))
            .and_then(|_| {
                let client = json!({"protocol": "@dbus-display", "fdname": "window"});
                self.call("add_client", client)
            });
        if let Err(error) = done {
            tracing::warn!(%error, "a window can't show the preview");
        }
    }
}
