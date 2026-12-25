//! Shows what the adapters see, and every change. It changes nothing itself.
//!
//! ```sh
//! cargo run -p doma-platform --example look -- network power
//! ```
//!
//! Without a name, it shows everything. It asks the services of the computer it runs on, so use it in a VM or on Doma OS.

use doma_platform::backlight::{Backlight, SystemBacklight};
use doma_platform::bluetooth::{BlueZ, Bluetooth};
use doma_platform::drives::{Drives, UDisks};
use doma_platform::login::{Login, Logind};
use doma_platform::network::{Network, NetworkManager};
use doma_platform::power::{Power, UPower};
use doma_platform::region::{Region, SystemRegion};
use doma_platform::sound::{PipeWire, Sound};
use std::fmt::Debug;
use tokio::sync::watch;
use tokio::task::JoinSet;

async fn follow<S: Debug + Clone>(name: &str, mut state: watch::Receiver<S>) {
    loop {
        let now = state.borrow_and_update().clone();
        println!("{name}: {now:#?}");
        if state.changed().await.is_err() {
            return;
        }
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> zbus::Result<()> {
    let names: Vec<String> = std::env::args().skip(1).collect();
    let wanted = |name: &str| names.is_empty() || names.iter().any(|other| other == name);
    let bus = zbus::Connection::system().await?;
    let session = std::env::var("XDG_SESSION_ID").ok();
    let session = session.as_deref();
    let mut all = JoinSet::new();
    if wanted("network") {
        let network = NetworkManager::start(&bus).await;
        all.spawn(async move { follow("network", network.state()).await });
    }
    if wanted("bluetooth") {
        let bluetooth = BlueZ::start(&bus).await;
        all.spawn(async move { follow("bluetooth", bluetooth.state()).await });
    }
    if wanted("sound") {
        let sound = PipeWire::start().await;
        all.spawn(async move { follow("sound", sound.state()).await });
    }
    if wanted("login") {
        let login = Logind::start(&bus, session).await;
        let mut events = login.events();
        all.spawn(async move {
            while let Some(event) = events.next().await {
                println!("login: {event:?}");
            }
        });
        all.spawn(async move { follow("login", login.state()).await });
    }
    if wanted("backlight") {
        let backlight = SystemBacklight::start(&bus, session).await;
        all.spawn(async move { follow("backlight", backlight.state()).await });
    }
    if wanted("power") {
        let power = UPower::start(&bus).await;
        all.spawn(async move { follow("power", power.state()).await });
    }
    if wanted("drives") {
        let drives = UDisks::start(&bus).await;
        all.spawn(async move { follow("drives", drives.state()).await });
    }
    if wanted("region") {
        let region = SystemRegion::start(&bus);
        all.spawn(async move { follow("region", region.state()).await });
    }
    while all.join_next().await.is_some() {}
    Ok(())
}
