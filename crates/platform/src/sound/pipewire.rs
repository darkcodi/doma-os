//! Sound through PipeWire, by way of the protocol that it shares with PulseAudio.

use super::apps::{self, Apps, Stream};
use super::wire::{self, Reader, Writer, command};
use super::{
    Follow, LOUDEST, Sort, Sound, SoundApp, SoundDevice, SoundState, chime, level, sort, words,
};
use crate::client::{PATIENCE, shows};
use crate::files::{ARRIVALS, Files, NAMES};
use crate::follow::Task;
use crate::text::shown;
use crate::{Error, Result};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::UnixStream;
use tokio::runtime::Handle;
use tokio::sync::{mpsc, oneshot, watch};
use tokio::time::Instant;

/// PipeWire, on the socket of this session.
#[derive(Debug)]
pub struct PipeWire {
    state: watch::Receiver<SoundState>,
    raw: watch::Receiver<Raw>,
    requests: mpsc::Sender<Request>,
    patience: Duration,
    socket: PathBuf,
    apps: Arc<Apps>,
    /// Whoever keeps the list of apps up to date, while somebody needs it.
    follows: Mutex<Weak<Task>>,
    /// Windows ask from a thread of their own, where nothing can be started.
    runtime: Handle,
    _task: Task,
}

/// What the state leaves out: the volume of every channel, by ID.
type Raw = HashMap<String, (Kind, Vec<u32>)>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Output,
    Input,
}

#[derive(Debug)]
struct Request {
    command: u32,
    values: Writer,
    done: oneshot::Sender<std::result::Result<(), Refusal>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Refusal {
    /// The connection broke off.
    Lost,
    /// One of PulseAudio's error numbers.
    Code(u32),
}

/// Where PipeWire's socket is. `None` outside of a session.
pub(super) fn socket() -> Option<PathBuf> {
    let from = |name: &str| std::env::var_os(name).map(PathBuf::from);
    if let Ok(server) = std::env::var("PULSE_SERVER")
        && let Some(path) = server.strip_prefix("unix:")
    {
        return Some(path.into());
    }
    from("PULSE_RUNTIME_PATH")
        .or_else(|| Some(from("XDG_RUNTIME_DIR")?.join("pulse")))
        .map(|folder| folder.join("native"))
}

impl PipeWire {
    /// Returns once the state is known, or after a few seconds if PipeWire is slow. The state then follows later.
    pub async fn start() -> PipeWire {
        match socket() {
            Some(socket) => PipeWire::with(&socket, PATIENCE).await,
            // Outside of a session there is no sound, and none will come.
            None => PipeWire::with(Path::new("/dev/null/native"), PATIENCE).await,
        }
    }

    /// As [`start`](PipeWire::start), with another socket and another deadline for answers.
    pub async fn with(socket: &Path, patience: Duration) -> PipeWire {
        let (tell, state) = watch::channel(SoundState::default());
        let (tell_raw, raw) = watch::channel(Raw::new());
        let (requests, asked) = mpsc::channel(16);
        let (tell_known, mut known) = watch::channel(false);
        let news = News {
            state: tell,
            raw: tell_raw,
            known: tell_known,
        };
        let task = Task::spawn(run(socket.to_owned(), news, asked));
        let _ = tokio::time::timeout(patience, known.wait_for(|known| *known)).await;
        PipeWire {
            state,
            raw,
            requests,
            patience,
            socket: socket.to_owned(),
            apps: Arc::default(),
            follows: Mutex::default(),
            runtime: Handle::current(),
            _task: task,
        }
    }
}

struct News {
    state: watch::Sender<SoundState>,
    raw: watch::Sender<Raw>,
    known: watch::Sender<bool>,
}

impl News {
    fn tell(&self, now: SoundState, raw: Raw) {
        self.raw.send_replace(raw);
        self.state.send_if_modified(|state| {
            let changed = *state != now;
            *state = now;
            changed
        });
        self.known.send_replace(true);
    }
}

/// A connection that breaks off sooner than this counts as a failure.
const BRIEF: Duration = Duration::from_secs(5);

/// Connects whenever there is something to connect to.
async fn run(socket: PathBuf, news: News, mut requests: mpsc::Receiver<Request>) {
    let mut failures = 0u32;
    loop {
        // Watch first and connect then, so that nothing falls in between.
        let files = watch_for(&socket);
        let begun = Instant::now();
        let connected = match UnixStream::connect(&socket).await {
            Ok(stream) => {
                let why = talk(stream, &news, &mut requests).await;
                tracing::info!("the connection to PipeWire has ended: {why}");
                true
            }
            Err(e) => {
                tracing::debug!("PipeWire isn't at {}: {e}", socket.display());
                false
            }
        };
        news.tell(SoundState::default(), Raw::new());
        if news.state.is_closed() {
            return;
        }
        if connected && begun.elapsed() >= BRIEF {
            failures = 0;
        }
        // systemd keeps the socket when PipeWire ends, so connecting again starts it again. If that keeps failing, somebody
        // has to do something first, and the socket is made anew then.
        if connected && failures < 6 {
            let pause = Duration::from_millis(50) * 2u32.pow(failures);
            failures += 1;
            wait(refuse_all(&mut requests), tokio::time::sleep(pause)).await;
            continue;
        }
        failures = 0;
        match files {
            Ok(files) => wait(refuse_all(&mut requests), files.changed()).await,
            Err(e) => {
                tracing::warn!("sound stays away until the next sign-in: {e}");
                refuse_all(&mut requests).await;
                return;
            }
        }
    }
}

/// Whichever ends first ends the other.
async fn wait(first: impl Future, second: impl Future) {
    tokio::select! {
        _ = first => {}
        _ = second => {}
    }
}

/// Answers requests while there is nobody to pass them on to. Ends with the adapter.
async fn refuse_all(requests: &mut mpsc::Receiver<Request>) {
    while let Some(request) = requests.recv().await {
        let _ = request.done.send(Err(Refusal::Lost));
    }
}

/// Watches the folder of the socket, or the nearest one above it that exists.
fn watch_for(socket: &Path) -> std::io::Result<Files> {
    let files = Files::new()?;
    let folder = socket.parent().unwrap_or(Path::new("/"));
    if let Err(e) = files.watch(folder, NAMES) {
        files
            .watch(folder.parent().unwrap_or(Path::new("/")), ARRIVALS)
            .map_err(|_| e)?;
        // It may have been made just now.
        let _ = files.watch(folder, NAMES);
    }
    Ok(files)
}

/// Tags of our own messages. Those of requests come after them.
const HELLO: u32 = 0;
const NAME: u32 = 1;
const LISTEN: u32 = 2;
const SERVER: u32 = 3;
const SINKS: u32 = 4;
const SOURCES: u32 = 5;
const REQUESTS: u32 = 16;

/// The three answers that make up the state.
#[derive(Default)]
struct Answers {
    defaults: Option<(Option<String>, Option<String>)>,
    sinks: Option<Vec<Found>>,
}

/// Talks to PipeWire until the connection ends, and says why it did.
async fn talk(
    mut stream: UnixStream,
    news: &News,
    requests: &mut mpsc::Receiver<Request>,
) -> String {
    // PipeWire asks for a cookie of this length and doesn't look at it.
    let hello = Writer::default()
        .number(wire::VERSION)
        .bytes(&[0; 256])
        .message(command::AUTH, HELLO);
    if let Err(e) = stream.write_all(&hello).await {
        return e.to_string();
    }
    let mut ready = false;
    let mut waiting: HashMap<u32, oneshot::Sender<std::result::Result<(), Refusal>>> =
        HashMap::new();
    // Requests that have worked, and are answered once the state shows it.
    let mut worked: Vec<oneshot::Sender<std::result::Result<(), Refusal>>> = Vec::new();
    let mut showing = Vec::new();
    let mut next = REQUESTS;
    let mut buffer = Vec::new();
    let mut answers = Answers::default();
    // The state is being read, and has to be read again after that.
    let (mut reading, mut stale) = (false, false);
    loop {
        // Everything that has arrived.
        while let Some(message) = message(&mut buffer) {
            let Ok(message) = message else {
                return "it sent something that isn't a message".into();
            };
            let mut values = Reader::new(&message[wire::HEAD..]);
            let (Some(command), Some(tag)) = (values.number(), values.number()) else {
                // Sound itself. Nobody asked for it.
                continue;
            };
            match (command, tag) {
                (command::ERROR, HELLO..REQUESTS) => {
                    let code = values.number().unwrap_or(0);
                    return format!("it refuses to talk, with error {code}");
                }
                (command::REPLY, HELLO) => {
                    // The upper half has flags about shared memory.
                    let version = values.number().unwrap_or(0) & 0xffff;
                    if version < wire::OLDEST {
                        return format!("it speaks version {version} of the protocol");
                    }
                    let name = Writer::default()
                        .properties(&[("application.name", "Doma")])
                        .message(command::SET_CLIENT_NAME, NAME);
                    let listen = Writer::default()
                        .number(wire::EVENTS)
                        .message(command::SUBSCRIBE, LISTEN);
                    if let Err(e) = stream.write_all(&[name, listen].concat()).await {
                        return e.to_string();
                    }
                    ready = true;
                    stale = true;
                }
                (command::EVENT, _) => stale = true,
                (command::REPLY, SERVER) => answers.defaults = Some(defaults(&mut values)),
                (command::REPLY, SINKS) => answers.sinks = Some(devices(values, Kind::Output)),
                (command::REPLY, SOURCES) => {
                    let sources = devices(values, Kind::Input);
                    let answers = std::mem::take(&mut answers);
                    let sinks = answers.sinks.unwrap_or_default();
                    let (state, raw) =
                        put_together(answers.defaults.unwrap_or_default(), sinks, sources);
                    reading = false;
                    news.tell(state, raw);
                    for done in showing.drain(..) {
                        let _ = oneshot::Sender::send(done, Ok(()));
                    }
                }
                (command::REPLY, tag) => {
                    if let Some(done) = waiting.remove(&tag) {
                        worked.push(done);
                        stale = true;
                    }
                }
                (command::ERROR, tag) => {
                    if let Some(done) = waiting.remove(&tag) {
                        let code = values.number().unwrap_or(0);
                        let _ = done.send(Err(Refusal::Code(code)));
                    }
                }
                _ => {}
            }
        }
        if stale && !reading {
            (stale, reading) = (false, true);
            showing.append(&mut worked);
            let read = [
                Writer::default().message(command::GET_SERVER_INFO, SERVER),
                Writer::default().message(command::GET_SINKS, SINKS),
                Writer::default().message(command::GET_SOURCES, SOURCES),
            ];
            if let Err(e) = stream.write_all(&read.concat()).await {
                return e.to_string();
            }
        }
        tokio::select! {
            read = stream.read_buf(&mut buffer) => match read {
                Ok(0) => return "it hung up".into(),
                Ok(_) => {}
                Err(e) => return e.to_string(),
            },
            request = requests.recv() => {
                let Some(request) = request else {
                    return "nobody needs it any more".into();
                };
                if !ready {
                    let _ = request.done.send(Err(Refusal::Lost));
                    continue;
                }
                next = next.checked_add(1).unwrap_or(REQUESTS);
                waiting.insert(next, request.done);
                let message = request.values.message(request.command, next);
                if let Err(e) = stream.write_all(&message).await {
                    return e.to_string();
                }
            }
        }
    }
}

/// Takes the first whole message out of what has arrived.
pub(super) fn message(buffer: &mut Vec<u8>) -> Option<std::result::Result<Vec<u8>, ()>> {
    let length = u32::from_be_bytes(buffer.get(..4)?.try_into().ok()?) as usize;
    if length > wire::LONGEST {
        return Some(Err(()));
    }
    let whole = wire::HEAD + length;
    if buffer.len() < whole {
        return None;
    }
    let rest = buffer.split_off(whole);
    Some(Ok(std::mem::replace(buffer, rest)))
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// The names of the output and the input in use.
fn defaults(values: &mut Reader<'_>) -> (Option<String>, Option<String>) {
    // Name, version, user and computer, and the format of the samples
    if values.skip(5).is_none() {
        return (None, None);
    }
    let mut name = || values.text().flatten().map(text);
    (name(), name())
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Found {
    device: SoundDevice,
    volumes: Vec<u32>,
}

fn devices(mut values: Reader<'_>, kind: Kind) -> Vec<Found> {
    let mut found = Vec::new();
    while !values.is_empty() {
        match device(&mut values, kind) {
            Some(Some(device)) => found.push(device),
            Some(None) => {}
            None => {
                tracing::warn!("PipeWire describes a sound device in a way that Doma can't read");
                break;
            }
        }
    }
    found
}

/// `Some(None)` for something that nobody would call a loudspeaker or a microphone.
fn device(values: &mut Reader<'_>, kind: Kind) -> Option<Option<Found>> {
    values.skip(1)?;
    let id = values.text()?.map(text)?;
    let name = values.text()?.map(shown).unwrap_or_else(|| id.clone());
    // The format of the samples, the channels and the module
    values.skip(3)?;
    let volumes = values.volumes()?;
    let muted = values.flag()?;
    // A sink says which source has what it plays. A source says which sink it listens to, if it is one of those.
    let other = values.number()?;
    values.skip(4)?;
    let [form, bus] = values.properties(["device.form_factor", "device.bus"])?;
    // Latency, usual volume, state, steps and card
    values.skip(5)?;
    let mut ports = HashMap::new();
    for _ in 0..values.number()? {
        let port = values.text()?;
        let title = values.text()?.map(shown);
        values.skip(1)?;
        let available = values.number()?;
        values.skip(1)?;
        let sort = values.number()?;
        ports.insert(port, (title, available, sort));
    }
    let active = values.text()?;
    let formats = values.small()?;
    values.skip(formats.into())?;

    let count = ports.len();
    // 1: nothing is plugged in there
    let unplugged = count > 0 && ports.values().all(|(_, available, _)| *available == 1);
    let port = active.and_then(|active| ports.remove(&Some(active)));
    let monitor = kind == Kind::Input && other != wire::NONE;
    // PipeWire makes this one up if there is no device at all.
    if monitor || unplugged || id == "auto_null" || volumes.is_empty() {
        return Some(None);
    }
    let port_sort = port.as_ref().map(|(_, _, sort)| *sort);
    let sort = match (kind, form, port_sort) {
        (Kind::Input, ..) => Sort::Microphone,
        (_, Some(b"headphone" | b"headset" | b"hands-free"), _) => Sort::Headphones,
        (_, Some(b"tv"), _) => Sort::Screen,
        // Headphones, headset, handset, earpiece, handsfree
        (_, _, Some(3 | 6 | 7 | 8 | 17)) => Sort::Headphones,
        // HDMI, TV, video
        (_, _, Some(10 | 11 | 13)) => Sort::Screen,
        _ => Sort::Speaker,
    };
    let loudest = volumes.iter().copied().max().unwrap_or(0);
    let port = port.and_then(|(title, ..)| title);
    let bluetooth = bus == Some(b"bluetooth") || id.starts_with("bluez_");
    let on_board = matches!(bus, Some(b"pci" | b"platform"))
        || [".pci-", ".platform-"].iter().any(|bus| id.contains(bus));
    let built_in = on_board
        && match kind {
            // Not what is plugged into a line out
            Kind::Output => port_sort.is_none_or(|sort| sort != 4) || sort == Sort::Headphones,
            Kind::Input => !port.as_deref().is_some_and(is_socket),
        };
    Some(Some(Found {
        device: SoundDevice {
            id,
            name,
            port: port.filter(|_| count > 1),
            sort,
            percent: percent(loudest),
            muted,
            chosen: false,
            built_in,
            bluetooth,
        },
        volumes,
    }))
}

/// Whether this name of an input is that of a socket for a cable. It belongs to the same card, and what is plugged in there isn't
/// built in.
fn is_socket(title: &str) -> bool {
    let title = title.to_lowercase();
    let sockets = ["head", "front", "rear", "dock", "line", "external"];
    title == "microphone" || sockets.iter().any(|socket| title.contains(socket))
}

pub(super) fn percent(volume: u32) -> u8 {
    let percent = (u64::from(volume) * 100 + u64::from(wire::NORMAL) / 2) / u64::from(wire::NORMAL);
    percent.min(u8::MAX.into()) as u8
}

/// Makes the loudest channel this loud, and the others in proportion.
fn scale(volumes: &[u32], percent: u8) -> Vec<u32> {
    let wanted = u64::from(percent) * u64::from(wire::NORMAL) / 100;
    let loudest = volumes.iter().copied().max().unwrap_or(0);
    let scaled = |volume: &u32| match loudest {
        // From silence, all of them come back alike.
        0 => wanted,
        loudest => u64::from(*volume) * wanted / u64::from(loudest),
    };
    volumes.iter().map(|volume| scaled(volume) as u32).collect()
}

fn put_together(
    (sink, source): (Option<String>, Option<String>),
    sinks: Vec<Found>,
    sources: Vec<Found>,
) -> (SoundState, Raw) {
    let mut raw = Raw::new();
    let mut list = |found: Vec<Found>, chosen: Option<String>, kind| {
        let mut devices = Vec::new();
        for Found {
            mut device,
            volumes,
        } in found
        {
            device.chosen = chosen.as_ref() == Some(&device.id);
            raw.insert(device.id.clone(), (kind, volumes));
            devices.push(device);
        }
        sort(&mut devices);
        devices
    };
    let state = SoundState {
        available: true,
        outputs: list(sinks, sink, Kind::Output),
        inputs: list(sources, source, Kind::Input),
    };
    (state, raw)
}

impl PipeWire {
    fn find(&self, id: &str) -> Result<(Kind, Vec<u32>)> {
        if !self.state.borrow().available {
            return Err(words::missing());
        }
        self.raw.borrow().get(id).cloned().ok_or_else(words::gone)
    }

    async fn ask(&self, command: u32, values: Writer, doing: &str) -> Result<()> {
        let (done, answer) = oneshot::channel();
        let request = Request {
            command,
            values,
            done,
        };
        let asked = async {
            self.requests
                .send(request)
                .await
                .map_err(|_| Refusal::Lost)?;
            answer.await.unwrap_or(Err(Refusal::Lost))
        };
        understood(tokio::time::timeout(self.patience, asked).await, doing)
    }

    fn streams(&self, id: &str) -> Result<Vec<Stream>> {
        if !self.state.borrow().available {
            return Err(words::missing());
        }
        self.apps.of(id).ok_or_else(words::silent)
    }

    /// Waits until the list shows what a request has done.
    async fn app_shows(&self, id: &str, what: impl Fn(&SoundApp) -> bool) {
        let limit = self.patience.min(Duration::from_secs(1));
        shows(&self.apps.list.subscribe(), limit, |apps| {
            let app = apps.iter().find(|app| app.id == id);
            app.is_none_or(&what)
        })
        .await;
    }
}

#[async_trait::async_trait]
impl Sound for PipeWire {
    fn state(&self) -> watch::Receiver<SoundState> {
        self.state.clone()
    }

    async fn set_volume(&self, id: &str, percent: u8) -> Result<()> {
        let (kind, volumes) = self.find(id)?;
        let volumes = scale(&volumes, percent.min(LOUDEST));
        let command = match kind {
            Kind::Output => command::SET_SINK_VOLUME,
            Kind::Input => command::SET_SOURCE_VOLUME,
        };
        let values = Writer::default().number(wire::NONE).text(id);
        self.ask(command, values.volumes(&volumes), "change the volume")
            .await
    }

    async fn set_muted(&self, id: &str, muted: bool) -> Result<()> {
        let (kind, _) = self.find(id)?;
        let command = match kind {
            Kind::Output => command::SET_SINK_MUTE,
            Kind::Input => command::SET_SOURCE_MUTE,
        };
        let values = Writer::default().number(wire::NONE).text(id);
        self.ask(command, values.flag(muted), "mute this device")
            .await
    }

    async fn choose(&self, id: &str) -> Result<()> {
        let (kind, _) = self.find(id)?;
        let command = match kind {
            Kind::Output => command::SET_DEFAULT_SINK,
            Kind::Input => command::SET_DEFAULT_SOURCE,
        };
        self.ask(command, Writer::default().text(id), "use this device")
            .await?;
        // PipeWire only notes the wish. WirePlumber fulfils it a moment later, if the device can be used.
        let limit = self.patience.min(Duration::from_secs(1));
        shows(&self.state, limit, |state| {
            state.device(id).is_none_or(|device| device.chosen)
        })
        .await;
        Ok(())
    }

    fn apps(&self) -> Follow<Vec<SoundApp>> {
        let mut follows = self.follows.lock().unwrap_or_else(|e| e.into_inner());
        let task = follows.upgrade().unwrap_or_else(|| {
            let work = apps::follow(
                self.socket.clone(),
                self.state.clone(),
                Arc::clone(&self.apps),
            );
            // What somebody saw earlier may be over.
            self.apps.tell(Vec::new());
            Arc::new(Task::spawn_on(&self.runtime, work))
        });
        *follows = Arc::downgrade(&task);
        Follow {
            state: self.apps.list.subscribe(),
            _task: Some(task),
        }
    }

    async fn set_app_volume(&self, id: &str, percent: u8) -> Result<()> {
        let streams = self.streams(id)?;
        // All sounds of the app in proportion, as the channels of a device.
        let all = streams.iter().flat_map(|stream| &stream.volumes);
        let all: Vec<u32> = all.copied().collect();
        let percent = percent.min(LOUDEST);
        let mut scaled = scale(&all, percent).into_iter();
        for stream in &streams {
            let volumes: Vec<u32> = scaled.by_ref().take(stream.volumes.len()).collect();
            let values = Writer::default().number(stream.number).volumes(&volumes);
            let asked = self.ask(
                command::SET_SINK_INPUT_VOLUME,
                values,
                "change the volume of this app",
            );
            of_an_app(asked.await)?;
        }
        self.app_shows(id, |app| app.percent == percent).await;
        Ok(())
    }

    async fn set_app_muted(&self, id: &str, muted: bool) -> Result<()> {
        for stream in self.streams(id)? {
            let values = Writer::default().number(stream.number).flag(muted);
            let asked = self.ask(command::SET_SINK_INPUT_MUTE, values, "mute this app");
            of_an_app(asked.await)?;
        }
        self.app_shows(id, |app| app.muted == muted).await;
        Ok(())
    }

    fn level(&self, id: &str) -> Follow<Option<u8>> {
        let (tell, state) = watch::channel(None);
        let (socket, id) = (self.socket.clone(), id.to_owned());
        let task = Task::spawn_on(&self.runtime, async move {
            if let Err(why) = level::listen(&socket, &id, &tell).await {
                tracing::debug!("nothing comes from the microphone {id}: {why:?}");
            }
            tell.send_replace(None);
        });
        Follow {
            state,
            _task: Some(Arc::new(task)),
        }
    }

    async fn test(&self, id: &str) -> Result<()> {
        self.find(id)?;
        let played = chime::play(&self.socket, id);
        let limit = self.patience + chime::LENGTH;
        understood(
            tokio::time::timeout(limit, played).await,
            "play a sound on this device",
        )
    }
}

/// An answer in words for people.
pub(super) fn understood(
    answer: std::result::Result<std::result::Result<(), Refusal>, tokio::time::error::Elapsed>,
    doing: &str,
) -> Result<()> {
    match answer {
        Ok(Ok(())) => Ok(()),
        Ok(Err(Refusal::Lost)) => Err(words::missing()),
        Ok(Err(Refusal::Code(1))) => Err(Error::Denied(format!(
            "Your account isn't allowed to {doing}."
        ))),
        Ok(Err(Refusal::Code(5))) => Err(words::gone()),
        Ok(Err(Refusal::Code(code))) => Err(Error::Failed(format!(
            "Doma can't {doing}. PipeWire gives error {code}."
        ))),
        Err(_) => Err(Error::Timeout(format!(
            "PipeWire gave no answer when asked to {doing}. Try again."
        ))),
    }
}

/// What isn't there any more is an app, and no device.
fn of_an_app(answer: Result<()>) -> Result<()> {
    match answer {
        Err(Error::NotFound(_)) => Err(words::silent()),
        answer => answer,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_balance_stays() {
        let half = wire::NORMAL / 2;
        assert_eq!(scale(&[wire::NORMAL, half], 50), [half, half / 2]);
        assert_eq!(scale(&[half, half], 100), [wire::NORMAL; 2]);
        assert_eq!(scale(&[0, 0], 50), [half; 2]);
        assert_eq!(scale(&[wire::NORMAL, half], 0), [0, 0]);
    }

    #[test]
    fn a_volume_reads_back_as_it_was_set() {
        for wanted in 0..=LOUDEST {
            let volumes = scale(&[1234, 1234], wanted);
            assert_eq!(percent(volumes[0]), wanted);
        }
    }

    #[test]
    fn a_microphone_at_a_socket_isnt_built_in() {
        for (title, socket) in [
            ("Internal Microphone", false),
            ("Digital Microphone", false),
            ("Microphone", true),
            ("Headset Microphone", true),
            ("Headphones Stereo Microphone", true),
            ("Line In", true),
        ] {
            assert_eq!(is_socket(title), socket, "{title}");
        }
    }

    #[test]
    fn messages_can_arrive_in_pieces() {
        let first = Writer::default().number(1).message(command::EVENT, 7);
        let second = Writer::default().message(command::REPLY, 8);
        let all = [first.clone(), second.clone()].concat();
        let mut buffer = Vec::new();
        let mut found = Vec::new();
        for byte in all {
            buffer.push(byte);
            while let Some(message) = message(&mut buffer) {
                found.push(message.unwrap());
            }
        }
        assert_eq!(found, [first, second]);
        let mut endless = vec![0xff; 40];
        assert_eq!(message(&mut endless), Some(Err(())));
    }
}
