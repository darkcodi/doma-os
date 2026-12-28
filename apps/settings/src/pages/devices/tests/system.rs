//! The computer from the approved mock, in memory.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard};

use doma_hardware::devices::Device;
use doma_platform::bluetooth::{Bluetooth, FakeBluetooth};
use doma_platform::keyboard_light::{FakeKeyboardLight, KeyboardLight};
use doma_platform::network::{FakeNetwork, Network};
use doma_platform::power::{FakePower, FakePowerControl, Power, PowerControl};
use doma_platform::region::{FakeRegion, Region};
use doma_platform::sound::{FakeSound, Sound};
use doma_platform::tailscale::{FakeTailscale, Tailscale};
use doma_profile::Display;
use tokio::sync::watch;
use zeroize::Zeroizing;

use super::displays_page::Desktop;
use crate::pages::devices::rehearsal::Rehearsal;
use crate::pages::devices::screens::{Compositor, Screens};
use crate::pages::devices::system::System;
use crate::pages::sound::Part;
use crate::service::{Answer, Fault};

#[derive(Clone, Default)]
pub struct Computer {
    pub network: Arc<FakeNetwork>,
    pub bluetooth: Arc<FakeBluetooth>,
    pub region: Arc<FakeRegion>,
    pub tailscale: Arc<FakeTailscale>,
    pub power: Arc<FakePower>,
    pub power_control: Arc<FakePowerControl>,
    pub sound: Arc<FakeSound>,
    /// Mice and the like. Nothing is plugged in until a test says so.
    pub inputs: watch::Sender<Vec<Device>>,
    /// That of a ThinkPad.
    pub keyboard_light: Arc<FakeKeyboardLight>,
    pub keyboards: Vec<Device>,
    /// `None` until a test starts one.
    pub desktop: Option<Arc<Desktop>>,
    /// Instead of the desktop: screens without a socket.
    pub screens: Option<Arc<dyn Screens>>,
    pub kept: Arc<Mutex<Kept>>,
}

/// What the profile service would have.
#[derive(Default)]
pub struct Kept {
    pub passwords: BTreeMap<String, String>,
    pub displays: Vec<Display>,
    /// The web pages that the browser has shown.
    pub pages: Vec<String>,
    pub needs_recovery_key: bool,
    /// The next request is refused with this sentence.
    pub refuse: Option<&'static str>,
}

impl Computer {
    pub async fn new() -> Computer {
        let rehearsal = Rehearsal::default();
        Computer {
            network: rehearsal.network().await,
            bluetooth: rehearsal.bluetooth().await,
            ..Computer::default()
        }
    }

    pub fn kept(&self) -> MutexGuard<'_, Kept> {
        self.kept.lock().expect("no test panicked with it")
    }

    fn answer<T: Send + 'static>(
        &self,
        run: impl FnOnce(&mut Kept) -> T + Send + 'static,
    ) -> Answer<T> {
        let computer = self.clone();
        Box::pin(async move {
            let mut kept = computer.kept();
            match kept.refuse.take() {
                Some(why) => Err(Fault::new(why)),
                None => Ok(run(&mut kept)),
            }
        })
    }
}

impl System for Computer {
    fn network(&self) -> Answer<Arc<dyn Network>> {
        let network = self.network.clone();
        Box::pin(async move { Ok(network as Arc<dyn Network>) })
    }

    fn bluetooth(&self) -> Answer<Arc<dyn Bluetooth>> {
        let bluetooth = self.bluetooth.clone();
        Box::pin(async move { Ok(bluetooth as Arc<dyn Bluetooth>) })
    }

    fn region(&self) -> Answer<Arc<dyn Region>> {
        let region = self.region.clone();
        self.answer(|_| region as Arc<dyn Region>)
    }

    fn tailscale(&self) -> Answer<Arc<dyn Tailscale>> {
        let tailscale = self.tailscale.clone();
        Box::pin(async move { Ok(tailscale as Arc<dyn Tailscale>) })
    }

    fn power(&self) -> Answer<Arc<dyn Power>> {
        let power = self.power.clone();
        Box::pin(async move { Ok(power as Arc<dyn Power>) })
    }

    fn power_control(&self) -> Answer<Arc<dyn PowerControl>> {
        let power = self.power_control.clone();
        Box::pin(async move { Ok(power as Arc<dyn PowerControl>) })
    }

    fn sound(&self) -> Answer<Arc<dyn Sound>> {
        let sound = self.sound.clone();
        Box::pin(async move { Ok(sound as Arc<dyn Sound>) })
    }

    fn sound_parts(&self) -> Answer<Vec<Part>> {
        Box::pin(async { Ok(Rehearsal::default().sound_parts()) })
    }

    fn inputs(&self) -> Answer<watch::Receiver<Vec<Device>>> {
        let inputs = self.inputs.subscribe();
        Box::pin(async move { Ok(inputs) })
    }

    fn keyboard_light(&self) -> Answer<Arc<dyn KeyboardLight>> {
        let light = self.keyboard_light.clone();
        Box::pin(async move { Ok(light as Arc<dyn KeyboardLight>) })
    }

    fn keyboards(&self) -> Answer<Vec<Device>> {
        let keyboards = self.keyboards.clone();
        Box::pin(async move { Ok(keyboards) })
    }

    fn open_page(&self, address: String) -> Answer<()> {
        self.answer(|kept| kept.pages.push(address))
    }

    fn screens(&self) -> Answer<Arc<dyn Screens>> {
        if let Some(screens) = self.screens.clone() {
            return Box::pin(async move { Ok(screens) });
        }
        let socket = self.desktop.as_ref().map(|desktop| desktop.socket());
        Box::pin(async move { Compositor::connect_to(&socket.unwrap_or_default()) })
    }

    fn needs_recovery_key(&self) -> Answer<bool> {
        let needs = self.kept().needs_recovery_key;
        Box::pin(async move { Ok(needs) })
    }

    fn put_password(&self, name: String, password: Zeroizing<String>) -> Answer<()> {
        self.answer(move |kept| {
            kept.passwords.insert(name, password.to_string());
        })
    }

    fn saved_displays(&self) -> Answer<Vec<Display>> {
        self.answer(|kept| kept.displays.clone())
    }
}
