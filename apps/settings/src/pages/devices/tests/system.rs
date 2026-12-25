//! The computer from the approved mock, in memory.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard};

use doma_platform::network::{FakeNetwork, Network, Security};
use doma_profile::Display;
use zeroize::Zeroizing;

use crate::pages::devices::system::System;
use crate::service::{Answer, Fault};

#[derive(Clone, Default)]
pub struct Computer {
    pub network: Arc<FakeNetwork>,
    kept: Arc<Mutex<Kept>>,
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

impl System for Computer {
    fn network(&self) -> Answer<Arc<dyn Network>> {
        let network = self.network.clone();
        Box::pin(async move { Ok(network as Arc<dyn Network>) })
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
