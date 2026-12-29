//! Sound, the microphone and the camera. Owned by the worker `desktop`.
//!
//! Apps find a PulseAudio server, as almost all of them know that, and ALSA leads there, too. PipeWire itself isn't in the room. The
//! server is `pipewire-pulse`, one for each room, which runs outside of it and starts when the app wants sound for the first time.
//! What the app sees through it is in [`guard`].
//!
//! While the owner hasn't allowed the microphone, the app hears silence. With **Ask**, the first recording is the question. The app
//! records silence meanwhile, and its microphone after a yes, without starting again.

mod camera;
pub mod guard;

use crate::{Extras, Room};
use anyhow::{Context, Result};
use doma_permissions::{App, Asking, Everywhere, Gate, Kind, Level, Request, Verdict};
use futures_util::StreamExt;
use futures_util::stream::FuturesUnordered;
use guard::{Guard, News};
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::unix::AsyncFd;
use tokio::process::{Child, Command};
use tokio::sync::watch;
use tokio::task::JoinHandle;

/// Where the plugins of ALSA are, which lead to PulseAudio. `nix/modules/rooms.nix` puts them there.
const ALSA: &str = "/run/current-system/doma/room-alsa";
/// After a server that has failed, nobody gets the next one before this.
const PAUSE: Duration = Duration::from_secs(2);

/// Lives as long as the room does.
#[derive(Debug)]
pub struct Sound {
    task: JoinHandle<()>,
    camera: Option<JoinHandle<()>>,
}

impl Drop for Sound {
    fn drop(&mut self) {
        // With it goes the server.
        self.task.abort();
        if let Some(camera) = &self.camera {
            camera.abort();
        }
    }
}

/// Everything that a room's sound needs to know.
pub struct Needs {
    pub app: String,
    pub run: String,
    pub gate: Arc<dyn Gate>,
    /// See [`Room::now`].
    pub now: watch::Receiver<(App, Everywhere)>,
    /// A folder of this room, outside of it.
    pub folder: PathBuf,
    /// Where apps connect.
    pub socket: PathBuf,
    /// The socket of PipeWire. `None`: the usual one.
    pub pipewire: Option<PathBuf>,
    pub server: PathBuf,
}

/// Before the room is made. Puts its socket into [`Room::own_runtime`].
pub async fn open(room: &Arc<Room>, extras: &mut Extras) -> Result<Sound> {
    let folder = room.own_runtime.join("pulse");
    std::fs::create_dir_all(&folder)?;
    let needs = Needs {
        app: room.app.clone(),
        run: room.run.clone(),
        gate: room.gate.clone(),
        now: room.now.clone(),
        folder: room.folder.clone(),
        socket: folder.join("native"),
        pipewire: Some(room.runtime.join("pipewire-0")),
        server: crate::tool("pipewire-pulse"),
    };
    let mut sound = serve(needs)?;
    let (bus, app) = (room.bus.clone(), room.app.clone());
    sound.camera = Some(camera::follow(bus, app, room.now.clone()));
    let inside = room.in_runtime("pulse/native");
    extras.set("PULSE_SERVER", format!("unix:{}", inside.display()));
    if let Ok(alsa) = Path::new(ALSA).canonicalize() {
        let settings = room.folder.join("asound.conf");
        std::fs::write(
            &settings,
            "pcm.!default pulse\nctl.!default pulse\npcm.pulse { type pulse }\nctl.pulse { type pulse }\n",
        )?;
        extras.read(settings, "/etc/asound.conf");
        extras.set("ALSA_PLUGIN_DIR", alsa.join("lib/alsa-lib"));
        extras.store.push(alsa);
    }
    Ok(sound)
}

/// Listens at once, and starts nothing before somebody connects.
pub fn serve(needs: Needs) -> Result<Sound> {
    let listener = UnixListener::bind(&needs.socket)
        .with_context(|| format!("There can't be a socket at {}.", needs.socket.display()))?;
    listener.set_nonblocking(true)?;
    let comes = OwnedFd::from(listener.try_clone()?);
    // SAFETY: the descriptor belongs to the `AsyncFd` alone, and stays open for as long as that exists.
    let comes = unsafe { AsyncFd::register(comes) }?;
    let task = tokio::spawn(async move {
        loop {
            // The server takes the connection itself. This only sees that there is one.
            match comes.readable().await {
                Ok(mut ready) => ready.clear_ready(),
                Err(error) => return tracing::warn!("Nobody can hear the app: {error}"),
            }
            if let Err(error) = run(&needs, &listener).await {
                tracing::warn!("The app has no sound: {error:#}");
            }
            tokio::time::sleep(PAUSE).await;
            // Whoever still waits would wait forever. They try again, or do without.
            while listener.accept().is_ok() {}
        }
    });
    Ok(Sound { task, camera: None })
}

fn is_allowed(now: &watch::Receiver<(App, Everywhere)>) -> bool {
    let (app, everywhere) = &*now.borrow();
    !everywhere.microphone_off && app.level(Kind::Microphone) == Level::Yes
}

/// One server, until it or PipeWire ends.
async fn run(needs: &Needs, listener: &UnixListener) -> Result<()> {
    let (closes, _open) = std::io::pipe()?;
    let door = needs.folder.join("pipewire");
    let _ = std::fs::remove_file(&door);
    let for_server = UnixListener::bind(&door).context("There can't be a way to PipeWire.")?;
    for_server.set_nonblocking(true)?;
    let (guard, mut news) = Guard::open(
        needs.pipewire.clone(),
        for_server,
        closes.into(),
        needs.app.clone(),
        needs.run.clone(),
    )
    .await?;
    let mut now = needs.now.clone();
    let mut allowed = is_allowed(&now);
    // What others play can be recorded only by an app that may record from its beginning.
    let ruled = !allowed;
    let mut server = start(needs, listener, &door, ruled).await?;
    let pid = server
        .id()
        .context("The sound server has stopped at once.")?;
    guard.serves(pid, ruled);
    guard.allow(allowed);

    let mut asked: FuturesUnordered<Asking> = FuturesUnordered::new();
    let mut records = false;
    loop {
        tokio::select! {
            ended = server.wait() => {
                anyhow::bail!("the sound server has stopped: {}", ended?);
            }
            heard = news.recv() => match heard {
                Some(News::Records(true)) => {
                    records = true;
                    match needs.gate.look(&Request::Microphone) {
                        Verdict::Yes => allowed = true,
                        Verdict::Ask if asked.is_empty() => {
                            asked.push(needs.gate.ask(Request::Microphone));
                        }
                        _ => {}
                    }
                    guard.allow(allowed);
                }
                Some(News::Records(false)) => {
                    records = false;
                    // A yes for one time ends here.
                    allowed = is_allowed(&now);
                    guard.allow(allowed);
                }
                Some(News::Lost) | None => anyhow::bail!("PipeWire has gone"),
            },
            Some(verdict) = asked.next() => {
                // The app may have given up meanwhile. Then it finds a microphone if it tries again and the yes is for good.
                allowed = (records && verdict == Verdict::Yes) || is_allowed(&now);
                guard.allow(allowed);
            }
            Ok(()) = now.changed() => {
                let once = {
                    let (app, everywhere) = &*now.borrow_and_update();
                    let ask = app.level(Kind::Microphone) == Level::Ask;
                    ask && !everywhere.microphone_off && allowed && records
                };
                allowed = once || is_allowed(&now);
                guard.allow(allowed);
            }
        }
    }
}

/// The server gets the listening socket, as systemd passes one on.
async fn start(needs: &Needs, listener: &UnixListener, door: &Path, ruled: bool) -> Result<Child> {
    let settings = needs.folder.join("pulse.conf");
    std::fs::write(&settings, settings_of_server(needs, ruled))?;
    // systemd passes them on from number 3.
    let number = listener.as_raw_fd();
    let mut command = Command::new("/bin/sh");
    command
        // Its own number has to be in there, and only a shell knows that before the server starts.
        .args(["-c", "LISTEN_PID=$$ LISTEN_FDS=1 exec \"$0\" -c \"$1\""])
        .arg(&needs.server)
        .arg(&settings)
        .env("PIPEWIRE_REMOTE", door)
        // It would take the name of the PulseAudio server of the whole session.
        .env("DBUS_SESSION_BUS_ADDRESS", "disabled:")
        .env_remove("PIPEWIRE_CONFIG_NAME")
        .env_remove("PIPEWIRE_PROPS")
        .env_remove("PIPEWIRE_NODE")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .kill_on_drop(true);
    // SAFETY: only system calls run between the fork and the program, and they touch no memory.
    unsafe {
        command.pre_exec(move || {
            // The same number twice would keep it closed for the program.
            let passed = match number {
                3 => libc::fcntl(3, libc::F_SETFD, 0),
                _ => libc::dup2(number, 3),
            };
            // It ends with this process, however that ends.
            if passed == -1 || libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM) == -1 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    command
        .spawn()
        .with_context(|| format!("{} can't be started.", needs.server.display()))
}

/// As `pipewire-pulse.conf`, without what an app could use to change more than its own sound.
fn settings_of_server(needs: &Needs, ruled: bool) -> String {
    let rules = match ruled {
        // Not even for a moment does it hear a microphone, or what the loudspeakers play.
        true => format!(
            "stream.rules = [ {{\n  matches = [ {{ media.class = \"Stream/Input/Audio\" }} ]\n  \
             actions = {{ update-props = {{ target.object = \"{}{}\" stream.capture.sink = false node.dont-move = false }} }}\n}} ]\n",
            guard::SILENCE,
            needs.app
        ),
        false => String::new(),
    };
    format!(
        "context.properties = {{}}\n\
         context.spa-libs = {{\n  audio.convert.* = audioconvert/libspa-audioconvert\n  support.* = support/libspa-support\n}}\n\
         context.modules = [\n  {{ name = libpipewire-module-rt args = {{ nice.level = -11 rtportal.enabled = false }} flags = [ ifexists nofail ] }}\n  \
         {{ name = libpipewire-module-protocol-native }}\n  {{ name = libpipewire-module-client-node }}\n  \
         {{ name = libpipewire-module-adapter }}\n  {{ name = libpipewire-module-metadata }}\n  \
         {{ name = libpipewire-module-protocol-pulse args = {{}} }}\n]\n\
         pulse.properties = {{\n  server.address = [ \"unix:{}\" ]\n  pulse.allow-module-loading = false\n}}\n{rules}",
        needs.socket.display()
    )
}

#[cfg(test)]
mod tests;
