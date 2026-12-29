//! The PulseAudio server of a room. It has a sandbox of its own, see [`super::boxed`], with its settings and the way to PipeWire that
//! [`super::guard`] watches.
//!
//! Without a message bus it can't ask to be served in time, so sound would break off on a busy computer. This program asks for it.

use super::boxed::{Boxed, Contents, SOCKET};
use anyhow::Result;
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};

/// For a thread that never stops to wait, in microseconds. The kernel ends the server then, and RealtimeKit wants to see a limit.
const LONGEST: libc::rlim_t = 200_000;
/// As much as RealtimeKit gives to a program.
const PRIORITY: u32 = 20;

/// What the server is started with.
#[derive(Debug, Clone)]
pub struct Programs {
    pub bubblewrap: PathBuf,
    /// `pipewire-pulse`
    pub server: PathBuf,
}

pub async fn start(
    programs: &Programs,
    settings: &Path,
    door: &Path,
    apps: &UnixListener,
) -> Result<Boxed> {
    const SETTINGS: &str = "/run/room/pulse.conf";
    const DOOR: &str = "/run/room/pipewire";
    const { assert!(SOCKET == 3, "systemd passes them on from there") };
    let mut contents = Contents {
        program: programs.server.clone(),
        words: vec!["-c".into(), SETTINGS.into()],
        ..Contents::default()
    };
    contents
        .add([Path::new("--ro-bind"), settings, Path::new(SETTINGS)])
        .add([Path::new("--ro-bind"), door, Path::new(DOOR)])
        .add(["--setenv", "PIPEWIRE_REMOTE", DOOR])
        .add(["--setenv", "DBUS_SESSION_BUS_ADDRESS", "disabled:"])
        // It is the first program in its sandbox.
        .add(["--setenv", "LISTEN_PID", "1", "--setenv", "LISTEN_FDS", "1"]);
    Boxed::start(programs.bubblewrap.clone(), contents, apps).await
}

#[zbus::proxy(
    interface = "org.freedesktop.RealtimeKit1",
    default_service = "org.freedesktop.RealtimeKit1",
    default_path = "/org/freedesktop/RealtimeKit1"
)]
trait RealtimeKit {
    #[zbus(name = "MakeThreadRealtimeWithPID")]
    fn make_thread_realtime(&self, process: u64, thread: u64, priority: u32) -> zbus::Result<()>;
}

/// Lets the threads of the server that carry sound go before everything else, as they do in every other sound server.
pub async fn goes_first(pid: u32) {
    let limit = libc::rlimit {
        rlim_cur: LONGEST,
        rlim_max: LONGEST,
    };
    // SAFETY: it only reads the limit, which lives until the call returns.
    unsafe {
        libc::prlimit(
            pid.cast_signed(),
            libc::RLIMIT_RTTIME,
            &limit,
            std::ptr::null_mut(),
        )
    };
    let asked = async {
        let bus = zbus::Connection::system().await?;
        let kit = RealtimeKitProxy::new(&bus).await?;
        for thread in sound_threads(Path::new("/proc"), pid) {
            kit.make_thread_realtime(pid.into(), thread, PRIORITY)
                .await?;
        }
        Ok::<_, zbus::Error>(())
    };
    if let Err(error) = asked.await {
        tracing::info!("Sound may break off while the computer is busy: {error}");
    }
}

fn sound_threads(proc: &Path, pid: u32) -> Vec<u64> {
    let threads = std::fs::read_dir(proc.join(format!("{pid}/task")));
    let carries = |folder: &PathBuf| {
        let name = std::fs::read_to_string(folder.join("comm")).unwrap_or_default();
        name.starts_with("data-loop")
    };
    let folders = threads.into_iter().flatten().flatten();
    let folders = folders.map(|entry| entry.path()).filter(carries);
    folders
        .filter_map(|folder| folder.file_name()?.to_str()?.parse().ok())
        .collect()
}
