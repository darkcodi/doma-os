//! The computer from the approved mock, in memory.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard};

use doma_platform::bluetooth::{Bluetooth, FakeBluetooth, FakeDevice, Sort};
use doma_platform::network::{FakeNetwork, Network, Security};
use doma_profile::Display;
use zeroize::Zeroizing;

use super::displays_page::Desktop;
use crate::pages::devices::screens::{Compositor, Screens};
use crate::pages::devices::system::System;
use crate::service::{Answer, Fault};

#[derive(Clone, Default)]
pub struct Computer {
    pub network: Arc<FakeNetwork>,
    pub bluetooth: Arc<FakeBluetooth>,
    /// `None` until a test starts one.
    pub desktop: Option<Arc<Desktop>>,
    pub kept: Arc<Mutex<Kept>>,
}

/// What the profile service would have.
#[derive(Default)]
pub struct Kept {
    pub passwords: BTreeMap<String, String>,
    pub displays: Vec<Display>,
    /// The next request is refused with this sentence.
    pub refuse: Option<&'static str>,
}

impl Computer {
    pub async fn new() -> Computer {
        let computer = Computer::default();
        let air = &computer.network;
        air.router("Atelier", Security::Password, Some("in the drawer"), 4);
        air.router("Atelier Guests", Security::Password, Some("welcome in"), 4);
        air.router("Harbor Cafe", Security::Open, None, 2);
        air.router("Lindqvist", Security::Password, Some("no idea at all"), 2);
        air.router("Printer-7F20", Security::Open, None, 1);
        air.join("password:Atelier", Some("in the drawer"))
            .await
            .expect("the right password");
        let bluetooth = &computer.bluetooth;
        bluetooth.look().await.expect("a radio that is on");
        for (address, name, sort, battery) in [
            ("11", "Studio speaker", Sort::Speaker, 82),
            ("22", "Desk keyboard", Sort::Keyboard, 64),
            ("33", "Gamepad", Sort::Gamepad, 90),
        ] {
            bluetooth.device(device(address, name, sort, Some(battery)));
            bluetooth.pair(address).await.expect("a device that pairs");
        }
        bluetooth
            .disconnect("33")
            .await
            .expect("a connected device");
        bluetooth.rest().await.expect("a radio that is on");
        computer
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

pub fn device(address: &str, name: &str, sort: Sort, battery: Option<u8>) -> FakeDevice {
    FakeDevice {
        address: address.into(),
        name: name.into(),
        sort,
        battery,
        ask: None,
        code: String::new(),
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

    fn screens(&self) -> Answer<Arc<dyn Screens>> {
        let socket = self.desktop.as_ref().map(|desktop| desktop.socket());
        Box::pin(async move { Compositor::connect(&socket.unwrap_or_default()) })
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
