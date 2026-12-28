//! Network, Bluetooth, sound and battery, from Doma's adapters in the form that the tray shows.

use super::{Tell, refusal};
use crate::model::tray::{self, AWHILE, Use, Wish};
use crate::model::{News, Refusal};
use doma_platform::backlight::{Backlight, BacklightState, FakeBacklight, SystemBacklight};
use doma_platform::bluetooth::{
    BlueZ, Bluetooth, BluetoothState, FakeBluetooth, FakeDevice, Radio, Sort,
};
use doma_platform::keyboard_light::{FakeKeyboardLight, KeyboardLight, SystemKeyboardLight};
use doma_platform::network::{
    FakeNetwork, Link, Network, NetworkManager, NetworkState, Online, Security,
};
use doma_platform::power::{
    Charge, FakePower, Power, PowerControl, PowerState, SessionPower, UPower,
};
use doma_platform::region::{FakeRegion, Region, SystemRegion};
use doma_platform::sound::{self, FakeSound, PipeWire, Sound, SoundDevice, SoundState};
use doma_platform::tailscale::{self, FakeTailscale, Tailscale, TailscaleState, Tailscaled};
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::watch;
use tokio::task::JoinSet;

/// The parts of the computer that the tray is about.
#[derive(Clone)]
pub struct System {
    pub network: Arc<dyn Network>,
    pub bluetooth: Arc<dyn Bluetooth>,
    pub sound: Arc<dyn Sound>,
    pub power: Arc<dyn Power>,
    /// The session manager. `None` without a session bus.
    pub power_control: Option<Arc<dyn PowerControl>>,
    pub region: Arc<dyn Region>,
    pub light: Arc<dyn Backlight>,
    pub keyboard_light: Arc<dyn KeyboardLight>,
    pub tailscale: Arc<dyn Tailscale>,
}

impl System {
    /// The computer itself. Takes a few seconds if a service is slow, and fails only without a system bus.
    pub async fn real(session_bus: Option<&zbus::Connection>) -> zbus::Result<System> {
        let bus = zbus::Connection::system().await?;
        // One that is slow doesn't make the others wait.
        let region = SystemRegion::start(&bus);
        let session = std::env::var("XDG_SESSION_ID").ok();
        let (network, bluetooth, sound, power, light, keyboard_light, tailscale) = tokio::join!(
            NetworkManager::start(&bus),
            BlueZ::start(&bus),
            PipeWire::start(),
            UPower::start(&bus),
            SystemBacklight::start(&bus, session.as_deref()),
            SystemKeyboardLight::start(&bus, session.as_deref()),
            Tailscaled::start(&bus),
        );
        Ok(System {
            network: Arc::new(network),
            bluetooth: Arc::new(bluetooth),
            sound: Arc::new(sound),
            power: Arc::new(power),
            power_control: power_control(session_bus).await,
            region: Arc::new(region),
            light: Arc::new(light),
            keyboard_light: Arc::new(keyboard_light),
            tailscale: Arc::new(tailscale),
        })
    }

    /// The computer in the approved design, for virtual screens. Nothing of the real one is touched.
    pub async fn pretend(session_bus: Option<&zbus::Connection>) -> System {
        let network = FakeNetwork::new();
        network.router("Atelier", Security::Password, Some("teapot-robot"), 3);
        network.router("Atelier Guests", Security::Password, Some("lighthouse"), 2);
        network.router("Harbor Cafe", Security::Open, None, 1);
        let home = network.state().borrow().wifi.as_ref().and_then(|wifi| {
            let mut all = wifi.networks.iter();
            Some(all.find(|network| network.name == "Atelier")?.id.clone())
        });
        if let Some(id) = home {
            let _ = network.join(&id, Some("teapot-robot")).await;
        }

        let bluetooth = FakeBluetooth::new();
        let _ = bluetooth.set_on(true).await;
        let _ = bluetooth.look().await;
        for (number, name, sort, battery) in [
            (1, "Studio speaker", Sort::Speaker, 82),
            (2, "Desk keyboard", Sort::Keyboard, 64),
            (3, "Gamepad", Sort::Gamepad, 90),
        ] {
            let address = format!("AC:DE:48:00:11:0{number}");
            bluetooth.device(FakeDevice {
                address: address.clone(),
                name: name.into(),
                sort,
                battery: Some(battery),
                ask: None,
                code: String::new(),
            });
            let _ = bluetooth.pair(&address).await;
        }
        let _ = bluetooth.disconnect("AC:DE:48:00:11:03").await;
        let _ = bluetooth.rest().await;

        let speakers = FakeSound::new();
        let before: Vec<String> = ids(&speakers.state().borrow());
        for (id, name, percent) in [
            ("studio", "Studio speaker", 62),
            ("built-in", "Built-in sound", 40),
        ] {
            speakers.plug(SoundDevice {
                id: id.into(),
                name: name.into(),
                port: None,
                sort: sound::Sort::Speaker,
                percent,
                muted: false,
                chosen: false,
            });
        }
        let _ = speakers.choose("studio").await;
        before.iter().for_each(|id| speakers.pull(id));
        System {
            network: Arc::new(network),
            bluetooth: Arc::new(bluetooth),
            sound: Arc::new(speakers),
            power: Arc::new(FakePower::pretend()),
            // The screen has a session manager of its own.
            power_control: power_control(session_bus).await,
            region: Arc::new(FakeRegion::new()),
            // The design has the menu for one in its scene `laptop`.
            light: Arc::new(FakeBacklight::without_screens()),
            // Nothing shows of it until a key changes it.
            keyboard_light: Arc::new(FakeKeyboardLight::new()),
            tailscale: pretended_tailscale(),
        }
    }

    /// Passes on how things are now, and every change.
    pub fn follow(&self, tasks: &mut JoinSet<()>, tell: &Tell) {
        tasks.spawn(watch(self.network.state(), tell.clone(), |state| {
            News::Network(network(state))
        }));
        tasks.spawn(watch(self.bluetooth.state(), tell.clone(), |state| {
            News::Bluetooth(bluetooth(state))
        }));
        tasks.spawn(watch(self.tailscale.state(), tell.clone(), |state| {
            News::Tailscale(tailscale(state))
        }));
        tasks.spawn(watch(self.sound.state(), tell.clone(), |state| {
            News::Sound(speakers(state))
        }));
        tasks.spawn(watch(self.power.state(), tell.clone(), |state| {
            News::Battery(battery(state))
        }));
        tasks.spawn(watch(self.power.state(), tell.clone(), |state| {
            News::OnlyPluggedIn(state.available && state.battery.is_none())
        }));
        if let Some(control) = &self.power_control {
            tasks.spawn(watch(control.state(), tell.clone(), |now| {
                News::Power(now.clone())
            }));
        }
        tasks.spawn(watch(self.light.state(), tell.clone(), |state| {
            News::Brightness(brightness(state))
        }));
        tasks.spawn(watch(self.keyboard_light.state(), tell.clone(), |state| {
            News::KeyboardLight(*state)
        }));
        tasks.spawn(watch(self.sound.state(), tell.clone(), |state| {
            News::Microphone(state.input().map(|input| !input.muted))
        }));
    }

    pub async fn make(&self, wish: Wish) -> Result<(), Refusal> {
        let result = match wish {
            Wish::Wifi(on) => self.network.set_wifi(on).await,
            Wish::Join(id) => self.network.join(&id, None).await,
            Wish::Bluetooth(on) => self.bluetooth.set_on(on).await,
            Wish::Device { id, connect: true } => self.bluetooth.connect(&id).await,
            Wish::Device { id, connect: false } => self.bluetooth.disconnect(&id).await,
            Wish::Volume(percent) => {
                let output = self.sound.state().borrow().output().cloned();
                let Some(output) = output else {
                    return Err(refusal("There is nothing that makes a sound."));
                };
                let volume = self.sound.set_volume(&output.id, percent).await;
                match (volume, output.muted) {
                    (Ok(()), true) => self.sound.set_muted(&output.id, false).await,
                    (volume, _) => volume,
                }
            }
            Wish::Mute(muted) => {
                let output = self.sound.state().borrow().output().cloned();
                match output {
                    Some(output) => self.sound.set_muted(&output.id, muted).await,
                    None => return Err(refusal("There is nothing that makes a sound.")),
                }
            }
            Wish::Microphone(on) => {
                let input = self.sound.state().borrow().input().cloned();
                match input {
                    Some(input) => self.sound.set_muted(&input.id, !on).await,
                    // A key for nothing.
                    None => Ok(()),
                }
            }
            Wish::Brightness(percent) => {
                let screens = self.light.state().borrow().screens.clone();
                let mut result = Ok(());
                for screen in screens {
                    result = result.and(self.light.set(&screen.id, percent).await);
                }
                result
            }
            Wish::Light(level) => self.keyboard_light.set(level).await,
            Wish::Output(id) => self.sound.choose(&id).await,
            Wish::Tailscale(on) => self.tailscale.set_connected(on).await,
            Wish::Exit(id) => self.tailscale.set_exit(id.as_deref()).await,
            Wish::SavePower(on) => self.power_control()?.save_power(on).await,
            Wish::StayOn => self.power_control()?.stay_on().await,
            Wish::StayAwake(awake) => {
                let minutes = awake.and_then(|awake| awake.until).map_or(0, |_| AWHILE);
                let control = self.power_control()?;
                control.stay_awake(awake.is_some(), minutes).await
            }
            // The profile service does this one.
            Wish::Night(_) => return Err(refusal("Night light belongs to the profile.")),
        };
        result.map_err(|e| refusal(e.to_string()))
    }

    fn power_control(&self) -> Result<&dyn PowerControl, Refusal> {
        let control = self.power_control.as_deref();
        control.ok_or_else(|| refusal("There is no session bus, so nobody can be asked."))
    }

    /// Looks for networks. What it finds arrives as news.
    pub async fn look(&self) -> Result<(), Refusal> {
        self.network
            .scan()
            .await
            .map_err(|e| refusal(e.to_string()))
    }
}

async fn power_control(session_bus: Option<&zbus::Connection>) -> Option<Arc<dyn PowerControl>> {
    let started = SessionPower::start(session_bus?).await;
    let odd = |e: &zbus::Error| tracing::warn!("nobody says what happens with power: {e}");
    Some(Arc::new(started.inspect_err(odd).ok()?))
}

/// The network that all programs of a virtual screen share. It is off without its folder.
fn pretended_tailscale() -> Arc<FakeTailscale> {
    let folder = std::env::var_os("DOMA_PERSISTENT").map(PathBuf::from);
    folder
        .and_then(|folder| FakeTailscale::following(folder.join("tailscale")).ok())
        .unwrap_or_else(|| Arc::new(FakeTailscale::absent()))
}

/// Tells only what looks different.
async fn watch<S: Clone + Send + Sync + 'static>(
    mut state: watch::Receiver<S>,
    tell: Tell,
    read: impl Fn(&S) -> News + Send + 'static,
) {
    let mut last = None;
    loop {
        let news = read(&state.borrow_and_update());
        if last.as_ref() != Some(&news) {
            tell(news.clone());
            last = Some(news);
        }
        if state.changed().await.is_err() {
            return;
        }
    }
}

fn link(link: Link) -> Use {
    match link {
        Link::Off => Use::No,
        Link::Connecting => Use::Connecting,
        Link::On => Use::Yes,
    }
}

fn network(state: &NetworkState) -> Option<tray::Network> {
    state.available.then(|| tray::Network {
        wired: state.wired.iter().any(|wired| wired.link == Link::On),
        internet: match state.online {
            Online::Local => tray::Internet::No,
            Online::SignIn => tray::Internet::SignIn,
            // Without a connection there is nothing to say about it.
            Online::Yes | Online::No | Online::Connecting => tray::Internet::Yes,
        },
        wifi: state.wifi.as_ref().map(|wifi| tray::Wifi {
            on: wifi.on,
            networks: wifi
                .networks
                .iter()
                // Control Panel has the ones that are known and far away, too.
                .filter(|network| network.waves.is_some() || network.link != Link::Off)
                .map(|network| tray::Wireless {
                    id: network.id.clone(),
                    name: network.name.clone(),
                    used: link(network.link),
                    ready: network.saved || network.security == Security::Open,
                    secured: network.security != Security::Open,
                    gone: false,
                    waves: network.waves.unwrap_or(0),
                })
                .collect(),
        }),
    })
}

fn bluetooth(state: &BluetoothState) -> Option<tray::Bluetooth> {
    (state.available && state.radio != Radio::Missing).then(|| tray::Bluetooth {
        on: state.radio == Radio::On,
        devices: state
            .devices
            .iter()
            .filter(|device| device.paired)
            .map(|device| tray::Device {
                id: device.address.clone(),
                name: if device.name.is_empty() {
                    device.address.clone()
                } else {
                    device.name.clone()
                },
                used: if device.connected { Use::Yes } else { Use::No },
                battery: device.battery,
            })
            .collect(),
    })
}

fn tailscale(state: &TailscaleState) -> Option<tray::Tailscale> {
    let address = |device: &tailscale::Device| device.address.map(|address| address.to_string());
    let online = state.devices.iter().filter(|device| device.online);
    state.available.then(|| tray::Tailscale {
        link: match state.status {
            tailscale::Status::SignedOut => tray::Link::SignedOut,
            tailscale::Status::SigningIn { .. } => tray::Link::SigningIn,
            tailscale::Status::Approval => tray::Link::Approval,
            tailscale::Status::Expired => tray::Link::Expired,
            tailscale::Status::Off => tray::Link::Off,
            tailscale::Status::Connecting => tray::Link::Connecting,
            tailscale::Status::On => tray::Link::On,
        },
        devices: online
            .clone()
            .map(|device| tray::Peer {
                name: device.name.clone(),
                full_name: match state.names {
                    true => device.full_name.clone(),
                    false => String::new(),
                },
                address: address(device).unwrap_or_default(),
                ssh: (device.sort != tailscale::Sort::Phone).then(|| state.reach(device)),
            })
            .collect(),
        exits: online
            .filter(|device| device.exit)
            .map(|device| (device.id.clone(), device.name.clone()))
            .collect(),
        exit: state.exit.as_ref().map(|exit| tray::Exit {
            id: exit.id.clone(),
            name: exit.name.clone(),
            works: exit.works,
        }),
    })
}

fn ids(state: &SoundState) -> Vec<String> {
    state
        .outputs
        .iter()
        .map(|output| output.id.clone())
        .collect()
}

fn speakers(state: &SoundState) -> Option<tray::Sound> {
    let output = state.output().filter(|_| state.available)?;
    Some(tray::Sound {
        volume: output.percent,
        muted: output.muted,
        outputs: state
            .outputs
            .iter()
            .map(|device| tray::Output {
                id: device.id.clone(),
                name: device.name.clone(),
                chosen: device.chosen,
            })
            .collect(),
    })
}

/// Laptops have one screen that can be changed.
fn brightness(state: &BacklightState) -> Option<u8> {
    Some(state.screens.first()?.percent)
}

fn battery(state: &PowerState) -> Option<tray::Battery> {
    let battery = state.battery.filter(|_| state.available)?;
    let charging = battery.charge == Charge::Charging;
    Some(tray::Battery {
        percent: battery.percent,
        plugged_in: state.plugged_in,
        charging: state.plugged_in && charging,
        // For a moment, the plug and the battery say different things.
        minutes: battery.minutes.filter(|_| state.plugged_in == charging),
        each: state
            .batteries
            .iter()
            .map(|one| (one.percent, one.turn))
            .collect(),
        stops_at: state
            .charge_limit
            .filter(|limit| limit.on)
            .map(|limit| limit.stops_at),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use doma_platform::power::Turn;

    #[test]
    fn a_service_that_is_missing_has_no_sign() {
        assert_eq!(network(&NetworkState::default()), None);
        assert_eq!(bluetooth(&BluetoothState::default()), None);
        assert_eq!(battery(&PowerState::default()), None);
        let desktop = PowerState {
            available: true,
            plugged_in: true,
            ..PowerState::default()
        };
        assert_eq!(battery(&desktop), None);
    }

    #[tokio::test]
    async fn a_virtual_screen_has_the_computer_of_the_design() {
        let system = System::pretend(None).await;
        let network = network(&system.network.state().borrow()).unwrap();
        let networks = network.wifi.unwrap().networks;
        let names: Vec<_> = networks
            .iter()
            .map(|n| (n.name.as_str(), n.used, n.ready))
            .collect();
        assert_eq!(
            names,
            [
                ("Atelier", Use::Yes, true),
                ("Atelier Guests", Use::No, false),
                ("Harbor Cafe", Use::No, true),
            ]
        );
        let devices = bluetooth(&system.bluetooth.state().borrow())
            .unwrap()
            .devices;
        assert_eq!(devices.iter().filter(|d| d.used == Use::Yes).count(), 2);
        assert_eq!(devices.len(), 3);
        let sound = speakers(&system.sound.state().borrow()).unwrap();
        assert_eq!((sound.volume, sound.outputs.len()), (62, 2));

        system.make(Wish::Volume(20)).await.unwrap();
        assert_eq!(speakers(&system.sound.state().borrow()).unwrap().volume, 20);
        system.make(Wish::Mute(true)).await.unwrap();
        assert!(speakers(&system.sound.state().borrow()).unwrap().muted);
        system.make(Wish::Output("built-in".into())).await.unwrap();
        assert_eq!(speakers(&system.sound.state().borrow()).unwrap().volume, 40);
    }

    #[tokio::test]
    async fn the_brightness_is_that_of_the_built_in_screen() {
        let mut system = System::pretend(None).await;
        assert_eq!(brightness(&system.light.state().borrow()), None);
        system.make(Wish::Brightness(40)).await.unwrap();

        system.light = Arc::new(FakeBacklight::new());
        assert_eq!(brightness(&system.light.state().borrow()), Some(60));
        system.make(Wish::Brightness(40)).await.unwrap();
        assert_eq!(brightness(&system.light.state().borrow()), Some(40));
    }

    #[test]
    fn a_connection_can_end_before_the_internet() {
        let mut state = NetworkState {
            available: true,
            ..NetworkState::default()
        };
        for (online, internet) in [
            (Online::Yes, tray::Internet::Yes),
            (Online::Local, tray::Internet::No),
            (Online::SignIn, tray::Internet::SignIn),
            (Online::No, tray::Internet::Yes),
        ] {
            state.online = online;
            assert_eq!(network(&state).unwrap().internet, internet);
        }
    }

    #[test]
    fn a_battery_is_what_it_says_with_the_plug_and_without() {
        let power = FakePower::laptop();
        let seen = |plugged_in, charge| {
            power.change(|state| {
                state.plugged_in = plugged_in;
                state.battery.as_mut().unwrap().charge = charge;
                state.charge_limit.as_mut().unwrap().on = true;
            });
            let battery = battery(&power.state().borrow()).unwrap();
            (battery.plugged_in, battery.charging, battery.minutes)
        };
        assert_eq!(seen(false, Charge::Discharging), (false, false, Some(190)));
        assert_eq!(seen(true, Charge::Charging), (true, true, Some(190)));
        // It stops at 80%, or is full.
        assert_eq!(seen(true, Charge::Holding), (true, false, None));
        assert_eq!(seen(true, Charge::Full), (true, false, None));
        // The plug is out, and the battery hasn't noticed yet.
        assert_eq!(seen(false, Charge::Charging), (false, false, None));
        let battery = battery(&power.state().borrow()).unwrap();
        assert_eq!(battery.stops_at, Some(80));
        assert_eq!(battery.each, [(80, Turn::Waiting), (46, Turn::InUse)]);
    }
}
