//! Sound that nobody hears.

use super::{Follow, LOUDEST, Sort, Sound, SoundApp, SoundDevice, SoundState, sort, words};
use crate::Result;
use crate::fake::{Script, Stage};
use std::sync::Mutex;
use std::time::Duration;
use tokio::sync::watch;

/// A computer with one loudspeaker, `fake-speaker`, and one microphone, `fake-microphone`. Both are at 60%.
#[derive(Debug)]
pub struct FakeSound {
    stage: Stage<SoundState>,
    apps: watch::Sender<Vec<SoundApp>>,
    level: watch::Sender<Option<u8>>,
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
            built_in: false,
            bluetooth: false,
        };
        FakeSound {
            apps: watch::Sender::default(),
            level: watch::Sender::new(Some(0)),
            stage: Stage::new(SoundState {
                available: true,
                outputs: vec![device("fake-speaker", "Speaker", Sort::Speaker)],
                inputs: vec![device("fake-microphone", "Microphone", Sort::Microphone)],
            }),
            before: Mutex::default(),
        }
    }

    /// The computer in the approved design, for virtual screens: two apps play, and somebody speaks.
    pub fn pretend() -> FakeSound {
        let fake = FakeSound::new();
        let device = |id: &str, name: &str, sort, percent| SoundDevice {
            id: id.into(),
            name: name.into(),
            port: None,
            sort,
            percent,
            muted: false,
            chosen: percent > 60,
            built_in: id.starts_with("built-in"),
            bluetooth: id.starts_with("bluez"),
        };
        for one in [
            device("built-in", "Built-in Audio", Sort::Speaker, 62),
            device("built-in-socket", "Built-in Audio", Sort::Headphones, 40),
            device("bluez-studio", "Studio speaker", Sort::Speaker, 40),
            device("built-in-voice", "Built-in Audio", Sort::Microphone, 70),
            device("bluez-headset", "Headset", Sort::Microphone, 50),
        ] {
            fake.plug(one);
        }
        fake.pull("fake-speaker");
        fake.pull("fake-microphone");
        let app = |name: &str, title: &str, percent| SoundApp {
            id: name.to_lowercase(),
            name: name.into(),
            icons: vec![name.to_lowercase()],
            title: Some(title.into()),
            percent,
            muted: false,
        };
        fake.play(vec![
            app("Firefox", "A film", 100),
            app("Audacity", "Harbor.flac", 80),
        ]);
        fake.speak(62);
        fake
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

    /// What plays from now on. It is gone as soon as it isn't in here.
    pub fn play(&self, apps: Vec<SoundApp>) {
        self.apps.send_replace(apps);
    }

    /// Somebody speaks this loudly.
    pub fn speak(&self, level: u8) {
        self.level.send_replace(Some(level));
    }

    /// How many are listening to a microphone right now.
    pub fn listeners(&self) -> usize {
        self.level.receiver_count()
    }

    /// Ends once nobody listens to a microphone.
    pub async fn unheard(&self) {
        self.level.closed().await;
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

    async fn update_app(
        &self,
        call: String,
        id: &str,
        change: impl Fn(&mut SoundApp),
    ) -> Result<()> {
        let ready = || match self.stage.state.borrow().available {
            false => Err(words::missing()),
            true if self.apps.borrow().iter().any(|app| app.id == id) => Ok(()),
            true => Err(words::silent()),
        };
        ready()?;
        self.stage.turn(call).await?;
        ready()?;
        let is_it = |app: &&mut SoundApp| app.id == id;
        self.apps
            .send_modify(|apps| apps.iter_mut().filter(is_it).for_each(change));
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

    fn apps(&self) -> Follow<Vec<SoundApp>> {
        Follow {
            state: self.apps.subscribe(),
            _task: None,
        }
    }

    async fn set_app_volume(&self, id: &str, percent: u8) -> Result<()> {
        let percent = percent.min(LOUDEST);
        self.update_app(format!("set-app-volume {id} {percent}"), id, |app| {
            app.percent = percent;
        })
        .await
    }

    async fn set_app_muted(&self, id: &str, muted: bool) -> Result<()> {
        self.update_app(format!("set-app-muted {id} {muted}"), id, |app| {
            app.muted = muted;
        })
        .await
    }

    fn level(&self, id: &str) -> Follow<Option<u8>> {
        let state = match self.ready(id) {
            Ok(()) => self.level.subscribe(),
            Err(_) => watch::channel(None).1,
        };
        Follow { state, _task: None }
    }

    async fn test(&self, id: &str) -> Result<()> {
        self.ready(id)?;
        self.stage.turn(format!("test {id}")).await?;
        self.ready(id)
    }
}
