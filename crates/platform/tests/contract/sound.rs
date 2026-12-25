use crate::{PATIENCE, SHORT, contract, until, when};
use doma_platform::Error;
use doma_platform::sound::{FakeSound, LOUDEST, PipeWire, Sort, Sound, SoundDevice, SoundState};
use pulseaudio::protocol::port_info::{PortAvailable, PortDirection, PortInfo, PortType};
use pulseaudio::protocol::{
    self as pulse, ChannelVolume, Command, Prop, PulseError, SinkInfo, SourceInfo,
};
use std::any::Any;
use std::collections::VecDeque;
use std::ffi::CString;
use std::io::Cursor;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};
use tempfile::TempDir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::{mpsc, watch};

/// Everything around the adapter that a test can change.
#[async_trait::async_trait]
trait World: Sync {
    fn sound(&self) -> &dyn Sound;
    /// Somebody plugs in headphones, which take over.
    fn headphones(&self);
    fn pull(&self, id: &str);
    /// The buttons on the loudspeaker itself.
    fn buttons(&self, percent: u8, muted: bool);
    fn deny(&self);
    fn never(&self);
    fn hold(&self) -> Box<dyn Any + Send>;
    fn calls(&self) -> usize;
    async fn stop(&self);
    async fn start(&self);
}

contract!(
    knows_the_devices,
    changes_the_volume,
    mutes,
    follows_the_buttons_on_the_device,
    uses_headphones_when_they_come_and_can_go_back,
    a_refusal_changes_nothing,
    a_late_answer_blocks_nothing_else,
    gives_up_on_an_answer_that_never_comes,
    says_when_a_device_is_gone,
    survives_the_end_of_the_service,
);

const SPEAKER: &str = "fake-speaker";
const MICROPHONE: &str = "fake-microphone";
const PHONES: &str = "fake-headphones";

fn device(id: &str, name: &str, sort: Sort, chosen: bool) -> SoundDevice {
    SoundDevice {
        id: id.into(),
        name: name.into(),
        port: None,
        sort,
        percent: 60,
        muted: false,
        chosen,
    }
}

async fn knows_the_devices(world: &dyn World) {
    let now = world.sound().state().borrow().clone();
    let state = SoundState {
        available: true,
        outputs: vec![device(SPEAKER, "Speaker", Sort::Speaker, true)],
        inputs: vec![device(MICROPHONE, "Microphone", Sort::Microphone, true)],
    };
    assert_eq!(now, state);
}

async fn changes_the_volume(world: &dyn World) {
    let sound = world.sound();
    let state = sound.state();
    for percent in [35, 0, 100, 1, LOUDEST] {
        sound.set_volume(SPEAKER, percent).await.unwrap();
        assert_eq!(state.borrow().output().unwrap().percent, percent);
    }
    // Louder than that isn't possible, and isn't an error.
    sound.set_volume(SPEAKER, 255).await.unwrap();
    assert_eq!(state.borrow().output().unwrap().percent, LOUDEST);
    sound.set_volume(MICROPHONE, 80).await.unwrap();
    assert_eq!(state.borrow().input().unwrap().percent, 80);
}

async fn mutes(world: &dyn World) {
    let state = world.sound().state();
    for (id, muted) in [(SPEAKER, true), (MICROPHONE, true), (SPEAKER, false)] {
        world.sound().set_muted(id, muted).await.unwrap();
        assert_eq!(state.borrow().device(id).unwrap().muted, muted);
    }
    // The volume is still there afterwards.
    assert_eq!(state.borrow().device(SPEAKER).unwrap().percent, 60);
}

async fn follows_the_buttons_on_the_device(world: &dyn World) {
    let mut state = world.sound().state();
    for (percent, muted) in [(65, false), (65, true), (20, false)] {
        world.buttons(percent, muted);
        until(&mut state, |s| {
            s.output()
                .is_some_and(|d| (d.percent, d.muted) == (percent, muted))
        })
        .await;
    }
}

async fn uses_headphones_when_they_come_and_can_go_back(world: &dyn World) {
    let mut state = world.sound().state();
    world.headphones();
    let now = until(&mut state, |s| s.output().is_some_and(|d| d.id == PHONES)).await;
    let list: Vec<_> = now
        .outputs
        .iter()
        .map(|d| (d.name.as_str(), d.sort, d.chosen))
        .collect();
    assert_eq!(
        list,
        [
            ("Headphones", Sort::Headphones, true),
            ("Speaker", Sort::Speaker, false)
        ]
    );
    world.sound().choose(SPEAKER).await.unwrap();
    assert_eq!(state.borrow().output().unwrap().id, SPEAKER);
    assert_eq!(state.borrow().input().unwrap().id, MICROPHONE);
    world.sound().choose(PHONES).await.unwrap();
    world.pull(PHONES);
    until(&mut state, |s| {
        s.outputs.len() == 1 && s.output().is_some_and(|d| d.id == SPEAKER)
    })
    .await;
}

async fn a_refusal_changes_nothing(world: &dyn World) {
    let before = world.sound().state().borrow().clone();
    world.deny();
    let answer = world.sound().set_volume(SPEAKER, 20).await;
    assert!(matches!(answer, Err(Error::Denied(_))), "{answer:?}");
    assert_eq!(*world.sound().state().borrow(), before);
    world.sound().set_volume(SPEAKER, 20).await.unwrap();
}

async fn a_late_answer_blocks_nothing_else(world: &dyn World) {
    let mut state = world.sound().state();
    let gate = world.hold();
    let volume = world.sound().set_volume(SPEAKER, 20);
    tokio::pin!(volume);
    let others = async {
        when(|| world.calls() > 0).await;
        world.headphones();
        until(&mut state, |s| s.outputs.len() == 2).await;
        world.sound().set_muted(MICROPHONE, true).await.unwrap();
    };
    tokio::select! {
        biased;
        answer = &mut volume => panic!("it didn't wait: {answer:?}"),
        () = others => {}
    }
    assert_eq!(state.borrow().device(SPEAKER).unwrap().percent, 60);
    drop(gate);
    volume.await.unwrap();
    let now = state.borrow();
    assert_eq!(now.device(SPEAKER).unwrap().percent, 20);
    assert!(now.device(MICROPHONE).unwrap().muted);
}

async fn gives_up_on_an_answer_that_never_comes(world: &dyn World) {
    world.never();
    let answer = world.sound().set_volume(SPEAKER, 20).await;
    assert!(matches!(answer, Err(Error::Timeout(_))), "{answer:?}");
    // The next one gets its own answer, and not a late one.
    world.sound().set_muted(SPEAKER, true).await.unwrap();
}

async fn says_when_a_device_is_gone(world: &dyn World) {
    let mut state = world.sound().state();
    world.headphones();
    until(&mut state, |s| s.outputs.len() == 2).await;
    let gate = world.hold();
    let pull = async {
        when(|| world.calls() > 0).await;
        world.pull(PHONES);
        drop(gate);
    };
    let (answer, ()) = tokio::join!(world.sound().set_volume(PHONES, 20), pull);
    let gone = Err(Error::NotFound(
        "This sound device isn't there any more.".into(),
    ));
    assert_eq!(answer, gone);
    until(&mut state, |s| s.outputs.len() == 1).await;
    assert_eq!(world.sound().choose(PHONES).await, gone);
}

async fn survives_the_end_of_the_service(world: &dyn World) {
    let sound = world.sound();
    let mut state = sound.state();
    world.stop().await;
    let now = until(&mut state, |s| !s.available).await;
    assert_eq!(now, SoundState::default());
    for answer in [
        sound.set_volume(SPEAKER, 1).await,
        sound.set_muted(SPEAKER, true).await,
        sound.choose(SPEAKER).await,
    ] {
        assert!(matches!(answer, Err(Error::Unavailable(_))), "{answer:?}");
    }
    world.start().await;
    until(&mut state, |s| s.output().is_some()).await;
    sound.set_volume(SPEAKER, 45).await.unwrap();
}

// The fake

struct Fake(FakeSound);

impl Fake {
    async fn new() -> Fake {
        Fake(FakeSound::new().patience(PATIENCE))
    }
}

#[async_trait::async_trait]
impl World for Fake {
    fn sound(&self) -> &dyn Sound {
        &self.0
    }
    fn headphones(&self) {
        self.0
            .plug(device(PHONES, "Headphones", Sort::Headphones, true));
    }
    fn pull(&self, id: &str) {
        self.0.pull(id);
    }
    fn buttons(&self, percent: u8, muted: bool) {
        self.0.plug(SoundDevice {
            percent,
            muted,
            ..device(SPEAKER, "Speaker", Sort::Speaker, true)
        });
    }
    fn deny(&self) {
        self.0.script().deny();
    }
    fn never(&self) {
        self.0.script().never();
    }
    fn hold(&self) -> Box<dyn Any + Send> {
        Box::new(self.0.script().hold())
    }
    fn calls(&self) -> usize {
        self.0.script().calls().len()
    }
    async fn stop(&self) {
        self.0.stop();
    }
    async fn start(&self) {
        self.0.start();
    }
}

// PipeWire's stand-in. It speaks through a library that somebody else has written, so that a mistake in our own version of the
// protocol can't cancel itself out.

#[derive(Default)]
struct Room {
    sinks: Vec<SinkInfo>,
    sources: Vec<SourceInfo>,
    sink: String,
    source: String,
    next: VecDeque<Next>,
    calls: usize,
    /// Where to send events.
    listeners: Vec<mpsc::UnboundedSender<Vec<u8>>>,
}

enum Next {
    Deny,
    Never,
    Wait(watch::Receiver<()>),
}

struct Real {
    _folder: TempDir,
    socket: PathBuf,
    room: Arc<Mutex<Room>>,
    serving: Mutex<Option<tokio::task::JoinSet<()>>>,
    sound: PipeWire,
}

fn c(text: &str) -> CString {
    CString::new(text).unwrap()
}

fn volume(percent: u32) -> ChannelVolume {
    let mut volume = ChannelVolume::empty();
    for _ in 0..2 {
        volume.push(pulse::Volume::from_u32_clamped(percent * 0x10000 / 100));
    }
    volume
}

fn sink(index: u32, id: &str, name: &str, form: &str) -> SinkInfo {
    let mut sink = SinkInfo::new_dummy(index);
    sink.name = c(id);
    sink.description = Some(c(name));
    sink.cvolume = volume(60);
    sink.monitor_source_index = Some(index + 100);
    sink.driver = Some(c("PipeWire"));
    sink.props.set(Prop::DeviceFormFactor, c(form));
    sink.props.set(Prop::DeviceBus, c("usb"));
    sink
}

fn source(index: u32, id: &str, name: &str) -> SourceInfo {
    SourceInfo {
        index,
        name: c(id),
        description: Some(c(name)),
        sample_spec: sink(0, "x", "x", "x").sample_spec,
        channel_map: pulse::ChannelMap::stereo(),
        cvolume: volume(60),
        ..SourceInfo::default()
    }
}

/// PipeWire's events say what has changed. The adapter only needs to know that something has.
fn tell(room: &mut Room, facility: pulse::SubscriptionEventFacility) {
    let event = pulse::SubscriptionEvent {
        event_facility: facility,
        event_type: pulse::SubscriptionEventType::Changed,
        index: Some(1),
    };
    let mut message = Vec::new();
    pulse::write_command_message(
        &mut message,
        u32::MAX,
        &Command::SubscribeEvent(event),
        pulse::MAX_VERSION,
    )
    .unwrap();
    room.listeners
        .retain(|listener| listener.send(message.clone()).is_ok());
}

use pulse::SubscriptionEventFacility as Facility;

impl Real {
    async fn new() -> Real {
        let folder = tempfile::tempdir().unwrap();
        let mut monitor = source(101, "fake-speaker.monitor", "Monitor of Speaker");
        monitor.monitor_of_sink_index = Some(1);
        let room = Room {
            sinks: vec![sink(1, SPEAKER, "Speaker", "internal")],
            sources: vec![monitor, source(2, MICROPHONE, "Microphone")],
            sink: SPEAKER.into(),
            source: MICROPHONE.into(),
            ..Room::default()
        };
        let room = Arc::new(Mutex::new(room));
        let socket = folder.path().join("pulse/native");
        let serving = Mutex::new(Some(serve(&socket, &room)));
        let sound = PipeWire::with(&socket, PATIENCE).await;
        Real {
            _folder: folder,
            socket,
            room,
            serving,
            sound,
        }
    }

    fn room(&self) -> MutexGuard<'_, Room> {
        self.room.lock().unwrap()
    }
}

fn serve(socket: &PathBuf, room: &Arc<Mutex<Room>>) -> tokio::task::JoinSet<()> {
    std::fs::create_dir_all(socket.parent().unwrap()).unwrap();
    let _ = std::fs::remove_file(socket);
    let listener = UnixListener::bind(socket).unwrap();
    let room = Arc::clone(room);
    let mut serving = tokio::task::JoinSet::new();
    serving.spawn(async move {
        let mut clients = tokio::task::JoinSet::new();
        while let Ok((client, _)) = listener.accept().await {
            clients.spawn(talk(client, Arc::clone(&room)));
        }
    });
    serving
}

async fn talk(client: UnixStream, room: Arc<Mutex<Room>>) {
    let (mut read, mut write) = client.into_split();
    let (send, mut messages) = mpsc::unbounded_channel::<Vec<u8>>();
    // They end with the connection.
    let mut work = tokio::task::JoinSet::new();
    work.spawn(async move {
        while let Some(message) = messages.recv().await {
            // In two pieces, as they can arrive on a busy computer.
            let (first, second) = message.split_at(message.len() / 2);
            if write.write_all(first).await.is_err()
                || write.flush().await.is_err()
                || write.write_all(second).await.is_err()
            {
                break;
            }
        }
    });
    loop {
        let mut head = [0; pulse::DESCRIPTOR_SIZE];
        if read.read_exact(&mut head).await.is_err() {
            return;
        }
        let length = pulse::read_descriptor(&mut Cursor::new(&head))
            .unwrap()
            .length;
        let mut message = head.to_vec();
        message.resize(head.len() + length as usize, 0);
        read.read_exact(&mut message[head.len()..]).await.unwrap();
        let (tag, command) =
            pulse::read_command_message(&mut Cursor::new(&message), pulse::MAX_VERSION).unwrap();
        // Each request is answered on its own, whenever that is.
        work.spawn(answer(Arc::clone(&room), send.clone(), tag, command));
    }
}

async fn answer(
    room: Arc<Mutex<Room>>,
    send: mpsc::UnboundedSender<Vec<u8>>,
    tag: u32,
    command: Command,
) {
    let reading = matches!(
        command,
        Command::Auth(_)
            | Command::SetClientName(_)
            | Command::Subscribe(_)
            | Command::GetServerInfo
            | Command::GetSinkInfoList
            | Command::GetSourceInfoList
    );
    let next = match reading {
        true => None,
        false => {
            let mut room = room.lock().unwrap();
            room.calls += 1;
            room.next.pop_front()
        }
    };
    let mut reply = Vec::new();
    match next {
        None => {}
        Some(Next::Deny) => {
            pulse::write_error(&mut reply, tag, &PulseError::AccessDenied).unwrap();
            let _ = send.send(reply);
            return;
        }
        Some(Next::Never) => return,
        Some(Next::Wait(mut gate)) => while gate.changed().await.is_ok() {},
    }
    let mut room = room.lock().unwrap();
    let version = pulse::MAX_VERSION;
    let ok = |found: bool, reply: &mut Vec<u8>| match found {
        true => pulse::write_ack_message(reply, tag).unwrap(),
        false => pulse::write_error(reply, tag, &PulseError::NoEntity).unwrap(),
    };
    let mut changed = None;
    match command {
        Command::Auth(params) => {
            assert_eq!(
                (
                    params.cookie.len(),
                    params.supports_shm,
                    params.supports_memfd
                ),
                (256, false, false)
            );
            let hello = pulse::AuthReply {
                version,
                use_memfd: false,
                use_shm: false,
            };
            pulse::write_reply_message(&mut reply, tag, &hello, version).unwrap();
        }
        Command::SetClientName(name) => {
            assert_eq!(name.get(Prop::ApplicationName), Some(&b"Doma\0"[..]));
            pulse::write_reply_message(
                &mut reply,
                tag,
                &pulse::SetClientNameReply { client_id: 1 },
                version,
            )
            .unwrap();
        }
        Command::Subscribe(mask) => {
            let all = pulse::SubscriptionMask::SINK
                | pulse::SubscriptionMask::SOURCE
                | pulse::SubscriptionMask::SERVER;
            assert_eq!(mask, all);
            room.listeners.push(send.clone());
            ok(true, &mut reply);
        }
        Command::GetServerInfo => {
            let info = pulse::ServerInfo {
                server_name: Some(c("PulseAudio (on PipeWire 1.6.12)")),
                default_sink_name: Some(c(&room.sink)),
                default_source_name: Some(c(&room.source)),
                ..pulse::ServerInfo::default()
            };
            pulse::write_reply_message(&mut reply, tag, &info, version).unwrap();
        }
        Command::GetSinkInfoList => {
            pulse::write_reply_message(&mut reply, tag, &room.sinks, version).unwrap()
        }
        Command::GetSourceInfoList => {
            pulse::write_reply_message(&mut reply, tag, &room.sources, version).unwrap()
        }
        Command::SetSinkVolume(params) => {
            let sink = room
                .sinks
                .iter_mut()
                .find(|sink| Some(&sink.name) == params.device_name.as_ref());
            assert!(
                sink.as_ref().is_none_or(
                    |sink| sink.cvolume.channels().len() == params.volume.channels().len()
                )
            );
            ok(
                sink.map(|sink| sink.cvolume = params.volume).is_some(),
                &mut reply,
            );
            changed = Some(Facility::Sink);
        }
        Command::SetSourceVolume(params) => {
            let source = room
                .sources
                .iter_mut()
                .find(|source| Some(&source.name) == params.device_name.as_ref());
            ok(
                source
                    .map(|source| source.cvolume = params.volume)
                    .is_some(),
                &mut reply,
            );
            changed = Some(Facility::Source);
        }
        Command::SetSinkMute(params) => {
            let sink = room
                .sinks
                .iter_mut()
                .find(|sink| Some(&sink.name) == params.device_name.as_ref());
            ok(
                sink.map(|sink| sink.muted = params.mute).is_some(),
                &mut reply,
            );
            changed = Some(Facility::Sink);
        }
        Command::SetSourceMute(params) => {
            let source = room
                .sources
                .iter_mut()
                .find(|source| Some(&source.name) == params.device_name.as_ref());
            ok(
                source.map(|source| source.muted = params.mute).is_some(),
                &mut reply,
            );
            changed = Some(Facility::Source);
        }
        Command::SetDefaultSink(name) => {
            ok(true, &mut reply);
            // WirePlumber does it, a moment later.
            room.sink = name.into_string().unwrap();
            changed = Some(Facility::Server);
        }
        Command::SetDefaultSource(name) => {
            ok(true, &mut reply);
            room.source = name.into_string().unwrap();
            changed = Some(Facility::Server);
        }
        other => panic!("nobody told the mock about {other:?}"),
    }
    let _ = send.send(reply);
    if let Some(changed) = changed {
        tell(&mut room, changed);
    }
}

#[async_trait::async_trait]
impl World for Real {
    fn sound(&self) -> &dyn Sound {
        &self.sound
    }
    fn headphones(&self) {
        let mut room = self.room();
        room.sinks.push(sink(3, PHONES, "Headphones", "headphone"));
        tell(&mut room, Facility::Sink);
        room.sink = PHONES.into();
        tell(&mut room, Facility::Server);
    }
    fn pull(&self, id: &str) {
        let mut room = self.room();
        room.sinks.retain(|sink| sink.name != c(id));
        room.sink = SPEAKER.into();
        tell(&mut room, Facility::Sink);
    }
    fn buttons(&self, percent: u8, muted: bool) {
        let mut room = self.room();
        room.sinks[0].cvolume = volume(percent.into());
        room.sinks[0].muted = muted;
        tell(&mut room, Facility::Sink);
    }
    fn deny(&self) {
        self.room().next.push_back(Next::Deny);
    }
    fn never(&self) {
        self.room().next.push_back(Next::Never);
    }
    fn hold(&self) -> Box<dyn Any + Send> {
        let (gate, waiting) = watch::channel(());
        self.room().next.push_back(Next::Wait(waiting));
        Box::new(gate)
    }
    fn calls(&self) -> usize {
        self.room().calls
    }
    async fn stop(&self) {
        let serving = self.serving.lock().unwrap().take();
        serving.unwrap().shutdown().await;
        // The folder goes as well, as at the end of a session.
        std::fs::remove_dir_all(self.socket.parent().unwrap()).unwrap();
    }
    async fn start(&self) {
        *self.serving.lock().unwrap() = Some(serve(&self.socket, &self.room));
    }
}

// What only the real adapter has to deal with

#[tokio::test]
async fn keeps_the_balance() {
    crate::soon(async {
        let real = Real::new().await;
        let mut left = ChannelVolume::empty();
        left.push(pulse::Volume::from_u32_clamped(0x8000));
        left.push(pulse::Volume::from_u32_clamped(0x4000));
        {
            let mut room = real.room();
            room.sinks[0].cvolume = left;
            tell(&mut room, Facility::Sink);
        }
        let mut state = real.sound.state();
        until(&mut state, |s| s.output().is_some_and(|d| d.percent == 50)).await;
        real.sound.set_volume(SPEAKER, 100).await.unwrap();
        let volumes: Vec<u32> = real.room().sinks[0]
            .cvolume
            .channels()
            .iter()
            .map(|v| v.as_u32())
            .collect();
        assert_eq!(volumes, [0x10000, 0x8000]);
    })
    .await;
}

#[tokio::test]
async fn shows_the_socket_in_use_and_hides_empty_ones() {
    crate::soon(async {
        let real = Real::new().await;
        let port = |name: &str, title: &str, port_type, available| PortInfo {
            name: c(name),
            port_type,
            description: Some(c(title)),
            dir: PortDirection::Input,
            priority: 100,
            available,
            availability_group: Some(c("Legacy")),
        };
        {
            let mut room = real.room();
            let mut laptop = sink(5, "alsa_output.pci", "Built-in Audio", "internal");
            laptop.ports = vec![
                port(
                    "speaker",
                    "Speaker",
                    PortType::Speaker,
                    PortAvailable::Unknown,
                ),
                port(
                    "headphones",
                    "Headphones",
                    PortType::Headphones,
                    PortAvailable::Yes,
                ),
            ];
            laptop.active_port = 1;
            let mut screen = sink(6, "alsa_output.hdmi", "Radeon", "x");
            screen.ports = vec![port("hdmi", "HDMI", PortType::Hdmi, PortAvailable::No)];
            let mut other = sink(7, "alsa_output.hdmi2", "Studio 27", "x");
            other.ports = vec![port("hdmi", "HDMI", PortType::Hdmi, PortAvailable::Yes)];
            room.sinks = vec![
                laptop,
                screen,
                other,
                sink(8, "auto_null", "Dummy Output", "x"),
            ];
            room.sink = "alsa_output.pci".into();
            tell(&mut room, Facility::Sink);
        }
        let mut state = real.sound.state();
        let now = until(&mut state, |s| s.outputs.len() != 1).await;
        let list: Vec<_> = now
            .outputs
            .iter()
            .map(|d| (d.name.as_str(), d.port.as_deref(), d.sort))
            .collect();
        assert_eq!(
            list,
            [
                ("Built-in Audio", Some("Headphones"), Sort::Headphones),
                ("Studio 27", None, Sort::Screen)
            ]
        );
    })
    .await;
}

#[tokio::test]
async fn a_program_that_starts_before_pipewire_finds_it_later() {
    crate::soon(async {
        let folder = tempfile::tempdir().unwrap();
        // Not even the folder is there yet.
        let socket = folder.path().join("pulse/native");
        let sound = PipeWire::with(&socket, PATIENCE).await;
        let mut state = sound.state();
        assert!(!state.borrow().available);
        let room = Room {
            sinks: vec![sink(1, SPEAKER, "Speaker", "internal")],
            sink: SPEAKER.into(),
            ..Room::default()
        };
        let _serving = serve(&socket, &Arc::new(Mutex::new(room)));
        until(&mut state, |s| s.output().is_some()).await;
    })
    .await;
}

#[tokio::test]
async fn others_on_the_socket_do_no_harm() {
    crate::soon(async {
        let folder = tempfile::tempdir().unwrap();
        let socket = folder.path().join("pulse/native");
        std::fs::create_dir_all(socket.parent().unwrap()).unwrap();
        let listener = UnixListener::bind(&socket).unwrap();
        let sound = tokio::spawn({
            let socket = socket.clone();
            async move { PipeWire::with(&socket, SHORT).await }
        });
        // One hangs up, one talks nonsense, one says nothing at all.
        drop(listener.accept().await.unwrap());
        let (mut second, _) = listener.accept().await.unwrap();
        second.write_all(&[0xff; 64]).await.unwrap();
        let _silent = listener.accept().await.unwrap();
        drop(second);
        let sound = sound.await.unwrap();
        assert!(!sound.state().borrow().available);
        let answer = sound.set_volume(SPEAKER, 10).await;
        assert!(matches!(answer, Err(Error::Unavailable(_))), "{answer:?}");
    })
    .await;
}

/// The same promises, kept by PipeWire itself, as far as it can be made to do things.
///
/// These need `pipewire`, `wireplumber`, `pipewire-pulse` and `pactl`, and a computer without sound hardware, such as a
/// container or a VM: WirePlumber takes over every sound card it can find. Run them there with `--ignored`.
mod pipewire {
    use super::*;
    use crate::bus::Bus;
    use std::process::{Child, Command as Program, Stdio};

    struct PipeWireItself {
        folder: TempDir,
        bus: Bus,
        daemons: Mutex<Vec<Child>>,
        /// The number of the module that stands for the headphones.
        phones: Mutex<String>,
        sound: Option<PipeWire>,
    }

    impl Drop for PipeWireItself {
        fn drop(&mut self) {
            self.end();
        }
    }

    impl PipeWireItself {
        async fn new() -> PipeWireItself {
            // The folder is there without a card, too.
            let cards = std::fs::read_dir("/dev/snd").into_iter().flatten();
            let mut names = cards.map(|file| file.unwrap().file_name());
            assert!(
                !names.any(|name| name.to_string_lossy().starts_with("control")),
                "run this where there is no sound card"
            );
            let mut world = PipeWireItself {
                folder: tempfile::tempdir().unwrap(),
                bus: Bus::start(),
                daemons: Mutex::default(),
                phones: Mutex::default(),
                sound: None,
            };
            let socket = world.folder.path().join("pulse/native");
            let sound = PipeWire::with(&socket, crate::DEADLINE).await;
            world.start().await;
            let mut state = sound.state();
            until(&mut state, |s| s.outputs.len() == 1 && s.inputs.len() == 1).await;
            until(&mut state, |s| s.output().is_some_and(|d| d.percent == 60)).await;
            until(&mut state, |s| s.input().is_some_and(|d| d.percent == 60)).await;
            world.sound = Some(sound);
            world
        }

        fn program(&self, name: &str) -> Program {
            let mut program = Program::new(name);
            let folder = self.folder.path();
            program
                .env_clear()
                .env("PATH", std::env::var_os("PATH").unwrap())
                .env("HOME", folder)
                .env("XDG_RUNTIME_DIR", folder)
                .env("DBUS_SESSION_BUS_ADDRESS", self.bus.address())
                .env("DBUS_SYSTEM_BUS_ADDRESS", self.bus.address())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            program
        }

        fn pactl(&self, words: &[&str]) -> String {
            let mut program = self.program("pactl");
            let output = program.stdout(Stdio::piped()).args(words).output().unwrap();
            assert!(output.status.success(), "pactl {words:?}");
            String::from_utf8(output.stdout).unwrap()
        }

        /// Returns the number of its module.
        fn null_sink(&self, id: &str, name: &str, more: &[&str], properties: &str) -> String {
            let name = format!("sink_properties='device.description={name} {properties}'");
            let id = format!("sink_name={id}");
            let load = ["load-module", "module-null-sink", &id, &name];
            self.pactl(&[&load, more].concat()).trim().to_owned()
        }

        fn end(&self) {
            for mut daemon in self.daemons.lock().unwrap().drain(..).rev() {
                let _ = daemon.kill();
                let _ = daemon.wait();
            }
        }
    }

    #[async_trait::async_trait]
    impl World for PipeWireItself {
        fn sound(&self) -> &dyn Sound {
            self.sound.as_ref().unwrap()
        }
        fn headphones(&self) {
            let properties = "device.form-factor=headphone priority.session=2000";
            *self.phones.lock().unwrap() = self.null_sink(PHONES, "Headphones", &[], properties);
            self.pactl(&["set-sink-volume", PHONES, "60%"]);
        }
        fn pull(&self, id: &str) {
            assert_eq!(id, PHONES);
            self.pactl(&["unload-module", &self.phones.lock().unwrap()]);
        }
        fn buttons(&self, percent: u8, muted: bool) {
            self.pactl(&["set-sink-volume", SPEAKER, &format!("{percent}%")]);
            self.pactl(&["set-sink-mute", SPEAKER, if muted { "1" } else { "0" }]);
        }
        fn deny(&self) {
            unreachable!("PipeWire allows everything to its owner");
        }
        fn never(&self) {
            unreachable!("PipeWire answers");
        }
        fn hold(&self) -> Box<dyn Any + Send> {
            unreachable!("PipeWire answers");
        }
        fn calls(&self) -> usize {
            unreachable!("PipeWire doesn't count");
        }
        async fn stop(&self) {
            self.end();
        }
        async fn start(&self) {
            for (name, socket) in [
                ("pipewire", "pipewire-0"),
                ("wireplumber", ""),
                ("pipewire-pulse", "pulse/native"),
            ] {
                let mut program = self.program(name);
                if name == "wireplumber" {
                    program.args(["-p", "main-embedded"]);
                }
                self.daemons.lock().unwrap().push(program.spawn().unwrap());
                let socket = self.folder.path().join(socket);
                crate::soon(when(|| {
                    std::os::unix::net::UnixStream::connect(&socket).is_ok() || socket.is_dir()
                }))
                .await;
            }
            self.furnish();
        }
    }

    impl PipeWireItself {
        fn furnish(&self) {
            self.null_sink(SPEAKER, "Speaker", &[], "device.form-factor=internal");
            let microphone = [
                "media.class=Audio/Source/Virtual",
                "channel_map=front-left,front-right",
            ];
            self.null_sink(
                MICROPHONE,
                "Microphone",
                &microphone,
                "device.form-factor=microphone",
            );
            self.pactl(&["set-sink-volume", SPEAKER, "60%"]);
            self.pactl(&["set-source-volume", MICROPHONE, "60%"]);
        }
    }

    macro_rules! itself {
        ($($promise:ident),+ $(,)?) => {
            $(#[tokio::test]
            #[ignore = "needs PipeWire, and a computer without a sound card"]
            async fn $promise() {
                crate::soon(super::$promise(&PipeWireItself::new().await)).await;
            })+
        };
    }

    itself!(
        knows_the_devices,
        changes_the_volume,
        mutes,
        follows_the_buttons_on_the_device,
        uses_headphones_when_they_come_and_can_go_back,
        survives_the_end_of_the_service,
    );
}
