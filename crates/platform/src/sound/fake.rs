//! Sound that nobody hears.

use super::{LOUDEST, Sort, Sound, SoundDevice, SoundState, sort, words};
use crate::Result;
use crate::fake::{Script, Stage};
use std::sync::Mutex;
use std::time::Duration;
use tokio::sync::watch;

/// A computer with one loudspeaker, `fake-speaker`, and one microphone, `fake-microphone`. Both are at 60%.
#[derive(Debug)]
pub struct FakeSound {
    stage: Stage<SoundState>,
    before: Mutex<Option<SoundState>>,
}

impl Default for FakeSound {
    fn default() -> FakeSound {
        FakeSound::new()
    }
}

impl FakeSound {
    pub fn new() -> FakeSound {
        let device = |id: &str, name: &str, sort| SoundDevice {
            id: id.into(),
            name: name.into(),
            port: None,
            sort,
            percent: 60,
            muted: false,
            chosen: true,
        };
        FakeSound {
            stage: Stage::new(SoundState {
                available: true,
                outputs: vec![device("fake-speaker", "Speaker", Sort::Speaker)],
                inputs: vec![device("fake-microphone", "Microphone", Sort::Microphone)],
            }),
            before: Mutex::default(),
        }
    }

    /// How long a request waits for an answer that never comes.
    pub fn patience(mut self, patience: Duration) -> FakeSound {
        self.stage.patience = patience;
        self
    }

    pub fn script(&self) -> &Script {
        &self.stage.script
    }

    /// Somebody plugs a device in, or changes one with its own buttons.
    pub fn plug(&self, device: SoundDevice) {
        self.stage.change(|state| {
            let list = match device.sort {
                Sort::Microphone => &mut state.inputs,
                _ => &mut state.outputs,
            };
            list.retain(|other| other.id != device.id);
            if device.chosen {
                list.iter_mut().for_each(|other| other.chosen = false);
            }
            list.push(device);
            sort(list);
        });
    }

    /// Somebody pulls it out. If it was in use, another one takes over.
    pub fn pull(&self, id: &str) {
        self.stage.change(|state| {
            for list in [&mut state.outputs, &mut state.inputs] {
                list.retain(|device| device.id != id);
                if !list.iter().any(|device| device.chosen)
                    && let Some(first) = list.first_mut()
                {
                    first.chosen = true;
                }
            }
        });
    }

    /// The service stops. Every request fails until it starts again.
    pub fn stop(&self) {
        let before = self.stage.state.send_replace(SoundState::default());
        *self.before.lock().unwrap_or_else(|e| e.into_inner()) = Some(before);
    }

    pub fn start(&self) {
        let before = self.before.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(before) = before {
            self.stage.state.send_replace(before);
        }
    }

    fn ready(&self, id: &str) -> Result<()> {
        let state = self.stage.state.borrow();
        match (state.available, state.device(id)) {
            (false, _) => Err(words::missing()),
            (_, None) => Err(words::gone()),
            _ => Ok(()),
        }
    }

    async fn update(
        &self,
        call: String,
        id: &str,
        change: impl Fn(&mut SoundDevice),
    ) -> Result<()> {
        self.ready(id)?;
        self.stage.turn(call).await?;
        self.ready(id)?;
        self.stage.change(|state| {
            let devices = state.outputs.iter_mut().chain(&mut state.inputs);
            devices.filter(|device| device.id == id).for_each(change);
        });
        Ok(())
    }
}

#[async_trait::async_trait]
impl Sound for FakeSound {
    fn state(&self) -> watch::Receiver<SoundState> {
        self.stage.state.subscribe()
    }

    async fn set_volume(&self, id: &str, percent: u8) -> Result<()> {
        let percent = percent.min(LOUDEST);
        self.update(format!("set-volume {id} {percent}"), id, |device| {
            device.percent = percent;
        })
        .await
    }

    async fn set_muted(&self, id: &str, muted: bool) -> Result<()> {
        self.update(format!("set-muted {id} {muted}"), id, |device| {
            device.muted = muted;
        })
        .await
    }

    async fn choose(&self, id: &str) -> Result<()> {
        self.ready(id)?;
        self.stage.turn(format!("choose {id}")).await?;
        self.ready(id)?;
        self.stage.change(|state| {
            for list in [&mut state.outputs, &mut state.inputs] {
                if list.iter().any(|device| device.id == id) {
                    list.iter_mut()
                        .for_each(|device| device.chosen = device.id == id);
                }
            }
        });
        Ok(())
    }
}
