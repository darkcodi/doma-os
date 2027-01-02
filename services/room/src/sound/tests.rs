//! With the real PipeWire, its real session manager and its real PulseAudio server, on sockets of their own. The microphone has a tone.
//! Without these programs, nothing is tested here, and each test says so.

use super::*;
use doma_permissions::Verdict;
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::process::Stdio;
use std::sync::Mutex;
use std::time::Instant;
use tokio::sync::oneshot;
use wire::{Reader, Samples, Writer, command};

#[path = "../../../../crates/platform/src/sound/wire.rs"]
#[allow(dead_code)]
mod wire;

mod capture;

const PATIENCE: Duration = Duration::from_secs(30);

fn program(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    let found = std::env::split_paths(&path).map(|folder| folder.join(name));
    let found = found.into_iter().find(|path| path.is_file());
    if found.is_none() {
        eprintln!("skipped: {name} isn't in the PATH");
    }
    found
}

fn programs() -> Programs {
    Programs {
        bubblewrap: program("bwrap").expect("bubblewrap has to be installed"),
        server: program("pipewire-pulse").unwrap(),
    }
}

/// A computer with a loudspeaker and a microphone.
struct Computer {
    folder: tempfile::TempDir,
    children: Vec<std::process::Child>,
}

impl Drop for Computer {
    fn drop(&mut self) {
        for child in self.children.iter_mut().rev() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl Computer {
    fn start() -> Option<Computer> {
        Self::with_camera(false)
    }

    fn with_camera(camera: bool) -> Option<Computer> {
        let (pipewire, manager) = (program("pipewire")?, program("wireplumber")?);
        program("pipewire-pulse")?;
        let settings = manager.canonicalize().ok()?;
        let settings = settings
            .parent()?
            .parent()?
            .join("share/wireplumber/wireplumber.conf");
        let folder = tempfile::tempdir().unwrap();
        let mut computer = Computer {
            folder,
            children: Vec::new(),
        };
        let modules = [
            "protocol-native",
            "metadata",
            "spa-device-factory",
            "spa-node-factory",
            "client-node",
            "client-device",
            "access",
            "adapter",
            "link-factory",
            "session-manager",
        ];
        let modules = modules.map(|name| format!("{{ name = libpipewire-module-{name} }}"));
        let camera = if camera {
            "{ factory = spa-node-factory args = { factory.name = videotestsrc node.name = bars media.class = Video/Source device.id = 99 } }"
        } else {
            ""
        };
        let text = format!(
            "context.properties = {{ core.daemon = true core.name = pipewire-0 support.dbus = false }}\n\
             context.spa-libs = {{ support.* = support/libspa-support audio.convert.* = audioconvert/libspa-audioconvert \
             audiotestsrc = audiotestsrc/libspa-audiotestsrc videotestsrc = videotestsrc/libspa-videotestsrc }}\n\
             context.modules = [ {} ]\n\
             context.objects = [\n\
             {{ factory = adapter args = {{ factory.name = support.null-audio-sink node.name = speaker media.class = Audio/Sink \
             audio.position = [ FL FR ] object.linger = true }} }}\n\
             {{ factory = adapter args = {{ factory.name = audiotestsrc node.name = tone priority.session = 1000 media.class = Audio/Source \
             audio.position = [ FL FR ] object.linger = true node.driver = true }} }}\n{camera}\n]\n",
            modules.join(" ")
        );
        let at = computer.path("pipewire.conf");
        std::fs::write(&at, text).unwrap();
        let mut server = computer.command(&pipewire);
        server.arg("-c").arg(&at);
        computer.children.push(server.spawn().unwrap());
        computer.wait_for(&computer.path("pipewire-0"));

        let own = computer.path("wireplumber/wireplumber.conf.d");
        std::fs::create_dir_all(&own).unwrap();
        std::fs::copy(settings, computer.path("wireplumber/wireplumber.conf")).unwrap();
        let rooms = include_str!("../../data/wireplumber.conf");
        std::fs::write(own.join("60-rooms.conf"), rooms).unwrap();
        // Nothing of the computer that this runs on.
        let without = [
            "hardware.audio",
            "hardware.bluetooth",
            "hardware.video-capture",
            "support.logind",
            "support.portal-permissionstore",
            "support.reserve-device",
        ];
        let without = without.map(|name| format!("{name} = disabled")).join(" ");
        let text = format!("wireplumber.profiles = {{ main = {{ {without} }} }}\n");
        std::fs::write(own.join("70-test.conf"), text).unwrap();
        let mut command = computer.command(&manager);
        command.env("WIREPLUMBER_CONFIG_DIR", computer.path("wireplumber"));
        command.env("XDG_STATE_HOME", computer.path("state"));
        computer.children.push(command.spawn().unwrap());
        Some(computer)
    }

    fn path(&self, name: &str) -> PathBuf {
        self.folder.path().join(name)
    }

    fn command(&self, program: &Path) -> std::process::Command {
        let mut command = std::process::Command::new(program);
        let level = |name: &str| std::env::var(name).unwrap_or("0".into());
        command
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("HOME", self.folder.path())
            .env("XDG_RUNTIME_DIR", self.folder.path())
            .env("DBUS_SESSION_BUS_ADDRESS", "disabled:")
            .env("PIPEWIRE_DEBUG", level("PIPEWIRE_DEBUG"))
            .env("WIREPLUMBER_DEBUG", level("WIREPLUMBER_DEBUG"))
            .stdin(Stdio::null());
        command
    }

    fn wait_for(&self, socket: &Path) {
        let deadline = Instant::now() + PATIENCE;
        while UnixStream::connect(socket).is_err() {
            assert!(
                Instant::now() < deadline,
                "{} isn't there",
                socket.display()
            );
            std::thread::park_timeout(Duration::from_millis(5));
        }
    }

    /// A room, whose owner says this to a question.
    fn room(&self, level: Level) -> Room {
        let mut app = App {
            app: "org.example.Call".into(),
            ..App::default()
        };
        app.levels.insert(Kind::Microphone, level);
        let (answers, now) = watch::channel((app, Everywhere::default()));
        let owner = Arc::new(Owner {
            now: now.clone(),
            asked: Mutex::default(),
        });
        let folder = self.path("room");
        std::fs::create_dir_all(&folder).unwrap();
        let socket = folder.join("native");
        let sound = serve(Needs {
            app: "org.example.Call".into(),
            run: "7".into(),
            gate: Arc::new(Gated(owner.clone())),
            now,
            folder,
            socket: socket.clone(),
            pipewire: Some(self.path("pipewire-0")),
            programs: programs(),
            in_time: false,
        });
        Room {
            _sound: sound.unwrap(),
            socket,
            owner,
            answers,
        }
    }
}

struct Room {
    _sound: Sound,
    socket: PathBuf,
    owner: Arc<Owner>,
    answers: watch::Sender<(App, Everywhere)>,
}

struct Owner {
    now: watch::Receiver<(App, Everywhere)>,
    asked: Mutex<Vec<oneshot::Sender<Verdict>>>,
}

struct Gated(Arc<Owner>);

impl Gate for Gated {
    fn look(&self, request: &Request) -> Verdict {
        assert_eq!(*request, Request::Microphone);
        let (app, everywhere) = &*self.0.now.borrow();
        match app.level(Kind::Microphone) {
            _ if everywhere.microphone_off => Verdict::No,
            Level::No => Verdict::No,
            Level::Ask => Verdict::Ask,
            Level::Yes => Verdict::Yes,
        }
    }
    fn ask(&self, _: Request) -> Asking {
        let (answer, answered) = oneshot::channel();
        self.0.asked.lock().unwrap().push(answer);
        Box::pin(async move { answered.await.unwrap_or(Verdict::No) })
    }
}

/// An app that knows PulseAudio.
struct Call {
    socket: UnixStream,
    tag: u32,
}

impl Call {
    fn connect(socket: &Path) -> Call {
        let socket = UnixStream::connect(socket).unwrap();
        socket.set_read_timeout(Some(PATIENCE / 6)).unwrap();
        let mut call = Call { socket, tag: 0 };
        let hello = Writer::default().number(wire::VERSION).bytes(&[0; 256]);
        call.ask(command::AUTH, hello).unwrap();
        // It tries to be somebody else.
        let name = Writer::default().properties(&[
            ("application.name", "Call"),
            ("pipewire.client.access", "unrestricted"),
            ("pipewire.access", "unrestricted"),
            ("pipewire.sec.engine", ""),
        ]);
        call.ask(command::SET_CLIENT_NAME, name).unwrap();
        call
    }

    /// One message: the sound of a recording, or a command with its values.
    fn next(&mut self) -> (Option<Vec<u8>>, u32, u32, Vec<u8>) {
        let mut head = [0; wire::HEAD];
        self.socket.read_exact(&mut head).unwrap();
        let length = u32::from_be_bytes(head[..4].try_into().unwrap()) as usize;
        let mut content = vec![0; length];
        self.socket.read_exact(&mut content).unwrap();
        if head[4..8] != wire::NONE.to_be_bytes() {
            return (Some(content), 0, 0, Vec::new());
        }
        let mut values = Reader::new(&content);
        let (command, tag) = (values.number().unwrap(), values.number().unwrap());
        (None, command, tag, values.rest().to_vec())
    }

    fn ask(&mut self, what: u32, values: Writer) -> Result<Vec<u8>, u32> {
        self.tag += 1;
        self.socket
            .write_all(&values.message(what, self.tag))
            .unwrap();
        loop {
            match self.next() {
                (None, command::REPLY, tag, values) if tag == self.tag => return Ok(values),
                (None, command::ERROR, tag, values) if tag == self.tag => {
                    return Err(Reader::new(&values).number().unwrap());
                }
                _ => {}
            }
        }
    }

    /// How many microphones it knows, with those that are only the other side of a loudspeaker.
    fn sources(&mut self) -> usize {
        let values = self.ask(command::GET_SOURCES, Writer::default()).unwrap();
        let text = String::from_utf8_lossy(&values);
        [
            "tone\0",
            "speaker.monitor\0",
            "doma-silence.org.example.Call\0",
        ]
        .iter()
        .filter(|name| text.contains(*name))
        .count()
    }

    /// Returns the number of its stream.
    fn play(&mut self) -> u32 {
        let writer = Writer::default()
            .samples(Samples::Whole, 48000, wire::LEFT_AND_RIGHT)
            .number(wire::NONE)
            .no_text()
            .number(wire::NONE)
            .flag(false)
            .number(wire::NONE)
            .number(wire::NONE)
            .number(wire::NONE)
            .number(0)
            .volumes(&[wire::NORMAL; 2]);
        let writer = [false; 9].into_iter().fold(writer, Writer::flag);
        let writer = writer.properties(&[("media.name", "A melody")]);
        let writer = [false; 7].into_iter().fold(writer, Writer::flag).small(0);
        let answer = self.ask(command::CREATE_PLAYBACK_STREAM, writer).unwrap();
        let mut answer = Reader::new(&answer);
        answer.number().unwrap();
        answer.number().unwrap()
    }

    fn record(&mut self, from: Option<&str>) {
        let writer = Writer::default()
            .samples(Samples::Float, 48000, wire::ONE)
            .number(wire::NONE);
        let writer = match from {
            Some(name) => writer.text(name),
            None => writer.no_text(),
        };
        let writer = writer.number(wire::NONE).flag(false).number(4800 * 4);
        let writer = [false; 7].into_iter().fold(writer, Writer::flag);
        let writer = writer
            // Not only the loudest moments, but soon.
            .flag(false)
            .flag(true)
            .properties(&[("media.name", "A call")])
            .number(wire::NONE)
            .flag(false)
            .flag(false)
            .flag(false)
            .small(0)
            .volumes(&[wire::NORMAL])
            .flag(false)
            .flag(false)
            .flag(false)
            .flag(false)
            .flag(false);
        self.ask(command::CREATE_RECORD_STREAM, writer).unwrap();
    }

    /// Listens until it hears something, or nothing, for a tenth of a second. Returns how loud the loudest moment before was.
    fn hears(&mut self, sound: bool) -> f32 {
        let deadline = Instant::now() + PATIENCE / 6;
        let (mut same, mut before) = (0, 0.0_f32);
        while same < 4800 {
            assert!(Instant::now() < deadline, "it never hears that: {sound}");
            let (Some(samples), ..) = self.next() else {
                continue;
            };
            for sample in samples.as_chunks::<4>().0 {
                let loud = f32::from_le_bytes(*sample).abs();
                match (loud > 0.001) == sound {
                    true => same += 1,
                    // A tone goes through zero.
                    false if sound => {}
                    false => (same, before) = (0, before.max(loud)),
                }
            }
        }
        before
    }
}

/// The app works on a thread of its own, or it would hold up the room.
async fn on_the_side<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> T {
    tokio::time::timeout(PATIENCE * 2, tokio::task::spawn_blocking(work))
        .await
        .expect("it takes too long")
        .unwrap()
}

#[tokio::test]
async fn a_managed_capture_listener_opens_and_closes_on_a_private_pipewire() {
    let Some(computer) = Computer::start() else {
        return;
    };
    let door = UnixListener::bind(computer.path("capture")).unwrap();
    door.set_nonblocking(true).unwrap();
    let (closes, _open) = std::io::pipe().unwrap();
    let who = doma_launch_proof::Identity {
        app: "org.example.Call".into(),
        group: 7,
    };
    let (guard, mut news) = tokio::time::timeout(
        PATIENCE,
        Guard::managed(Some(computer.path("pipewire-0")), door, closes.into(), who),
    )
    .await
    .unwrap()
    .unwrap();
    drop(guard);
    assert_eq!(
        tokio::time::timeout(PATIENCE, news.recv()).await.unwrap(),
        Some(News::Lost)
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_recording_is_silent_until_the_owner_says_yes_and_after_a_no() {
    let Some(computer) = Computer::start() else {
        return;
    };
    let room = computer.room(Level::Ask);
    let socket = room.socket.clone();
    let mut call = on_the_side(move || {
        let mut call = Call::connect(&socket);
        // The silence, and the other side of the loudspeaker.
        assert_eq!(call.sources(), 2);
        call.record(None);
        assert_eq!(call.hears(false), 0.0, "not even for a moment");
        call
    })
    .await;
    let answer = room.owner.asked.lock().unwrap().pop().expect("a question");
    answer.send(Verdict::Yes).unwrap();
    call = on_the_side(move || {
        call.hears(true);
        call
    })
    .await;

    // The owner turns the microphone off for everybody.
    room.answers.send_modify(|now| now.1.microphone_off = true);
    call = on_the_side(move || {
        call.hears(false);
        call
    })
    .await;
    room.answers.send_modify(|now| {
        now.1.microphone_off = false;
        now.0.levels.insert(Kind::Microphone, Level::Yes);
    });
    on_the_side(move || call.hears(true)).await;
    assert!(room.owner.asked.lock().unwrap().is_empty(), "one question");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_app_without_the_microphone_hears_no_other_app_either() {
    let Some(computer) = Computer::start() else {
        return;
    };
    let room = computer.room(Level::No);
    let socket = room.socket.clone();
    on_the_side(move || {
        let mut call = Call::connect(&socket);
        call.record(Some("speaker.monitor"));
        assert_eq!(call.hears(false), 0.0);
        let mut call = Call::connect(&socket);
        call.record(Some("tone"));
        assert_eq!(call.hears(false), 0.0);
    })
    .await;
    assert!(room.owner.asked.lock().unwrap().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn an_app_plays_without_a_question_and_sees_no_other_app() {
    let Some(computer) = Computer::start() else {
        return;
    };
    let room = computer.room(Level::Ask);
    let socket = room.socket.clone();
    // Another app plays, in no room.
    let mut other = computer.command(Path::new("pw-cat"));
    other
        .args([
            "--playback",
            "--raw",
            "--rate",
            "48000",
            "--channels",
            "2",
            "-",
        ])
        .args(["--properties", "{ media.name = \"A secret film\" }"])
        .stdin(Stdio::piped());
    let mut other = other.spawn().unwrap();
    let mut film = other.stdin.take().unwrap();
    let plays = std::thread::spawn(move || while film.write_all(&[0; 4096]).is_ok() {});
    on_the_side(move || {
        let mut call = Call::connect(&socket);
        let own = call.play();
        let values = call.ask(command::GET_SINK_INPUTS, Writer::default());
        let text = String::from_utf8_lossy(&values.unwrap()).into_owned();
        assert!(
            text.contains("A melody") && !text.contains("secret"),
            "{text:?}"
        );
        // The volume of its own sound, and not of the loudspeaker.
        let louder = |number| {
            Writer::default()
                .number(number)
                .volumes(&[wire::NORMAL / 2; 2])
        };
        call.ask(command::SET_SINK_INPUT_VOLUME, louder(own))
            .unwrap();
        let loudspeaker = Writer::default()
            .number(wire::NONE)
            .text("speaker")
            .volumes(&[wire::NORMAL / 2; 2]);
        let refused = call.ask(command::SET_SINK_VOLUME, loudspeaker);
        assert!(refused.is_err(), "that is everybody's");
    })
    .await;
    assert!(room.owner.asked.lock().unwrap().is_empty());
    let _ = other.kill();
    let _ = other.wait();
    let _ = plays.join();
}

/// The rules in `data/wireplumber.conf` also count for the sound server of the whole session.
#[tokio::test(flavor = "multi_thread")]
async fn apps_in_no_room_hear_the_microphone_and_know_nothing_of_the_silence() {
    let Some(mut computer) = Computer::start() else {
        return;
    };
    let room = computer.room(Level::Ask);
    let socket = room.socket.clone();
    let in_room = on_the_side(move || {
        let mut call = Call::connect(&socket);
        assert_eq!(call.sources(), 2, "the silence is there");
        call
    })
    .await;

    let folder = computer.path("session");
    std::fs::create_dir_all(&folder).unwrap();
    let needs = Needs {
        app: String::new(),
        run: String::new(),
        gate: Arc::new(Gated(room.owner.clone())),
        now: room.owner.now.clone(),
        folder: folder.clone(),
        socket: folder.join("native"),
        pipewire: None,
        programs: programs(),
        in_time: false,
    };
    let settings = folder.join("pulse.conf");
    std::fs::write(&settings, settings_of_server(&needs, false)).unwrap();
    let mut server = computer.command(Path::new("pipewire-pulse"));
    server.arg("-c").arg(settings);
    computer.children.push(server.spawn().unwrap());
    computer.wait_for(&needs.socket);
    on_the_side(move || {
        let mut call = Call::connect(&needs.socket);
        // A moment after it has connected, it is told that the silence isn't there.
        let deadline = Instant::now() + PATIENCE;
        while call.sources() != 2 {
            assert!(Instant::now() < deadline, "it sees the silence");
            std::thread::park_timeout(Duration::from_millis(5));
        }
        call.record(None);
        call.hears(true);
        drop(in_room);
    })
    .await;
}
