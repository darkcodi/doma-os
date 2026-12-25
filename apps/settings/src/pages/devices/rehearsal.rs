//! The surroundings of the approved mock, for virtual screens: networks and devices that exist only in memory.

use std::sync::Arc;

use doma_platform::bluetooth::{Ask, Bluetooth as _, FakeBluetooth, FakeDevice, Sort};
use doma_platform::network::{FakeNetwork, Network as _, Security};
use tokio::sync::OnceCell;

#[derive(Default)]
pub struct Rehearsal {
    network: OnceCell<Arc<FakeNetwork>>,
    bluetooth: OnceCell<Arc<FakeBluetooth>>,
}

impl Rehearsal {
    /// Everything works except for Lindqvist, whose password nobody here knows.
    pub async fn network(&self) -> Arc<FakeNetwork> {
        let network = self.network.get_or_init(|| async {
            let network = FakeNetwork::new();
            for (name, password, bars) in [
                ("Atelier", Some("in the drawer"), 4),
                ("Atelier Guests", Some("welcome in"), 4),
                ("Harbor Cafe", None, 2),
                ("Lindqvist", Some("the neighbour's own"), 2),
                ("Printer-7F20", None, 1),
            ] {
                let security = match password {
                    Some(_) => Security::Password,
                    None => Security::Open,
                };
                network.router(name, security, password, bars);
            }
            let joined = network.join("password:Atelier", Some("in the drawer"));
            if let Err(error) = joined.await {
                tracing::warn!("the pretended network doesn't work: {error}");
            }
            Arc::new(network)
        });
        network.await.clone()
    }

    /// Three devices that belong to this computer, and two more that can be paired.
    pub async fn bluetooth(&self) -> Arc<FakeBluetooth> {
        let bluetooth = self.bluetooth.get_or_init(|| async {
            let bluetooth = FakeBluetooth::new();
            if let Err(error) = furnish(&bluetooth).await {
                tracing::warn!("the pretended Bluetooth doesn't work: {error}");
            }
            Arc::new(bluetooth)
        });
        bluetooth.await.clone()
    }
}

async fn furnish(bluetooth: &FakeBluetooth) -> doma_platform::Result<()> {
    let device = |address: &str, name: &str, sort, battery| FakeDevice {
        address: address.into(),
        name: name.into(),
        sort,
        battery,
        ask: None,
        code: String::new(),
    };
    bluetooth.look().await?;
    for (address, name, sort, battery) in [
        ("AC:DE:48:00:00:01", "Studio speaker", Sort::Speaker, 82),
        ("AC:DE:48:00:00:02", "Desk keyboard", Sort::Keyboard, 64),
        ("AC:DE:48:00:00:03", "Gamepad", Sort::Gamepad, 90),
    ] {
        bluetooth.device(device(address, name, sort, Some(battery)));
        bluetooth.pair(address).await?;
    }
    bluetooth.disconnect("AC:DE:48:00:00:03").await?;
    bluetooth.rest().await?;
    bluetooth.device(FakeDevice {
        ask: Some(Ask::Same("493021".into())),
        ..device("AC:DE:48:00:00:04", "Ana's phone", Sort::Phone, Some(71))
    });
    let headphones = "AC:DE:48:00:00:05";
    bluetooth.device(device(headphones, "Red headphones", Sort::Headphones, None));
    Ok(())
}
