//! The way over a real message bus, to a permission service that is a stand-in behind the real interface.

use doma_bus::{Error, PERMISSIONS};
use doma_permission_windows::fake::{Fake, pictures};
use doma_permission_windows::{Bus, Permissions, Problem, words};
use doma_permissions::{Change, Everywhere, Kind, Level};
use std::fs;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc;
use zbus::object_server::SignalEmitter;

#[path = "../../fakes/tests/common/ends.rs"]
#[allow(dead_code)]
mod ends;

const DEADLINE: Duration = Duration::from_secs(60);

struct Interface(Fake);

fn refused(problem: Problem) -> Error {
    Error::Refused(problem.0)
}

#[zbus::interface(name = "os.doma.Permissions1")]
impl Interface {
    async fn apps(&self) -> Result<String, Error> {
        let apps = self.0.apps().await.map_err(refused)?;
        Ok(serde_json::to_string(&apps).unwrap())
    }

    async fn app(&self, app: String) -> Result<String, Error> {
        let app = self.0.app(app).await.map_err(refused)?;
        Ok(serde_json::to_string(&app).unwrap())
    }

    async fn change(
        &self,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
        app: String,
        changes: String,
    ) -> Result<bool, Error> {
        let changes = serde_json::from_str(&changes).unwrap();
        let runs = self.0.change(app.clone(), changes).await;
        let runs = runs.map_err(refused)?;
        Interface::permissions_changed(&emitter, app).await?;
        Ok(runs)
    }

    async fn everywhere(&self) -> Result<String, Error> {
        let everywhere = self.0.everywhere().await.map_err(refused)?;
        Ok(serde_json::to_string(&everywhere).unwrap())
    }

    async fn set_everywhere(&self, everywhere: String) -> Result<(), Error> {
        let everywhere = serde_json::from_str(&everywhere).unwrap();
        self.0.set_everywhere(everywhere).await.map_err(refused)
    }

    #[zbus(signal)]
    async fn permissions_changed(emitter: &SignalEmitter<'_>, app: String) -> zbus::Result<()>;
}

async fn connect(address: &str) -> zbus::Connection {
    let connection = zbus::connection::Builder::address(address);
    connection.build().await.unwrap()
}

async fn serve(address: &str, fake: &Fake) -> zbus::Connection {
    let connection = connect(address).await;
    let server = connection.object_server();
    let interface = Interface(fake.clone());
    server.at(PERMISSIONS.path, interface).await.unwrap();
    connection.request_name(PERMISSIONS.bus).await.unwrap();
    connection
}

#[tokio::test]
async fn the_windows_hear_and_say_the_same_as_the_service() {
    let folder = ends::Temporary::new();
    let root = folder.path();
    let config = format!(
        r#"<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <type>session</type>
  <listen>unix:path={}/bus</listen>
  <auth>EXTERNAL</auth>
  <policy context="default">
    <allow send_destination="*" eavesdrop="true"/>
    <allow eavesdrop="true"/>
    <allow own="*"/>
  </policy>
</busconfig>"#,
        root.display()
    );
    fs::write(root.join("bus.conf"), config).unwrap();
    let bus = ends::Bus::start(&root.join("bus.conf"), |_| {});
    let windows = Bus::over(connect(&bus.address).await);
    // Nobody is there yet, and a watch that begins now hears when somebody comes.
    assert_eq!(windows.apps().await, Err(Problem(words::GONE.into())));
    let (hears, mut heard) = mpsc::unbounded_channel();
    let watch = tokio::spawn(windows.watch(Arc::new(move || {
        let _ = hears.send(());
    })));
    let fake = Fake::with(pictures(0));
    let mut hear = async |what: &str| {
        let heard = tokio::time::timeout(DEADLINE, heard.recv()).await;
        heard.unwrap_or_else(|_| panic!("nobody heard: {what}"));
    };
    hear("that somebody listens now").await;
    let service = serve(&bus.address, &fake).await;
    hear("that the service is there").await;

    let apps = windows.apps().await.unwrap();
    assert_eq!(apps, fake.apps().await.unwrap());
    let change = |level| Change::Level {
        kind: Kind::Camera,
        level,
    };
    let changed = windows.change("gimp".into(), vec![change(Level::Yes)]);
    assert_eq!(changed.await, Ok(false));
    hear("that GIMP has another answer").await;
    let gimp = windows.app("gimp".into()).await.unwrap();
    assert_eq!(gimp.level(Kind::Camera), Level::Yes);

    fake.world().refuse = Some("The disk is full.".into());
    let changed = windows.change("gimp".into(), vec![change(Level::No)]).await;
    assert_eq!(changed, Err(Problem("The disk is full.".into())));

    let closed = Everywhere {
        closed_folders: vec!["~/Secret".into()],
        camera_off: true,
        ..Everywhere::default()
    };
    windows.set_everywhere(closed.clone()).await.unwrap();
    assert_eq!(windows.everywhere().await, Ok(closed));

    drop(service);
    hear("that the service has gone").await;
    watch.abort();
}
