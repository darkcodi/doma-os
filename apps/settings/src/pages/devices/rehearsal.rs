//! The surroundings of the approved mock, for virtual screens: networks, devices and a clock that exist only in memory.

use std::sync::Arc;

use doma_platform::bluetooth::{Ask, Bluetooth as _, FakeBluetooth, FakeDevice, Sort};
use doma_platform::network::{FakeNetwork, Network as _, Security};
use doma_platform::region::{FakeRegion, Region, RegionState};
use doma_platform::sound::FakeSound;
use doma_platform::tailscale::FakeTailscale;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, Ordering};
use tokio::sync::{OnceCell, watch};

use crate::pages::sound::Part;

#[derive(Default)]
pub struct Rehearsal {
    network: OnceCell<Arc<FakeNetwork>>,
    bluetooth: OnceCell<Arc<FakeBluetooth>>,
    tailscale: OnceLock<Arc<FakeTailscale>>,
    /// Both windows about sound have the same.
    sound: OnceLock<Arc<FakeSound>>,
    /// How many times a page was opened.
    pages: AtomicU32,
}

impl Rehearsal {
    /// Everything works except for Lindqvist, whose password nobody here knows.
    pub async fn network(&self) -> Arc<FakeNetwork> {
        let network = self.network.get_or_init(|| async {
            let network = FakeNetwork::new();
            for (name, password, waves) in [
                ("Atelier", Some("in the drawer"), 3),
                ("Atelier Guests", Some("welcome in"), 2),
                ("Harbor Cafe", None, 1),
                ("Lindqvist", Some("the neighbour's own"), 1),
                ("Printer-7F20", None, 0),
            ] {
                let security = match password {
                    Some(_) => Security::Password,
                    None => Security::Open,
                };
                network.router(name, security, password, waves);
            }
            // Two more that this computer remembers and that are somewhere else.
            for (name, password) in [("Summer House", Some("mind the step")), ("Train", None)] {
                let (security, id) = match password {
                    Some(_) => (Security::Password, format!("password:{name}")),
                    None => (Security::Open, format!("open:{name}")),
                };
                network.router(name, security, password, 1);
                if let Err(error) = network.join(&id, password).await {
                    tracing::warn!("a pretended network can't be remembered: {error}");
                }
                network.router_gone(&id);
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

    /// The network that all programs of the screen share. It is off without its folder.
    pub fn tailscale(&self) -> Arc<FakeTailscale> {
        let tailscale = self.tailscale.get_or_init(|| {
            let folder = std::env::var_os("DOMA_PERSISTENT").map(PathBuf::from);
            folder
                .and_then(|folder| FakeTailscale::following(folder.join("tailscale")).ok())
                .unwrap_or_else(|| Arc::new(FakeTailscale::absent()))
        });
        tailscale.clone()
    }

    pub fn sound(&self) -> Arc<FakeSound> {
        let sound = self.sound.get_or_init(|| Arc::new(FakeSound::pretend()));
        sound.clone()
    }

    pub fn sound_parts(&self) -> Vec<Part> {
        vec![Part {
            name: "Intel HD Audio, Realtek ALC293".into(),
            sort: "Sound card",
            icon: "speaker",
            maker: "Intel".into(),
            place: "Built in",
            works: true,
        }]
    }

    /// There is no web on a virtual screen. The pretended person signs in when the page is opened a second time, so that
    /// there is time to see how the page waits.
    pub fn open_page(&self) {
        if self.pages.fetch_add(1, Ordering::Relaxed) % 2 == 1 {
            self.tailscale().signed_in();
        }
    }

    pub fn region(&self) -> Arc<PretendedRegion> {
        Arc::new(PretendedRegion {
            region: FakeRegion::new(),
            state: watch::Sender::default(),
        })
    }
}

/// A clock that nobody follows. The session manager of a virtual screen only pretends to change the one it has, and that is in
/// its own memory. So this one doesn't say what it is set to, and the page goes by the profile.
pub struct PretendedRegion {
    region: FakeRegion,
    state: watch::Sender<RegionState>,
}

#[async_trait::async_trait]
impl Region for PretendedRegion {
    fn state(&self) -> watch::Receiver<RegionState> {
        self.state.subscribe()
    }

    /// Those of the computer that the screen is on, and not the five of the fake.
    async fn time_zones(&self) -> doma_platform::Result<Vec<String>> {
        Ok(crate::pages::time::zones::names_here())
    }

    async fn set_time_zone(&self, _: &str) -> doma_platform::Result<()> {
        Ok(())
    }

    async fn set_automatic(&self, on: bool) -> doma_platform::Result<()> {
        self.region.set_automatic(on).await
    }

    async fn set_time(&self, to: jiff::Timestamp) -> doma_platform::Result<()> {
        // The page only asks for it while the profile says so.
        self.region.set_automatic(false).await?;
        self.region.set_time(to).await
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
