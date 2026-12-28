use crate::{PATIENCE, SHORT, contract, until, when};
use doma_platform::Error;
use doma_platform::sound::{
    Clip, FakeSound, LOUDEST, PipeWire, Sort, Sound, SoundApp, SoundDevice, SoundState,
};
use pulseaudio::protocol::port_info::{PortAvailable, PortDirection, PortInfo, PortType};
use pulseaudio::protocol::{
    self as pulse, ChannelVolume, Command, Prop, PulseError, SinkInfo, SinkInputInfo, SourceInfo,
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
    /// From now on, only these sounds play.
    async fn plays(&self, sounds: &[Plays<'_>]);
    /// Somebody speaks this loudly, from 0 to 100.
    fn speak(&self, level: u8);
    /// How many listen to the microphone.
    fn listeners(&self) -> usize;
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
    knows_what_plays_right_now,
    changes_the_volume_of_an_app,
    listens_only_while_somebody_wants_to_know,
    a_microphone_that_isnt_there_has_no_level,
    plays_a_sound_to_try_a_loudspeaker,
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
        built_in: false,
        bluetooth: false,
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

/// A sound of an app: name, title, percent and whether it is muted.
type Plays<'a> = (&'a str, &'a str, u8, bool);

const FILM: Plays = ("Firefox", "A film", 100, false);
const SONG: Plays = ("Audacity", "Harbor.flac", 80, true);

fn named(apps: &[SoundApp], name: &str) -> SoundApp {
    let found = apps.iter().find(|app| app.name == name);
    found
        .unwrap_or_else(|| panic!("no {name} in {apps:?}"))
        .clone()
}

async fn knows_what_plays_right_now(world: &dyn World) {
    world.plays(&[FILM, SONG]).await;
    let mut apps = world.sound().apps();
    let now = apps.until(|apps| apps.len() == 2).await.unwrap();
    for (name, title, percent, muted) in [FILM, SONG] {
        let app = named(&now, name);
        assert_eq!(
            (app.title.as_deref(), app.percent, app.muted),
            (Some(title), percent, muted)
        );
        assert!(app.icons.contains(&name.to_lowercase()), "{app:?}");
    }
    world.plays(&[SONG]).await;
    let now = apps.until(|apps| apps.len() == 1).await.unwrap();
    assert_eq!(now[0].name, "Audacity");
    world.plays(&[]).await;
    apps.until(Vec::is_empty).await.unwrap();
}

async fn changes_the_volume_of_an_app(world: &dyn World) {
    let sound = world.sound();
    world.plays(&[FILM, SONG]).await;
    let mut apps = sound.apps();
    let now = apps.until(|apps| apps.len() == 2).await.unwrap();
    let id = named(&now, "Firefox").id;
    for percent in [35, 0, 100] {
        sound.set_app_volume(&id, percent).await.unwrap();
        assert_eq!(named(&apps.now(), "Firefox").percent, percent);
    }
    sound.set_app_muted(&id, true).await.unwrap();
    assert!(named(&apps.now(), "Firefox").muted);
    assert_eq!(named(&apps.now(), "Audacity").percent, 80);
    // The loudspeaker stays as it is.
    assert_eq!(sound.state().borrow().output().unwrap().percent, 60);
    world.plays(&[]).await;
    apps.until(Vec::is_empty).await.unwrap();
    let silent = Err(Error::NotFound(
        "This app doesn't play anything any more.".into(),
    ));
    assert_eq!(sound.set_app_volume(&id, 20).await, silent);
}

async fn listens_only_while_somebody_wants_to_know(world: &dyn World) {
    assert_eq!(world.listeners(), 0);
    world.speak(50);
    let mut level = world.sound().level(MICROPHONE);
    level.until(|level| *level == Some(50)).await.unwrap();
    assert_eq!(world.listeners(), 1);
    world.speak(20);
    level.until(|level| *level == Some(20)).await.unwrap();
    drop(level);
    when(|| world.listeners() == 0).await;
}

async fn a_microphone_that_isnt_there_has_no_level(world: &dyn World) {
    let mut level = world.sound().level("nothing");
    // It ends, or stays silent.
    while let Some(level) = level.next().await {
        assert_eq!(level, None);
    }
    assert_eq!(world.listeners(), 0);
}

async fn plays_a_sound_to_try_a_loudspeaker(world: &dyn World) {
    world.sound().test(SPEAKER).await.unwrap();
    let gone = Err(Error::NotFound(
        "This sound device isn't there any more.".into(),
    ));
    assert_eq!(world.sound().test(PHONES).await, gone);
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
    async fn plays(&self, sounds: &[Plays<'_>]) {
        let app = |(name, title, percent, muted): &Plays<'_>| SoundApp {
            id: name.to_lowercase(),
            name: (*name).into(),
            icons: vec![name.to_lowercase()],
            title: Some((*title).into()),
            percent: *percent,
            muted: *muted,
        };
        self.0.play(sounds.iter().map(app).collect());
    }
    fn speak(&self, level: u8) {
        self.0.speak(level);
    }
    fn listeners(&self) -> usize {
        self.0.listeners()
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
    plays: Vec<SinkInputInfo>,
    level: u8,
    /// Those who listen to the microphone.
    hear: Vec<mpsc::UnboundedSender<Vec<u8>>>,
    /// How much of the sound for a test has arrived.
    heard: usize,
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

/// What an app plays, with its name and that of its program.
fn playing(index: u32, (name, title, percent, muted): Plays<'_>) -> SinkInputInfo {
    let mut sound = SinkInputInfo {
        index,
        name: c(title),
        cvolume: volume(percent.into()),
        muted,
        ..SinkInputInfo::default()
    };
    sound.props.set(Prop::ApplicationName, c(name));
    let binary = c(&name.to_lowercase());
    sound.props.set(Prop::ApplicationProcessBinary, binary);
    sound.props.set(Prop::MediaName, c(title));
    sound
}

/// The loudest moment of what somebody says, on the channel of the stream.
fn spoken(level: u8) -> Vec<u8> {
    let loudest = (f32::from(level) / 100.0).powi(3).to_le_bytes();
    let mut message = Vec::new();
    pulse::write_memblock(&mut message, 5, &loudest, 0).unwrap();
    message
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
        let head = pulse::read_descriptor(&mut Cursor::new(&head)).unwrap();
        if head.channel != u32::MAX {
            room.lock().unwrap().heard += head.length as usize;
            continue;
        }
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
            | Command::GetSinkInputInfoList
            | Command::CreateRecordStream(_)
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
            assert!(mask == all || mask == pulse::SubscriptionMask::SINK_INPUT);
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
        Command::GetSinkInputInfoList => {
            pulse::write_reply_message(&mut reply, tag, &room.plays, version).unwrap()
        }
        Command::SetSinkInputVolume(params) => {
            let mut plays = room.plays.iter_mut();
            let sound = plays.find(|sound| sound.index == params.index);
            ok(
                sound.map(|sound| sound.cvolume = params.volume).is_some(),
                &mut reply,
            );
            changed = Some(Facility::SinkInput);
        }
        Command::SetSinkInputMute(params) => {
            let mut plays = room.plays.iter_mut();
            let sound = plays.find(|sound| sound.index == params.index);
            ok(
                sound.map(|sound| sound.muted = params.mute).is_some(),
                &mut reply,
            );
            changed = Some(Facility::SinkInput);
        }
        Command::CreateRecordStream(params) => {
            let name = params.source_name.clone().unwrap();
            assert_eq!(params.sample_spec.format, pulse::SampleFormat::Float32Le);
            assert_eq!(params.sample_spec.channels, 1);
            // It gets the loudest moments and not what somebody says.
            assert!(params.flags.peak_detect && params.sample_spec.sample_rate < 20);
            assert!(params.flags.no_move && params.source_index.is_none());
            match room.sources.iter().any(|source| source.name == name) {
                true => {
                    let stream = pulse::CreateRecordStreamReply {
                        channel: 5,
                        sample_spec: params.sample_spec,
                        channel_map: params.channel_map,
                        ..pulse::CreateRecordStreamReply::default()
                    };
                    pulse::write_reply_message(&mut reply, tag, &stream, version).unwrap();
                    reply.extend(spoken(room.level));
                    room.hear.push(send.clone());
                }
                false => ok(false, &mut reply),
            }
        }
        Command::CreatePlaybackStream(params) => {
            assert_eq!(params.sample_spec.format, pulse::SampleFormat::S16Le);
            let volume = params.cvolume.unwrap().channels()[0].as_u32();
            match params.sink_name.clone() {
                Some(name) => {
                    assert!(room.sinks.iter().any(|sink| sink.name == name));
                    assert!(params.flags.no_move && volume == 0x10000);
                }
                // A sound for something that happens goes where everything goes.
                None => assert!(!params.flags.no_move && volume < 0x10000),
            }
            assert!(params.buffer_attr.target_length <= 4 << 20);
            let stream = pulse::CreatePlaybackStreamReply {
                channel: 3,
                requested_bytes: params.buffer_attr.target_length,
                sample_spec: params.sample_spec,
                channel_map: params.channel_map,
                ..pulse::CreatePlaybackStreamReply::default()
            };
            pulse::write_reply_message(&mut reply, tag, &stream, version).unwrap();
        }
        Command::DrainPlaybackStream(channel) => {
            // More than a second, with two channels of 16 bits
            assert!(channel == 3 && room.heard > 48_000 * 4, "{}", room.heard);
            ok(true, &mut reply);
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
    async fn plays(&self, sounds: &[Plays<'_>]) {
        let mut room = self.room();
        room.plays = sounds
            .iter()
            .zip(30..)
            .map(|(sound, index)| playing(index, *sound))
            .collect();
        tell(&mut room, Facility::SinkInput);
    }
    fn speak(&self, level: u8) {
        let mut room = self.room();
        room.level = level;
        for listener in &room.hear {
            let _ = listener.send(spoken(level));
        }
    }
    fn listeners(&self) -> usize {
        let mut room = self.room();
        room.hear.retain(|listener| !listener.is_closed());
        room.hear.len()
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
async fn plays_a_file_and_leaves_no_connection() {
    crate::soon(async {
        let real = Real::new().await;
        // As much as PipeWire ever gets at once: ten seconds, with a quarter of the numbers.
        let mut file = b"RIFF\0\0\0\0WAVEfmt \x10\0\0\0\x01\0\x02\0".to_vec();
        file.extend(192_000u32.to_le_bytes());
        file.extend((192_000u32 * 4).to_le_bytes());
        file.extend([4, 0, 16, 0]);
        file.extend(b"data\0\0\0\0");
        file.resize(file.len() + 192_000 * 4 * 10, 1);
        let clip = Clip::parse(&file).unwrap();
        clip.play_at(&real.socket, 40).await.unwrap();
        assert_eq!(real.room().heard, 48_000 * 4 * 10);
        real.stop().await;
        let gone = clip.play_at(&real.socket, 40).await.unwrap_err();
        assert!(matches!(gone, Error::Unavailable(_)), "{gone:?}");
    })
    .await;
}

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

#[tokio::test]
async fn an_app_with_several_sounds_is_one() {
    crate::soon(async {
        let real = Real::new().await;
        real.plays(&[FILM, ("Firefox", "A song", 50, true), SONG])
            .await;
        // It waits, and nobody hears it. The next one is a filter in PipeWire, and the last one Doma's own.
        {
            let mut room = real.room();
            let mut waits = playing(40, ("Player", "A film", 100, false));
            waits.corked = true;
            let filter = SinkInputInfo {
                index: 41,
                cvolume: volume(100),
                ..SinkInputInfo::default()
            };
            let own = playing(42, ("Doma", "Test", 100, false));
            room.plays.extend([waits, filter, own]);
        }
        let mut apps = real.sound.apps();
        let now = apps.until(|apps| !apps.is_empty()).await.unwrap();
        let names: Vec<_> = now.iter().map(|app| app.name.as_str()).collect();
        assert_eq!(names, ["Firefox", "Audacity"]);
        let firefox = &now[0];
        assert_eq!(
            (firefox.title.as_deref(), firefox.percent, firefox.muted),
            (None, 100, false)
        );
        // Both get quieter alike.
        real.sound.set_app_volume(&firefox.id, 50).await.unwrap();
        real.sound.set_app_muted(&firefox.id, true).await.unwrap();
        let sounds: Vec<_> = real.room().plays[..2]
            .iter()
            .map(|sound| (sound.cvolume.channels()[0].as_u32(), sound.muted))
            .collect();
        assert_eq!(sounds, [(0x8000, true), (0x4000, true)]);
    })
    .await;
}

#[tokio::test]
async fn nobody_looks_at_apps_that_nobody_follows() {
    crate::soon(async {
        let real = Real::new().await;
        let listeners = || {
            let mut room = real.room();
            room.listeners.retain(|listener| !listener.is_closed());
            room.listeners.len()
        };
        assert_eq!(listeners(), 1);
        real.plays(&[FILM]).await;
        let (mut first, mut second) = (real.sound.apps(), real.sound.apps());
        first.until(|apps| apps.len() == 1).await.unwrap();
        second.until(|apps| apps.len() == 1).await.unwrap();
        // Both share a connection.
        assert_eq!(listeners(), 2);
        drop(first);
        real.plays(&[FILM, SONG]).await;
        second.until(|apps| apps.len() == 2).await.unwrap();
        // It comes back with PipeWire.
        real.stop().await;
        second.until(Vec::is_empty).await.unwrap();
        real.start().await;
        second.until(|apps| apps.len() == 2).await.unwrap();
        drop(second);
        when(|| listeners() == 1).await;
    })
    .await;
}

#[tokio::test]
async fn a_window_can_ask_from_its_own_thread() {
    crate::soon(async {
        let real = Real::new().await;
        real.plays(&[FILM]).await;
        real.room().level = 50;
        let sound = &real.sound;
        let ask = || (sound.apps(), sound.level(MICROPHONE));
        let asked = std::thread::scope(|threads| threads.spawn(ask).join());
        let (mut apps, mut level) = asked.unwrap();
        apps.until(|apps| apps.len() == 1).await.unwrap();
        level.until(|level| *level == Some(50)).await.unwrap();
    })
    .await;
}

#[tokio::test]
async fn built_in_parts_have_names_that_people_know() {
    crate::soon(async {
        let real = Real::new().await;
        {
            let mut room = real.room();
            let mut chip = source(10, "alsa_input.10", "Sunrise Point");
            chip.props.set(Prop::DeviceBus, c("pci"));
            let headset = source(12, "bluez_input.00:11:22", "Headset");
            let mut laptop = sink(5, "alsa_output.pci", "Sunrise Point", "internal");
            laptop.props.set(Prop::DeviceBus, c("pci"));
            room.sinks = vec![laptop];
            room.sources = vec![chip, headset];
            tell(&mut room, Facility::Source);
        }
        let mut state = real.sound.state();
        let now = until(&mut state, |s| s.inputs.len() == 2).await;
        let mut titles: Vec<_> = now
            .outputs
            .iter()
            .chain(&now.inputs)
            .map(|device| (device.title(), device.bluetooth))
            .collect();
        titles.sort();
        assert_eq!(
            titles,
            [
                ("Built-in loudspeakers".into(), false),
                ("Built-in microphone".into(), false),
                ("Headset".into(), true),
            ]
        );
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
        /// The programs that play something.
        playing: Mutex<Vec<Child>>,
        /// Whether WirePlumber keeps what somebody chose.
        remembers: bool,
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
                playing: Mutex::default(),
                remembers: false,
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
            let mut all = self.playing.lock().unwrap().split_off(0);
            all.extend(self.daemons.lock().unwrap().drain(..).rev());
            for mut daemon in all {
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
        async fn plays(&self, sounds: &[Plays<'_>]) {
            self.play(sounds, "/dev/zero");
        }
        fn speak(&self, _: u8) {
            unreachable!("nobody is in the room");
        }
        fn listeners(&self) -> usize {
            self.pactl(&["list", "short", "source-outputs"])
                .lines()
                .count()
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
                if name == "wireplumber" && !self.remembers {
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
            self.microphone(MICROPHONE, "Microphone");
            self.pactl(&["set-sink-volume", SPEAKER, "60%"]);
            self.pactl(&["set-source-volume", MICROPHONE, "60%"]);
        }
    }

    impl PipeWireItself {
        /// Ends what played, and plays these. `samples` is a file, over and over again.
        fn play(&self, sounds: &[Plays<'_>], samples: &str) {
            let mut playing = self.playing.lock().unwrap();
            for mut program in playing.drain(..) {
                let _ = program.kill();
                let _ = program.wait();
            }
            for (name, title, percent, muted) in sounds {
                let before = self.pactl(&["list", "short", "sink-inputs"]);
                let binary = format!(
                    "--property=application.process.binary={}",
                    name.to_lowercase()
                );
                let mut program = self.program("pacat");
                program.args(["--playback", "--raw", "--device", SPEAKER, &binary]);
                program.args(["--client-name", name, "--stream-name", title, samples]);
                playing.push(program.spawn().unwrap());
                let number = loop {
                    let now = self.pactl(&["list", "short", "sink-inputs"]);
                    let new = now.lines().find(|line| !before.contains(line));
                    if let Some(number) = new.and_then(|line| line.split('\t').next()) {
                        break number.to_owned();
                    }
                };
                self.pactl(&["set-sink-input-volume", &number, &format!("{percent}%")]);
                let muted = if *muted { "1" } else { "0" };
                self.pactl(&["set-sink-input-mute", &number, muted]);
            }
        }

        fn microphone(&self, id: &str, name: &str) {
            let more = [
                "media.class=Audio/Source/Virtual",
                "channel_map=front-left,front-right",
            ];
            self.null_sink(id, name, &more, "device.form-factor=microphone");
        }
    }

    #[tokio::test]
    #[ignore = "needs PipeWire, and a computer without a sound card"]
    async fn a_tone_has_a_level_and_silence_has_none() {
        crate::soon(async {
            let world = PipeWireItself::new().await;
            // What the loudspeaker plays, instead of a microphone in a room.
            let heard = format!("{SPEAKER}.monitor");
            let tone = world.folder.path().join("tone");
            // Louder and louder, again and again
            let sample = |at: i16| match at / 100 % 2 {
                0 => 4096 + at / 2,
                _ => -4096 - at / 2,
            };
            let samples: Vec<u8> = (0..30_000i16)
                .flat_map(|at| sample(at).to_le_bytes())
                .collect();
            let samples = samples.repeat(100);
            std::fs::write(&tone, samples).unwrap();
            let mut level = world.sound().level(&heard);
            level.until(|level| *level == Some(0)).await.unwrap();
            assert_eq!(world.listeners(), 1);
            world.play(&[FILM], tone.to_str().unwrap());
            level.until(|level| *level > Some(30)).await.unwrap();
            // A few times a second, and not with every piece of sound.
            let begun = std::time::Instant::now();
            for _ in 0..12 {
                level.next().await.unwrap();
            }
            let took = begun.elapsed().as_millis();
            assert!((600..4000).contains(&took), "{took} ms");
            world.play(&[], "");
            level.until(|level| *level == Some(0)).await.unwrap();
            drop(level);
            when(|| world.listeners() == 0).await;
        })
        .await;
    }

    #[tokio::test]
    #[ignore = "needs PipeWire, and a computer without a sound card"]
    async fn a_file_is_heard_as_loud_as_it_should_be_and_nothing_stays_open() {
        crate::soon(async {
            let world = PipeWireItself::new().await;
            let socket = world.folder.path().join("pulse/native");
            // As much as PipeWire ever gets at once.
            let mut file = b"RIFF\0\0\0\0WAVEfmt \x10\0\0\0\x01\0\x02\0".to_vec();
            file.extend(192_000u32.to_le_bytes());
            file.extend((192_000u32 * 4).to_le_bytes());
            file.extend([4, 0, 16, 0]);
            file.extend(b"data\0\0\0\0");
            for at in 0..192_000 * 10 {
                let wave = (at as f32 * std::f32::consts::TAU / 400.0).sin() * 16_000.0;
                file.extend([(wave as i16).to_le_bytes(); 2].concat());
            }
            let clip = Clip::parse(&file).unwrap();
            let open = |what: &str| world.pactl(&["list", "short", what]).lines().count();
            let before = open("clients");
            let mut loud = Vec::new();
            for percent in [100, 40] {
                let mut level = world.sound().level(&format!("{SPEAKER}.monitor"));
                level.until(|level| *level == Some(0)).await.unwrap();
                let begun = std::time::Instant::now();
                let mut plays = std::pin::pin!(clip.play_at(&socket, percent));
                let mut heard = 0;
                loop {
                    tokio::select! {
                        played = &mut plays => break played.unwrap(),
                        Some(now) = level.next() => heard = heard.max(now.unwrap_or(0)),
                    }
                }
                let took = begun.elapsed().as_secs_f32();
                assert!((9.5..13.0).contains(&took), "{took} s");
                loud.push(heard);
            }
            assert!(loud[0] > loud[1] + 20, "{loud:?}");
            when(|| open("sink-inputs") == 0 && open("clients") == before).await;
        })
        .await;
    }

    #[tokio::test]
    #[ignore = "needs PipeWire, and a computer without a sound card"]
    async fn a_choice_stays_after_a_restart() {
        crate::soon(async {
            let mut world = PipeWireItself::new().await;
            // The other profile forgets everything, so that the tests don't get in each other's way.
            world.remembers = true;
            world.end();
            world.start().await;
            let other = "fake-headset";
            let furnish = async || {
                let mut state = world.sound().state();
                world.headphones();
                world.microphone(other, "Headset");
                let all = |s: &SoundState| s.outputs.len() == 2 && s.inputs.len() == 2;
                until(&mut state, all).await;
            };
            furnish().await;
            let mut state = world.sound().state();
            for (output, input) in [(PHONES, other), (SPEAKER, MICROPHONE), (PHONES, other)] {
                world.sound().choose(output).await.unwrap();
                world.sound().choose(input).await.unwrap();
                let chosen = |s: &SoundState| {
                    s.output().is_some_and(|d| d.id == output)
                        && s.input().is_some_and(|d| d.id == input)
                };
                until(&mut state, chosen).await;
                // WirePlumber writes a moment later.
                let folder = world.folder.path().join(".local/state/wireplumber");
                crate::soon(when(|| {
                    let kept = std::fs::read_to_string(folder.join("default-nodes"));
                    let kept = kept.unwrap_or_default();
                    kept.contains(&format!("audio.sink={output}"))
                        && kept.contains(&format!("audio.source={input}"))
                }))
                .await;
                world.stop().await;
                until(&mut state, |s| !s.available).await;
                world.start().await;
                furnish().await;
                until(&mut state, chosen).await;
            }
        })
        .await;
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
        knows_what_plays_right_now,
        changes_the_volume_of_an_app,
        plays_a_sound_to_try_a_loudspeaker,
    );
}
