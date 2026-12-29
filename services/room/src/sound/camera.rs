//! The camera, for apps that ask the portal for it. xdg-desktop-portal remembers a yes for good, and PipeWire's session manager goes by
//! that. So what the owner has decided is written there: when the room opens, and after each change. A running app loses its picture
//! at once.
//!
//! Apps that open `/dev/video0` themselves have it from the beginning, or not at all: see [`crate::bubble`].

use doma_permissions::{App, Everywhere, Kind, Level};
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
    mut now: watch::Receiver<(App, Everywhere)>,
) -> JoinHandle<()> {
    tokio::spawn(async move {
        let mut told = None;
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
        }
    })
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
        let task = follow(client, "org.gnome.Snapshot".into(), now);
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
