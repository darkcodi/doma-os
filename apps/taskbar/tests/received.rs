//! Files that arrive over Tailscale, with the real notifications' interface on a bus of its own.

mod common;

use common::{Bus, soon};
use doma_platform::Error;
use doma_platform::tailscale::{FakeTailscale, Tailscale};
use doma_taskbar::engine::received;
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::mpsc;
use zbus::OwnedVariant;

#[derive(Debug, PartialEq)]
struct Balloon {
    replaces: u32,
    title: String,
    text: String,
    address: Option<String>,
}

struct Notifications(mpsc::UnboundedSender<Balloon>);

#[zbus::interface(name = "org.freedesktop.Notifications")]
impl Notifications {
    #[allow(clippy::too_many_arguments)]
    fn notify(
        &self,
        _app: String,
        replaces: u32,
        _icon: String,
        title: String,
        text: String,
        _actions: Vec<String>,
        hints: HashMap<String, OwnedVariant>,
        _ms: i32,
    ) -> u32 {
        let address = hints.get("x-doma-address");
        let address = address.map(|address| address.downcast_ref::<String>().unwrap());
        let balloon = Balloon {
            replaces,
            title,
            text,
            address,
        };
        self.0.send(balloon).unwrap();
        4
    }
}

#[tokio::test]
async fn a_balloon_says_which_files_have_arrived() {
    let bus = Bus::start();
    let service = bus.connect().await;
    let (tell, mut balloons) = mpsc::unbounded_channel();
    let place = "/org/freedesktop/Notifications";
    service
        .object_server()
        .at(place, Notifications(tell))
        .await
        .unwrap();
    service
        .request_name("org.freedesktop.Notifications")
        .await
        .unwrap();

    let home = tempfile::tempdir().unwrap();
    let downloads = home.path().join("Downloads");
    let tailscale = Arc::new(FakeTailscale::signed_out());
    tailscale.arrives("a <b>.txt", b"one");
    let follow = received::follow(
        bus.connect().await,
        tailscale.clone() as Arc<dyn Tailscale>,
        downloads.clone(),
    );
    let _follow = tokio::spawn(follow);
    tokio::task::yield_now().await;
    assert!(!downloads.exists(), "nobody uses Tailscale yet");

    tailscale.signed_in();
    let shows = |name: &str| {
        let file = downloads.join(name);
        Some(format!("doma:explorer/show/{}", file.display()))
    };
    let first = Balloon {
        replaces: 0,
        title: "a <b>.txt has arrived".into(),
        text: "It came over Tailscale and is in Downloads. Click here to see it.".into(),
        address: shows("a <b>.txt"),
    };
    assert_eq!(soon(balloons.recv()).await, Some(first));

    // The next one shares the balloon.
    tailscale.arrives("a <b>.txt", b"two");
    let both = Balloon {
        replaces: 4,
        title: "2 files have arrived".into(),
        text: "a &lt;b>.txt and a &lt;b> 2.txt came over Tailscale and are in Downloads. \
               Click here to see them."
            .into(),
        address: shows("a <b> 2.txt"),
    };
    assert_eq!(soon(balloons.recv()).await, Some(both));
    let read = |name: &str| std::fs::read_to_string(downloads.join(name)).unwrap();
    assert_eq!(
        (read("a <b>.txt"), read("a <b> 2.txt")),
        ("one".into(), "two".into())
    );

    // It says what is wrong, and goes on.
    tailscale
        .script()
        .fail(Error::Failed("There is no space for it.".into()));
    tailscale.arrives("c.txt", b"three");
    let sorry = soon(balloons.recv()).await.unwrap();
    assert_eq!(sorry.title, "A file wasn't received");
    assert_eq!(sorry.address, None);
}
