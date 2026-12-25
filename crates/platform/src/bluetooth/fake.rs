//! Bluetooth that exists only in memory.

use super::{Answer, Ask, Bluetooth, BluetoothState, Device, Question, Radio, Sort, sort, words};
use crate::fake::{Script, Stage};
use crate::{Error, Result};
use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;
use tokio::sync::{oneshot, watch};

/// A computer with Bluetooth that is on, and no devices.
#[derive(Debug)]
pub struct FakeBluetooth {
    stage: Stage<BluetoothState>,
    air: Mutex<Air>,
}

/// A device somewhere near.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FakeDevice {
    pub address: String,
    pub name: String,
    pub sort: Sort,
    pub battery: Option<u8>,
    /// What it asks when it is paired.
    pub ask: Option<Ask>,
    /// The code that has to be typed for [`Ask::TypeHere`].
    pub code: String,
}

#[derive(Debug, Default)]
struct Air {
    /// Devices that are switched on, by address.
    near: BTreeMap<String, FakeDevice>,
    pairing: Option<Pairing>,
    before: Option<BluetoothState>,
}

#[derive(Debug)]
struct Pairing {
    answer: Option<oneshot::Sender<Answer>>,
    outcome: watch::Sender<Outcome>,
}

/// What happens away from this computer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Outcome {
    Open,
    /// The person has typed the code on the device.
    Typed,
    Stopped,
}

impl Default for FakeBluetooth {
    fn default() -> FakeBluetooth {
        FakeBluetooth::new()
    }
}

/// Lets the next pairing begin when this one ends, however it ends.
struct Slot<'a>(&'a FakeBluetooth);

impl Drop for Slot<'_> {
    fn drop(&mut self) {
        self.0.air().pairing = None;
        self.0.stage.change(|state| state.question = None);
    }
}

impl FakeBluetooth {
    pub fn new() -> FakeBluetooth {
        FakeBluetooth {
            stage: Stage::new(BluetoothState {
                available: true,
                radio: Radio::On,
                ..BluetoothState::default()
            }),
            air: Mutex::default(),
        }
    }

    /// How long a request waits for an answer that never comes.
    pub fn patience(mut self, patience: Duration) -> FakeBluetooth {
        self.stage.patience = patience;
        self
    }

    pub fn script(&self) -> &Script {
        &self.stage.script
    }

    /// Somebody switches a device on. It shows up while looking, or at once if it is paired.
    pub fn device(&self, device: FakeDevice) {
        self.air().near.insert(device.address.clone(), device);
        self.refresh();
    }

    /// Somebody switches it off, or walks away with it.
    pub fn device_gone(&self, address: &str) {
        self.air().near.remove(address);
        self.stage.change(|state| {
            state
                .devices
                .retain(|device| device.address != address || device.paired);
            for device in &mut state.devices {
                if device.address == address {
                    device.connected = false;
                    device.battery = None;
                }
            }
            sort(&mut state.devices);
        });
        self.stop_pairing();
    }

    /// The person types the code of [`Ask::TypeThere`] on the device.
    pub fn typed(&self) {
        if let Some(pairing) = &self.air().pairing {
            pairing.outcome.send_replace(Outcome::Typed);
        }
    }

    /// Somebody uses the key or switch for Bluetooth.
    pub fn block(&self, blocked: bool) {
        self.radio(match blocked {
            true => Radio::Blocked,
            false => Radio::Off,
        });
    }

    /// The Bluetooth stick is pulled out.
    pub fn lose_radio(&self) {
        self.stage.change(|state| {
            *state = BluetoothState {
                available: true,
                ..BluetoothState::default()
            };
        });
        self.stop_pairing();
    }

    /// The service stops. Every request fails until it starts again.
    pub fn stop(&self) {
        let before = self.stage.state.send_replace(BluetoothState::default());
        self.air().before = Some(before);
        self.stop_pairing();
    }

    pub fn start(&self) {
        let before = self.air().before.take();
        if let Some(before) = before {
            self.stage.state.send_replace(before);
        }
    }

    fn air(&self) -> MutexGuard<'_, Air> {
        self.air.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn stop_pairing(&self) {
        if let Some(pairing) = &self.air().pairing {
            pairing.outcome.send_replace(Outcome::Stopped);
        }
    }

    fn radio(&self, radio: Radio) {
        self.stage.change(|state| {
            state.radio = radio;
            if radio != Radio::On {
                state.looking = false;
                state.devices.retain(|device| device.paired);
                for device in &mut state.devices {
                    device.connected = false;
                    device.battery = None;
                }
                sort(&mut state.devices);
            }
        });
    }

    /// Shows what is near while looking.
    fn refresh(&self) {
        let near = self.air().near.clone();
        self.stage.change(|state| {
            if state.looking {
                for found in near.values() {
                    if state.device(&found.address).is_none() {
                        state.devices.push(Device {
                            address: found.address.clone(),
                            name: found.name.clone(),
                            sort: found.sort,
                            paired: false,
                            connected: false,
                            battery: None,
                        });
                    }
                }
            }
            sort(&mut state.devices);
        });
    }

    fn usable(&self) -> Result<()> {
        let state = self.stage.state.borrow();
        match (state.available, state.radio) {
            (false, _) => Err(words::missing()),
            (_, Radio::Missing) => Err(words::no_radio()),
            _ => Ok(()),
        }
    }

    fn find(&self, address: &str) -> Result<Device> {
        self.usable()?;
        let state = self.stage.state.borrow();
        if state.radio != Radio::On {
            return Err(words::off());
        }
        state.device(address).cloned().ok_or_else(words::unknown)
    }

    fn update(&self, address: &str, change: impl FnOnce(&mut Device)) {
        self.stage.change(|state| {
            let mut devices = state.devices.iter_mut();
            if let Some(device) = devices.find(|device| device.address == address) {
                change(device);
            }
            sort(&mut state.devices);
        });
    }

    fn link(&self, address: &str) -> bool {
        let near = self.air().near.get(address).cloned();
        if let Some(near) = &near {
            self.update(address, |device| {
                device.connected = true;
                device.battery = near.battery;
            });
        }
        near.is_some()
    }
}

#[async_trait::async_trait]
impl Bluetooth for FakeBluetooth {
    fn state(&self) -> watch::Receiver<BluetoothState> {
        self.stage.state.subscribe()
    }

    async fn set_on(&self, on: bool) -> Result<()> {
        self.usable()?;
        if on && self.stage.state.borrow().radio == Radio::Blocked {
            return Err(words::blocked());
        }
        self.stage.turn(format!("set-on {on}")).await?;
        self.radio(match on {
            true => Radio::On,
            false => Radio::Off,
        });
        Ok(())
    }

    async fn look(&self) -> Result<()> {
        self.usable()?;
        if self.stage.state.borrow().radio != Radio::On {
            return Err(words::off());
        }
        self.stage.turn("look".into()).await?;
        self.stage.change(|state| state.looking = true);
        self.refresh();
        Ok(())
    }

    async fn rest(&self) -> Result<()> {
        self.usable()?;
        if !self.stage.state.borrow().looking {
            return Ok(());
        }
        self.stage.turn("rest".into()).await?;
        self.stage.change(|state| state.looking = false);
        Ok(())
    }

    async fn pair(&self, address: &str) -> Result<()> {
        let device = self.find(address)?;
        let name = match device.name.as_str() {
            "" => address,
            name => name,
        };
        let (outcome, mut happens) = watch::channel(Outcome::Open);
        {
            let mut air = self.air();
            if air.pairing.is_some() {
                return Err(words::another());
            }
            air.pairing = Some(Pairing {
                answer: None,
                outcome,
            });
        }
        let _slot = Slot(self);
        self.stage.turn(format!("pair {address}")).await?;
        let Some(near) = self.air().near.get(address).cloned() else {
            return Err(words::no_answer(name));
        };
        if let Some(ask) = &near.ask {
            let (answer, answered) = oneshot::channel();
            if let Some(pairing) = &mut self.air().pairing {
                pairing.answer = (!matches!(ask, Ask::TypeThere(_))).then_some(answer);
            }
            self.stage.change(|state| {
                state.question = Some(Question {
                    address: address.to_owned(),
                    ask: ask.clone(),
                });
            });
            let answer = tokio::select! {
                Ok(answer) = answered => Some(answer),
                Ok(outcome) = happens.wait_for(|outcome| *outcome != Outcome::Open) => {
                    (*outcome == Outcome::Typed).then_some(Answer::Yes)
                }
                else => None,
            };
            self.usable()?;
            if !self.air().near.contains_key(address) {
                return Err(words::no_answer(name));
            }
            match (ask, answer) {
                (Ask::TypeHere, Some(Answer::Code(code))) if code == near.code => {}
                (Ask::TypeHere, Some(Answer::Code(_))) => return Err(words::refused(name)),
                (Ask::Same(_) | Ask::TypeThere(_) | Ask::Allow, Some(Answer::Yes)) => {}
                _ => return Err(words::given_up(name)),
            }
        }
        self.find(address)?;
        self.update(address, |device| device.paired = true);
        self.link(address);
        Ok(())
    }

    async fn answer(&self, answer: Answer) -> Result<()> {
        if let Answer::Code(code) = &answer
            && (code.is_empty() || code.len() > 16)
        {
            return Err(words::odd_code());
        }
        let waiting = {
            let mut air = self.air();
            air.pairing.as_mut().map(|pairing| pairing.answer.take())
        };
        match waiting {
            Some(Some(waiting)) => {
                let _ = waiting.send(answer);
            }
            Some(None) if answer == Answer::No => self.stop_pairing(),
            _ => return Err(words::no_question()),
        }
        self.stage.change(|state| state.question = None);
        Ok(())
    }

    async fn give_up(&self) {
        self.stop_pairing();
    }

    async fn connect(&self, address: &str) -> Result<()> {
        let device = self.find(address)?;
        self.stage.turn(format!("connect {address}")).await?;
        match self.link(address) {
            true => Ok(()),
            false => Err(words::no_answer(&device.name)),
        }
    }

    async fn disconnect(&self, address: &str) -> Result<()> {
        self.find(address)?;
        self.stage.turn(format!("disconnect {address}")).await?;
        self.update(address, |device| {
            device.connected = false;
            device.battery = None;
        });
        Ok(())
    }

    async fn forget(&self, address: &str) -> Result<()> {
        match self.find(address) {
            Err(Error::NotFound(_)) if self.usable().is_ok() => return Ok(()),
            found => found?,
        };
        self.stage.turn(format!("forget {address}")).await?;
        self.stage
            .change(|state| state.devices.retain(|device| device.address != address));
        self.refresh();
        Ok(())
    }
}
