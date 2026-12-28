//! The real computer behind the pages, or a pretended one on a virtual screen.

use std::io::Write;
use std::os::fd::AsFd;
use std::sync::Arc;
use std::time::Duration;

use doma_bus::types::Access;
use doma_bus::{ProfileProxy, SessionProxy, handler};
use doma_hardware::devices::{Beside, Device, Devices, Group};
use doma_platform::bluetooth::{BlueZ, Bluetooth};
use doma_platform::keyboard_light::{FakeKeyboardLight, KeyboardLight, SystemKeyboardLight};
use doma_platform::network::{Network, NetworkManager};
use doma_platform::power::{FakePower, Power, PowerControl, SessionPower, UPower};
use doma_platform::region::{Region, SystemRegion};
use doma_platform::sound::{PipeWire, Sound};
use doma_platform::tailscale::{Tailscale, Tailscaled};
use doma_profile::Display;
use tokio::sync::{OnceCell, watch};
use zbus::Connection;
use zeroize::Zeroizing;

use super::plugged;
use super::rehearsal::Rehearsal;
use super::screens::{Compositor, Screens};
use super::system::System;
use crate::pages::sound::{Part, parts};
use crate::service::{Answer, Fault, FaultKind};

/// A profile service that says nothing for this long won't. Encrypting for many computers takes a moment.
const PATIENCE: Duration = Duration::from_secs(60);

/// The computer that Control Panel runs on.
#[derive(Clone, Default)]
pub struct Live {
    /// Opened when somebody first needs them.
    session: Arc<OnceCell<Connection>>,
    machine: Arc<OnceCell<Connection>>,
    rehearsal: Option<Arc<Rehearsal>>,
}

impl Live {
    /// A virtual screen never touches the radios and the clock of the computer it runs on. It gets networks and devices that
    /// exist only in memory.
    pub fn new() -> Live {
        let on_a_screen = std::env::var_os("DOMA_SCREEN").is_some();
        Live {
            rehearsal: on_a_screen.then(Arc::default),
            ..Live::default()
        }
    }

    async fn machine(&self) -> Result<Connection, Fault> {
        let machine = self.machine.get_or_try_init(Connection::system).await;
        machine.cloned().map_err(|error| Fault {
            kind: FaultKind::Gone,
            text: format!("The parts of the system can't be reached: {error}."),
        })
    }

    async fn profile(&self) -> Result<ProfileProxy<'static>, Fault> {
        let session = self.session.get_or_try_init(Connection::session).await;
        let session = session.map_err(|_| Fault::gone())?;
        ProfileProxy::new(session).await.map_err(fault)
    }
}

impl System for Live {
    fn network(&self) -> Answer<Arc<dyn Network>> {
        let live = self.clone();
        Box::pin(async move {
            if let Some(rehearsal) = &live.rehearsal {
                return Ok(rehearsal.network().await as Arc<dyn Network>);
            }
            let machine = live.machine().await?;
            Ok(Arc::new(NetworkManager::start(&machine).await) as Arc<dyn Network>)
        })
    }

    fn bluetooth(&self) -> Answer<Arc<dyn Bluetooth>> {
        let live = self.clone();
        Box::pin(async move {
            if let Some(rehearsal) = &live.rehearsal {
                return Ok(rehearsal.bluetooth().await as Arc<dyn Bluetooth>);
            }
            let machine = live.machine().await?;
            Ok(Arc::new(BlueZ::start(&machine).await) as Arc<dyn Bluetooth>)
        })
    }

    fn region(&self) -> Answer<Arc<dyn Region>> {
        let live = self.clone();
        Box::pin(async move {
            if let Some(rehearsal) = &live.rehearsal {
                return Ok(rehearsal.region() as Arc<dyn Region>);
            }
            let machine = live.machine().await?;
            Ok(Arc::new(SystemRegion::start(&machine)) as Arc<dyn Region>)
        })
    }

    fn tailscale(&self) -> Answer<Arc<dyn Tailscale>> {
        let live = self.clone();
        Box::pin(async move {
            if let Some(rehearsal) = &live.rehearsal {
                return Ok(rehearsal.tailscale() as Arc<dyn Tailscale>);
            }
            let machine = live.machine().await?;
            Ok(Arc::new(Tailscaled::start(&machine).await) as Arc<dyn Tailscale>)
        })
    }

    fn power(&self) -> Answer<Arc<dyn Power>> {
        let live = self.clone();
        Box::pin(async move {
            if live.rehearsal.is_some() {
                return Ok(Arc::new(FakePower::pretend()) as Arc<dyn Power>);
            }
            let machine = live.machine().await?;
            Ok(Arc::new(UPower::start(&machine).await) as Arc<dyn Power>)
        })
    }

    /// A virtual screen has a session manager of its own, so nothing is pretended here.
    fn power_control(&self) -> Answer<Arc<dyn PowerControl>> {
        let live = self.clone();
        patiently(async move {
            let session = live.session.get_or_try_init(Connection::session).await;
            let session = session.map_err(|_| Fault::gone())?;
            let power = SessionPower::start(session).await.map_err(fault)?;
            Ok(Arc::new(power) as Arc<dyn PowerControl>)
        })
    }

    fn sound(&self) -> Answer<Arc<dyn Sound>> {
        let live = self.clone();
        Box::pin(async move {
            match &live.rehearsal {
                Some(rehearsal) => Ok(rehearsal.sound() as Arc<dyn Sound>),
                None => Ok(Arc::new(PipeWire::start().await) as Arc<dyn Sound>),
            }
        })
    }

    fn sound_parts(&self) -> Answer<Vec<Part>> {
        let live = self.clone();
        Box::pin(async move {
            if let Some(rehearsal) = &live.rehearsal {
                return Ok(rehearsal.sound_parts());
            }
            // It reads many small files.
            let parts = tokio::task::spawn_blocking(parts::here).await;
            Ok(parts.unwrap_or_default())
        })
    }

    fn inputs(&self) -> Answer<watch::Receiver<Vec<Device>>> {
        let pretends = self.rehearsal.is_some();
        Box::pin(async move {
            match pretends {
                true => plugged::pretended().await,
                false => plugged::here().await,
            }
        })
    }

    fn keyboard_light(&self) -> Answer<Arc<dyn KeyboardLight>> {
        let live = self.clone();
        Box::pin(async move {
            if live.rehearsal.is_some() {
                return Ok(Arc::new(FakeKeyboardLight::new()) as Arc<dyn KeyboardLight>);
            }
            let machine = live.machine().await?;
            let session = std::env::var("XDG_SESSION_ID").ok();
            let light = SystemKeyboardLight::start(&machine, session.as_deref()).await;
            Ok(Arc::new(light) as Arc<dyn KeyboardLight>)
        })
    }

    fn keyboards(&self) -> Answer<Vec<Device>> {
        let pretends = self.rehearsal.is_some();
        Box::pin(async move {
            let read = move || match pretends {
                true => thinkpad().unwrap_or_default(),
                false => typed_on(&doma_hardware::Files::here()),
            };
            Ok(tokio::task::spawn_blocking(read).await.unwrap_or_default())
        })
    }

    fn open_page(&self, address: String) -> Answer<()> {
        let live = self.clone();
        patiently(async move {
            if let Some(rehearsal) = &live.rehearsal {
                rehearsal.open_page();
                return Ok(());
            }
            let browser = tokio::task::spawn_blocking(|| handler::find(handler::WEB)).await;
            let missing = "No browser is installed here. Open the address on your phone or another computer, or get one in Software.";
            let browser = browser.ok().flatten().ok_or_else(|| Fault::new(missing))?;
            let session = self::session(&live).await?;
            let opened = session.open(&browser, &[&address], "").await;
            opened.map(drop).map_err(fault)
        })
    }

    fn screens(&self) -> Answer<Arc<dyn Screens>> {
        Box::pin(async { Compositor::connect() })
    }

    fn needs_recovery_key(&self) -> Answer<bool> {
        let live = self.clone();
        patiently(async move {
            let access = live.profile().await?.access().await.map_err(fault)?;
            // An answer that can't be read comes from a newer service, which then says itself what is missing.
            let access: Option<Access> = serde_json::from_str(&access).ok();
            Ok(access == Some(Access::NotSetUp))
        })
    }

    fn put_password(&self, name: String, password: Zeroizing<String>) -> Answer<()> {
        let live = self.clone();
        patiently(async move {
            let profile = live.profile().await?;
            // It travels in a pipe, so that nobody who listens on the bus sees it. A pipe holds far more than the longest
            // password there is, so writing doesn't wait for a reader.
            let pipe = std::io::pipe().and_then(|(read, mut write)| {
                write.write_all(password.as_bytes())?;
                Ok(read)
            });
            let read = pipe.map_err(|error| {
                Fault::new(format!("The password can't be handed over: {error}."))
            })?;
            let secret = profile.set_secret(&name, read.as_fd().into()).await;
            secret.map_err(fault)
        })
    }

    fn saved_displays(&self) -> Answer<Vec<Display>> {
        let live = self.clone();
        patiently(async move {
            let displays = live.profile().await?.displays().await.map_err(fault)?;
            serde_json::from_str(&displays).map_err(|_| {
                Fault::new("The profile service gave an answer that Control Panel can't read.")
            })
        })
    }
}

fn typed_on(files: &doma_hardware::Files) -> Vec<Device> {
    let mut all = Devices::read(files, &Beside::default()).all;
    all.retain(|device| device.group == Group::Keyboards);
    all
}

/// The keyboard of the laptop that a virtual screen pretends to be. Its files are only there while they are read.
fn thinkpad() -> std::io::Result<Vec<Device>> {
    let place = std::env::var_os("XDG_RUNTIME_DIR");
    let place = place.map_or_else(std::env::temp_dir, std::path::PathBuf::from);
    let folder = place.join(format!("doma-keyboards-{}", std::process::id()));
    let devices = doma_hardware::fake::thinkpad(&folder).map(|files| typed_on(&files));
    let _ = std::fs::remove_dir_all(&folder);
    devices
}

async fn session(live: &Live) -> Result<SessionProxy<'static>, Fault> {
    let session = live.session.get_or_try_init(Connection::session).await;
    let session = session.map_err(|_| Fault::gone())?;
    SessionProxy::new(session).await.map_err(fault)
}

fn patiently<T: Send + 'static>(
    answer: impl Future<Output = Result<T, Fault>> + Send + 'static,
) -> Answer<T> {
    Box::pin(async move {
        let late = |_| Err(Fault::new("Doma got no answer. Try again in a moment."));
        let answer = tokio::time::timeout(PATIENCE, answer).await;
        answer.unwrap_or_else(late)
    })
}

fn fault(error: zbus::Error) -> Fault {
    match error {
        // What the profile service says is meant for the owner. What the bus says isn't.
        zbus::Error::MethodError(name, Some(text), _)
            if name.starts_with("os.doma.Error.") && !text.trim().is_empty() =>
        {
            Fault::new(text)
        }
        _ => Fault::gone(),
    }
}
