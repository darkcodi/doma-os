//! Network, Bluetooth, sound and battery, from Doma's adapters in the form that the tray shows.

use super::{Tell, refusal};
use crate::model::tray::{self, Use, Wish};
use crate::model::{News, Refusal};
use doma_platform::backlight::{Backlight, FakeBacklight, SystemBacklight};
use doma_platform::bluetooth::{
    BlueZ, Bluetooth, BluetoothState, FakeBluetooth, FakeDevice, Radio, Sort,
};
use doma_platform::network::{FakeNetwork, Link, Network, NetworkManager, NetworkState, Security};
use doma_platform::power::{Charge, FakePower, Power, PowerState, UPower};
use doma_platform::region::{FakeRegion, Region, SystemRegion};
use doma_platform::sound::{self, FakeSound, PipeWire, Sound, SoundDevice, SoundState};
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
    pub region: Arc<dyn Region>,
    pub light: Arc<dyn Backlight>,
}

/// Where the keys for the brightness stop, in percent. The eye sees the first steps better than the last ones, and below
/// 5% some screens can't be read any more.
const LIGHT: [u8; 11] = [5, 10, 20, 30, 40, 50, 60, 70, 80, 90, 100];

fn next_light(now: u8, up: bool) -> Option<u8> {
    match up {
        true => LIGHT.into_iter().find(|step| *step > now),
        false => LIGHT.into_iter().rev().find(|step| *step < now),
    }
}

impl System {
    /// The computer itself. Takes a few seconds if a service is slow, and fails only without a system bus.
    pub async fn real() -> zbus::Result<System> {
        let bus = zbus::Connection::system().await?;
        // One that is slow doesn't make the others wait.
        let region = SystemRegion::start(&bus);
        let session = std::env::var("XDG_SESSION_ID").ok();
        let (network, bluetooth, sound, power, light) = tokio::join!(
            NetworkManager::start(&bus),
            BlueZ::start(&bus),
            PipeWire::start(),
            UPower::start(&bus),
            SystemBacklight::start(&bus, session.as_deref()),
        );
        Ok(System {
            network: Arc::new(network),
            bluetooth: Arc::new(bluetooth),
            sound: Arc::new(sound),
            power: Arc::new(power),
            region: Arc::new(region),
            light: Arc::new(light),
        })
    }

    /// The computer in the approved design, for virtual screens. Nothing of the real one is touched.
    pub async fn pretend() -> System {
        let network = FakeNetwork::new();
        network.router("Atelier", Security::Password, Some("teapot-robot"), 4);
        network.router("Atelier Guests", Security::Password, Some("lighthouse"), 3);
        network.router("Harbor Cafe", Security::Open, None, 2);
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
            power: Arc::new(FakePower::new()),
            region: Arc::new(FakeRegion::new()),
            light: Arc::new(FakeBacklight::new()),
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
        tasks.spawn(watch(self.sound.state(), tell.clone(), |state| {
            News::Sound(speakers(state))
        }));
        tasks.spawn(watch(self.power.state(), tell.clone(), |state| {
            News::Battery(battery(state))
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
            Wish::Microphone => {
                let input = self.sound.state().borrow().input().cloned();
                match input {
                    Some(input) => self.sound.set_muted(&input.id, !input.muted).await,
                    // A key for nothing.
                    None => Ok(()),
                }
            }
            Wish::Light(up) => {
                let screens = self.light.state().borrow().screens.clone();
                let mut result = Ok(());
                for screen in screens {
                    if let Some(percent) = next_light(screen.percent, up) {
                        result = result.and(self.light.set(&screen.id, percent).await);
                    }
                }
                result
            }
            Wish::Output(id) => self.sound.choose(&id).await,
            // The profile service does this one.
            Wish::Night(_) => return Err(refusal("Night light belongs to the profile.")),
        };
        result.map_err(|e| refusal(e.to_string()))
    }

    /// Looks for networks. What it finds arrives as news.
    pub async fn look(&self) -> Result<(), Refusal> {
        self.network
            .scan()
            .await
            .map_err(|e| refusal(e.to_string()))
    }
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
        wifi: state.wifi.as_ref().map(|wifi| tray::Wifi {
            on: wifi.on,
            networks: wifi
                .networks
                .iter()
                // Settings has the ones that are known and far away, too.
                .filter(|network| network.bars.is_some() || network.link != Link::Off)
                .map(|network| tray::Wireless {
                    id: network.id.clone(),
                    name: network.name.clone(),
                    used: link(network.link),
                    ready: network.saved || network.security == Security::Open,
                    bars: network.bars.unwrap_or(0),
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

fn battery(state: &PowerState) -> Option<tray::Battery> {
    let battery = state.battery.filter(|_| state.available)?;
    Some(tray::Battery {
        percent: battery.percent,
        charging: match battery.charge {
            Charge::Charging | Charge::Full => true,
            Charge::Discharging => false,
            Charge::Holding => state.plugged_in,
        },
        minutes: battery.minutes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use doma_platform::power::{Battery, Level};

    #[test]
    fn a_service_that_is_missing_has_no_sign() {
        assert_eq!(network(&NetworkState::default()), None);
        assert_eq!(bluetooth(&BluetoothState::default()), None);
        assert_eq!(battery(&PowerState::default()), None);
        let desktop = PowerState {
            available: true,
            plugged_in: true,
            battery: None,
        };
        assert_eq!(battery(&desktop), None);
    }

    #[tokio::test]
    async fn a_virtual_screen_has_the_computer_of_the_design() {
        let system = System::pretend().await;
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
    async fn the_keys_for_the_brightness_go_all_the_way_in_steps() {
        let system = System::pretend().await;
        let mut light = system.light.state();
        let mut now = || light.borrow_and_update().screens[0].percent;
        assert_eq!(now(), 60);
        let mut seen = Vec::new();
        for up in [false, true] {
            for _ in 0..12 {
                system.make(Wish::Light(up)).await.unwrap();
                seen.push(now());
            }
        }
        seen.dedup();
        assert_eq!(
            seen,
            [
                50, 40, 30, 20, 10, 5, 10, 20, 30, 40, 50, 60, 70, 80, 90, 100
            ]
        );
        // Where the kernel left it, in between and too dark.
        assert_eq!((next_light(1, true), next_light(1, false)), (Some(5), None));
        assert_eq!(next_light(62, false), Some(60));
    }

    #[test]
    fn a_battery_that_is_spared_counts_as_charging() {
        let state = PowerState {
            available: true,
            plugged_in: true,
            battery: Some(Battery {
                percent: 80,
                charge: Charge::Holding,
                minutes: None,
                level: Level::Fine,
            }),
        };
        assert!(battery(&state).unwrap().charging);
    }
}
