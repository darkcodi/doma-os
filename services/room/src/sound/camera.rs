//! The camera, for apps that ask the portal for it. xdg-desktop-portal remembers a yes for good, and PipeWire's session manager goes by
//! that. So what the owner has decided is written there: when the room opens, and after each change. A running app loses its picture
//! at once.
//!
//! Apps that open `/dev/video0` themselves have it from the beginning, or not at all: see [`crate::bubble`]. Nobody can take it out of
//! their hands, so the owner has to know if such an app still has it.

use doma_permissions::{App, Everywhere, Kind, Level};
use std::collections::HashMap;
use std::os::unix::fs::{FileTypeExt, MetadataExt};
use std::path::Path;
use tokio::sync::watch;
use tokio::task::JoinHandle;

#[zbus::proxy(
    interface = "org.freedesktop.impl.portal.PermissionStore",
    default_service = "org.freedesktop.impl.portal.PermissionStore",
    default_path = "/org/freedesktop/impl/portal/PermissionStore"
)]
trait PermissionStore {
    fn set_permission(
        &self,
        table: &str,
        create: bool,
        id: &str,
        app: &str,
        permissions: &[&str],
    ) -> zbus::Result<()>;
    fn delete_permission(&self, table: &str, id: &str, app: &str) -> zbus::Result<()>;
}

/// What the kernel calls all devices for films, whatever their number is.
const FILMS: u32 = 81;

/// `None`: nobody has decided, so the portal asks.
fn wanted((app, everywhere): &(App, Everywhere)) -> Option<bool> {
    match app.level(Kind::Camera) {
        _ if everywhere.camera_off => Some(false),
        Level::No => Some(false),
        Level::Yes => Some(true),
        Level::Ask => None,
    }
}

/// Goes on for as long as the task does.
pub fn follow(
    bus: zbus::Connection,
    app: String,
    name: String,
    mut now: watch::Receiver<(App, Everywhere)>,
) -> JoinHandle<()> {
    tokio::spawn(async move {
        let mut told = None;
        let mut was_off = now.borrow().1.camera_off;
        loop {
            let decided = wanted(&now.borrow_and_update());
            if told != Some(decided) {
                match tell(&bus, &app, decided).await {
                    Ok(()) => told = Some(decided),
                    // Without the portal, nobody gets a camera from it either.
                    Err(error) => {
                        tracing::debug!("The portal doesn't know about the camera: {error}")
                    }
                }
            }
            if now.changed().await.is_err() {
                return;
            }
            // Control Panel says it if this one app has lost the right, but not with the switch for all of them.
            let off = now.borrow().1.camera_off;
            if off && !was_off && tokio::task::spawn_blocking(films).await.unwrap_or(false) {
                warn(&bus, &name).await;
            }
            was_off = off;
        }
    })
}

/// Whether anything in this room has a camera open. Everything of it is in one group.
fn films() -> bool {
    let group = std::fs::read_to_string("/proc/self/cgroup").unwrap_or_default();
    let group = group.lines().find_map(|line| line.strip_prefix("0::/"));
    let Some(group) = group.filter(|group| group.contains("app-doma-")) else {
        return false;
    };
    let list = Path::new("/sys/fs/cgroup").join(group).join("cgroup.procs");
    let list = std::fs::read_to_string(list).unwrap_or_default();
    list.lines()
        .any(|pid| has_open(&Path::new("/proc").join(pid), FILMS))
}

fn has_open(process: &Path, major: u32) -> bool {
    let files = std::fs::read_dir(process.join("fd"));
    files.into_iter().flatten().flatten().any(|file| {
        // It leads to the device itself, also if that has no name out here.
        std::fs::metadata(file.path()).is_ok_and(|device| {
            device.file_type().is_char_device() && libc::major(device.rdev()) == major
        })
    })
}

async fn warn(bus: &zbus::Connection, name: &str) {
    let title = format!("{name} can still see the camera");
    let text = "Close it, and it gets no camera any more.";
    let nothing: Vec<&str> = Vec::new();
    let hints: HashMap<&str, zbus::Variant> = HashMap::new();
    let message = (
        "Doma", 0u32, "warning", &*title, text, nothing, hints, -1i32,
    );
    let told = bus.call_method(
        Some("org.freedesktop.Notifications"),
        "/org/freedesktop/Notifications",
        Some("org.freedesktop.Notifications"),
        "Notify",
        &message,
    );
    if let Err(error) = told.await {
        tracing::warn!("{title}, and nobody could be told: {error}");
    }
}

async fn tell(bus: &zbus::Connection, app: &str, decided: Option<bool>) -> zbus::Result<()> {
    let store = PermissionStoreProxy::new(bus).await?;
    let say = match decided {
        Some(true) => "yes",
        Some(false) => "no",
        None => {
            // An error says that there was nothing.
            let _ = store.delete_permission("devices", "camera", app).await;
            return Ok(());
        }
    };
    let id = "camera";
    store.set_permission("devices", true, id, app, &[say]).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::BufRead;
    use std::process::{Child, Command, Stdio};
    use std::time::Duration;
    use tokio::sync::mpsc;

    struct Store(mpsc::UnboundedSender<String>);

    #[zbus::interface(name = "org.freedesktop.impl.portal.PermissionStore")]
    impl Store {
        fn set_permission(
            &self,
            table: &str,
            _create: bool,
            id: &str,
            app: &str,
            permissions: Vec<String>,
        ) {
            let says = permissions.join(" ");
            self.0.send(format!("{table} {id} {app} {says}")).unwrap();
        }
        fn delete_permission(&self, table: &str, id: &str, app: &str) {
            self.0
                .send(format!("{table} {id} {app} forgotten"))
                .unwrap();
        }
    }

    struct Bus(Child, String);

    impl Drop for Bus {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    /// A message bus with nothing on it.
    fn bus(folder: &std::path::Path) -> Bus {
        let config = folder.join("bus.conf");
        let text = format!(
            "<busconfig><type>session</type><listen>unix:path={}/bus</listen><policy context=\"default\">\
             <allow send_destination=\"*\" eavesdrop=\"true\"/><allow eavesdrop=\"true\"/>\
             <allow own=\"*\"/></policy></busconfig>",
            folder.display()
        );
        std::fs::write(&config, text).unwrap();
        let mut daemon = Command::new("dbus-daemon")
            .args(["--nofork", "--print-address=1"])
            .arg(format!("--config-file={}", config.display()))
            .stdout(Stdio::piped())
            .spawn()
            .expect("dbus-daemon has to be installed");
        let mut address = String::new();
        let said = daemon.stdout.take().unwrap();
        std::io::BufReader::new(said)
            .read_line(&mut address)
            .unwrap();
        Bus(daemon, address.trim().to_owned())
    }

    #[test]
    fn an_open_device_is_seen() {
        let own = Path::new("/proc/self");
        // `/dev/null` and its like have this number.
        let null = std::fs::File::open("/dev/null").unwrap();
        assert!(has_open(own, 1));
        drop(null);
        assert!(!has_open(own, 4242));
        assert!(!has_open(Path::new("/proc/none"), 1));
    }

    #[tokio::test]
    async fn the_portal_knows_what_the_owner_has_decided() {
        let folder = tempfile::tempdir().unwrap();
        let daemon = bus(folder.path());
        let connect = || zbus::connection::Builder::address(&*daemon.1);
        let (tell, mut told) = mpsc::unbounded_channel();
        let server = connect().build().await.unwrap();
        let path = "/org/freedesktop/impl/portal/PermissionStore";
        server.object_server().at(path, Store(tell)).await.unwrap();
        let name = "org.freedesktop.impl.portal.PermissionStore";
        server.request_name(name).await.unwrap();

        let (answers, now) = watch::channel((App::default(), Everywhere::default()));
        let client = connect().build().await.unwrap();
        let id = "org.gnome.Snapshot".to_owned();
        let task = follow(client, id, "Camera".into(), now);
        let mut next = async || {
            let next = tokio::time::timeout(Duration::from_secs(30), told.recv());
            next.await.expect("nothing is told").unwrap()
        };
        assert_eq!(next().await, "devices camera org.gnome.Snapshot no");
        let set = |level| {
            answers.send_modify(|(app, _)| {
                app.levels.insert(Kind::Camera, level);
            });
        };
        set(Level::Ask);
        assert_eq!(next().await, "devices camera org.gnome.Snapshot forgotten");
        set(Level::Yes);
        assert_eq!(next().await, "devices camera org.gnome.Snapshot yes");
        answers.send_modify(|(_, everywhere)| everywhere.camera_off = true);
        assert_eq!(next().await, "devices camera org.gnome.Snapshot no");
        task.abort();
    }
}
