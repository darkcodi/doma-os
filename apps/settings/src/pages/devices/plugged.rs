//! What is plugged in to type on and to point with, for the tabs that say so. The same devices as in Device Manager, by the
//! same names.
//!
//! udev tells when one comes or goes. In between, nothing happens, and nothing at all once nobody listens to the answer.

use crate::service::Fault;
use doma_hardware::devices::{Device, Devices};
use doma_hardware::{Files, News, fake};
use rustix::fs::inotify::{self, CreateFlags, WatchFlags};
use rustix::io::Errno;
use serde::Deserialize;
use std::io;
use std::os::fd::{AsRawFd, OwnedFd, RawFd};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;
use tokio::io::unix::AsyncFd;
use tokio::sync::watch;

/// One device is several of them to the kernel, and they come one after the other.
const CALM: Duration = Duration::from_millis(100);

type Read = Arc<dyn Fn() -> Vec<Device> + Send + Sync>;

/// Something that can be read once there is news.
trait Bell: AsRawFd + Send + Sync + 'static {
    /// Reads all of it. Returns whether it may be about a device.
    fn heard(&self) -> io::Result<bool>;
}

impl Bell for News {
    fn heard(&self) -> io::Result<bool> {
        self.read(&["input"])
    }
}

/// The devices of this computer, now and after every change.
pub async fn here() -> Result<watch::Receiver<Vec<Device>>, Fault> {
    let news = News::listen().map_err(unknown)?;
    follow(news, Arc::new(|| Devices::inputs(&Files::here()))).await
}

/// Those of a virtual screen: a ThinkPad with a touchpad and a TrackPoint. The file `pointing` in Doma's folder for state, which is
/// `~/.local/state/doma` there, says what is different, and a test can change it. Every key can be left out:
///
/// ```json
/// { "touchpad": false, "trackpoint": false, "mouse": true }
/// ```
pub async fn pretended() -> Result<watch::Receiver<Vec<Device>>, Fault> {
    let set = |name: &str| {
        let folder = std::env::var_os(name).filter(|folder| !folder.is_empty());
        folder.map(PathBuf::from)
    };
    let state = set("XDG_STATE_HOME")
        .or_else(|| Some(set("HOME")?.join(".local/state")))
        .unwrap_or_else(std::env::temp_dir);
    following(state.join("doma/pointing")).await
}

/// The same with a file of your choice.
pub async fn following(file: PathBuf) -> Result<watch::Receiver<Vec<Device>>, Fault> {
    let folder = file.parent().unwrap_or(Path::new("."));
    let notes = Notes::about(folder).map_err(unknown)?;
    let read = move || {
        let laptop = std::fs::read_to_string(&file).ok();
        let laptop = laptop.and_then(|text| {
            let odd = |e: &serde_json::Error| tracing::warn!("{}: {e}", file.display());
            serde_json::from_str(&text).inspect_err(odd).ok()
        });
        made_up(&laptop.unwrap_or_default()).unwrap_or_default()
    };
    follow(notes, Arc::new(read)).await
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields, default)]
struct Pretended {
    touchpad: bool,
    trackpoint: bool,
    mouse: bool,
}

impl Default for Pretended {
    fn default() -> Pretended {
        Pretended {
            touchpad: true,
            trackpoint: true,
            mouse: false,
        }
    }
}

/// Its files are only there while they are read.
fn made_up(laptop: &Pretended) -> io::Result<Vec<Device>> {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let place = std::env::var_os("XDG_RUNTIME_DIR").map_or_else(std::env::temp_dir, PathBuf::from);
    let number = NEXT.fetch_add(1, Ordering::Relaxed);
    let folder = place.join(format!("doma-inputs-{}-{number}", std::process::id()));
    let read = || {
        let files = fake::thinkpad(&folder)?;
        for (there, input) in [(laptop.touchpad, "input5"), (laptop.trackpoint, "input6")] {
            if !there {
                std::fs::remove_file(folder.join("sys/class/input").join(input))?;
            }
        }
        if laptop.mouse {
            fake::mouse(&folder)?;
        }
        Ok(Devices::inputs(&files))
    };
    let devices = read();
    let _ = std::fs::remove_dir_all(&folder);
    devices
}

/// What happens in a folder.
struct Notes(OwnedFd);

impl Notes {
    fn about(folder: &Path) -> io::Result<Notes> {
        std::fs::create_dir_all(folder)?;
        let notes = inotify::init(CreateFlags::CLOEXEC | CreateFlags::NONBLOCK)?;
        let flags = WatchFlags::CLOSE_WRITE | WatchFlags::MOVED_TO | WatchFlags::DELETE;
        inotify::add_watch(&notes, folder, flags | WatchFlags::ONLYDIR)?;
        Ok(Notes(notes))
    }
}

impl AsRawFd for Notes {
    fn as_raw_fd(&self) -> RawFd {
        self.0.as_raw_fd()
    }
}

impl Bell for Notes {
    fn heard(&self) -> io::Result<bool> {
        let mut buffer = [0; 4096];
        loop {
            match rustix::io::read(&self.0, &mut buffer) {
                Ok(_) | Err(Errno::INTR) => {}
                Err(Errno::AGAIN) => return Ok(true),
                Err(error) => return Err(error.into()),
            }
        }
    }
}

fn unknown(error: io::Error) -> Fault {
    Fault::new(format!("Nobody says what is plugged in: {error}."))
}

async fn heard(bell: &AsyncFd<impl Bell>) -> io::Result<bool> {
    let mut ready = bell.readable().await?;
    let heard = bell.get_ref().heard();
    ready.clear_ready();
    heard
}

async fn follow(bell: impl Bell, read: Read) -> Result<watch::Receiver<Vec<Device>>, Fault> {
    // SAFETY: a `Bell` always gives the same descriptor, and keeps it open until `AsyncFd` has let go of it.
    let bell = unsafe { AsyncFd::register(bell) }.map_err(|error| unknown(error.into()))?;
    let look = move || {
        let read = read.clone();
        async move {
            let devices = tokio::task::spawn_blocking(move || (*read)()).await;
            devices.unwrap_or_default()
        }
    };
    let (tell, state) = watch::channel(look().await);
    tokio::spawn(async move {
        loop {
            let news = tokio::select! {
                _ = tell.closed() => return,
                news = heard(&bell) => news,
            };
            match news {
                Ok(true) => {}
                Ok(false) => continue,
                Err(error) => {
                    tracing::warn!("new devices don't show by themselves: {error}");
                    return;
                }
            }
            while let Ok(Ok(_)) = tokio::time::timeout(CALM, heard(&bell)).await {}
            let now = look().await;
            tell.send_if_modified(|before| {
                let differs = *before != now;
                *before = now;
                differs
            });
        }
    });
    Ok(state)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_mouse_comes_and_a_touchpad_goes() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("doma/pointing");
        let mut state = following(file.clone()).await.unwrap();
        let names = |devices: &[Device]| {
            let pointing = devices.iter().filter(|one| one.pointing.is_some());
            pointing.map(|one| one.name.clone()).collect::<Vec<_>>()
        };
        assert_eq!(names(&state.borrow()), ["Synaptics touchpad", "TrackPoint"]);
        std::fs::write(&file, r#"{"touchpad": false, "mouse": true}"#).unwrap();
        let there =
            |devices: &Vec<Device>| names(devices) == ["Logitech USB Optical Mouse", "TrackPoint"];
        let waits = tokio::time::timeout(Duration::from_secs(10), state.wait_for(there));
        waits.await.unwrap().unwrap();
    }
}
