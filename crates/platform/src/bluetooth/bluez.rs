//! Bluetooth through BlueZ.

use super::{Answer, Ask, Bluetooth, BluetoothState, Device, Question, Radio, Sort, sort, words};
use crate::client::{Client, Fault, PATIENCE, shows};
use crate::follow::{Following, Listener, Plan, Source, Task};
use crate::mirror::{Mirror, Object};
use crate::switches;
use crate::text::shown;
use crate::{Error, Result};
use doma_switches::{KERNEL, Sort as For, Switch, turn};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use tokio::sync::{OwnedMutexGuard, oneshot, watch};
use zbus::fdo::DBusProxy;
use zbus::message::Header;
use zbus::{Connection, ObjectPath, OwnedObjectPath};

const SERVICE: &str = "org.bluez";
const ADAPTER: &str = "org.bluez.Adapter1";
const DEVICE: &str = "org.bluez.Device1";
const BATTERY: &str = "org.bluez.Battery1";
const AGENTS: &str = "org.bluez.AgentManager1";

/// How much longer than for an answer it takes until a device has woken up and answered.
const CONNECTING: u32 = 4;
/// The person has to find the code and type it.
const PAIRING: u32 = 12;

/// BlueZ, on the system bus.
#[derive(Debug)]
pub struct BlueZ {
    client: Client,
    seen: Arc<Seen>,
    /// Where the kernel takes what somebody wants of its switches.
    wishes: PathBuf,
    _switches: Option<Task>,
    following: Following,
    pairing: Shared,
    /// Belongs to whoever pairs, until everything is cleaned up.
    slot: Arc<tokio::sync::Mutex<()>>,
    /// We asked BlueZ to look for devices, and it does until we say stop.
    looking: AtomicBool,
}

impl BlueZ {
    /// Returns once the state is known, or after a few seconds if BlueZ is slow. The state then follows later.
    pub async fn start(system_bus: &Connection) -> BlueZ {
        let kernel = Path::new(KERNEL);
        BlueZ::with_switches(system_bus, PATIENCE, kernel, kernel).await
    }

    /// As [`start`](BlueZ::start), with another deadline for answers and without the switches of this computer.
    pub async fn with_patience(system_bus: &Connection, patience: Duration) -> BlueZ {
        let none = Path::new("");
        BlueZ::with_switches(system_bus, patience, none, none).await
    }

    /// The kernel tells about its switches in one file and takes wishes in the other. It is the same file, but not for a
    /// stand-in.
    pub async fn with_switches(
        system_bus: &Connection,
        patience: Duration,
        events: &Path,
        wishes: &Path,
    ) -> BlueZ {
        let seen = Arc::new(Seen::default());
        let tell = Arc::clone(&seen);
        let follow = move |switch| tell.change(|parts| parts.switch = switch);
        // A computer without any radio may have no such file.
        let switches = switches::follow(events, follow).ok();
        if switches.is_some() {
            let installed = can_be_started(system_bus).await;
            seen.change(|parts| parts.installed = installed);
        }
        let plan = Plan {
            service: SERVICE,
            source: Source::Tree("/"),
            interfaces: &[ADAPTER, DEVICE, BATTERY],
            details: None,
        };
        let following = Following::start(system_bus, plan, News(Arc::clone(&seen)));
        following.known(patience).await;
        BlueZ {
            client: Client {
                connection: system_bus.clone(),
                service: SERVICE,
                name: "BlueZ",
                what: "Bluetooth",
                patience,
            },
            seen,
            wishes: wishes.to_owned(),
            _switches: switches,
            following,
            pairing: Shared::default(),
            slot: Arc::default(),
            looking: AtomicBool::new(false),
        }
    }
}

/// Whether BlueZ is there. It starts with the first radio, so it may not be running while the only one is unplugged.
async fn can_be_started(system_bus: &Connection) -> bool {
    let names = async {
        let bus = DBusProxy::new(system_bus).await?;
        zbus::Result::Ok(bus.list_activatable_names().await?)
    };
    let names = tokio::time::timeout(PATIENCE, names).await;
    matches!(names, Ok(Ok(names)) if names.iter().any(|name| name.as_str() == SERVICE))
}

/// The state, and the two parts that it comes from.
#[derive(Debug, Default)]
struct Seen {
    state: Arc<watch::Sender<BluetoothState>>,
    parts: Mutex<Parts>,
}

#[derive(Debug, Default)]
struct Parts {
    /// As BlueZ has it, without a question.
    bluez: BluetoothState,
    /// As the kernel has it, if it has one.
    switch: Option<Switch>,
    installed: bool,
}

impl Parts {
    fn together(&self) -> BluetoothState {
        let mut now = self.bluez.clone();
        if let Some(switch) = self.switch
            && self.installed
            && now.radio != Radio::On
        {
            now.available = true;
            now.radio = match switch.hard {
                true => Radio::Blocked,
                false => Radio::Off,
            };
        }
        now
    }
}

impl Seen {
    fn parts(&self) -> MutexGuard<'_, Parts> {
        self.parts.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn change(&self, change: impl FnOnce(&mut Parts)) {
        let mut parts = self.parts();
        change(&mut parts);
        let mut now = parts.together();
        self.state.send_if_modified(|state| {
            // The question comes from the agent, and goes with its device.
            now.question = state
                .question
                .take_if(|question| now.device(&question.address).is_some());
            let changed = *state != now;
            *state = now;
            changed
        });
    }
}

struct News(Arc<Seen>);

impl Listener for News {
    fn update(&mut self, mirror: Option<&Mirror>) {
        self.0.change(|parts| {
            parts.bluez = mirror.map(read).unwrap_or_default();
            parts.installed |= parts.bluez.available;
        });
    }
}

/// The radio to use: the first one that is on, or else the first one.
fn adapter(mirror: &Mirror) -> Option<Object<'_>> {
    let mut adapters = mirror.with(ADAPTER);
    let first = adapters.next()?;
    if first.flag(ADAPTER, "Powered") {
        return Some(first);
    }
    adapters
        .find(|adapter| adapter.flag(ADAPTER, "Powered"))
        .or(Some(first))
}

fn read(mirror: &Mirror) -> BluetoothState {
    let Some(adapter) = adapter(mirror) else {
        return BluetoothState {
            available: true,
            ..BluetoothState::default()
        };
    };
    let on = adapter.flag(ADAPTER, "Powered");
    let mut devices: Vec<Device> = mirror
        .with(DEVICE)
        .filter(|device| device.link(DEVICE, "Adapter") == Some(adapter.path))
        .filter_map(device)
        .collect();
    sort(&mut devices);
    BluetoothState {
        available: true,
        radio: match adapter.text(ADAPTER, "PowerState") {
            _ if on => Radio::On,
            Some("off-blocked") => Radio::Blocked,
            _ => Radio::Off,
        },
        looking: on && adapter.flag(ADAPTER, "Discovering"),
        devices,
        question: None,
    }
}

fn device(device: Object<'_>) -> Option<Device> {
    let address = device.text(DEVICE, "Address")?;
    // Without a name, BlueZ makes one up from the address.
    let name = device
        .text(DEVICE, "Alias")
        .filter(|alias| alias.replace('-', ":") != address)
        .or(device.text(DEVICE, "Name"))
        .unwrap_or_default();
    Some(Device {
        address: address.to_owned(),
        name: shown(name.as_bytes()),
        sort: match device.text(DEVICE, "Icon").unwrap_or_default() {
            "audio-card" => Sort::Speaker,
            "audio-headphones" | "audio-headset" => Sort::Headphones,
            "input-keyboard" => Sort::Keyboard,
            "input-mouse" => Sort::Mouse,
            "input-gaming" => Sort::Gamepad,
            "phone" => Sort::Phone,
            "computer" => Sort::Computer,
            _ => Sort::Other,
        },
        paired: device.flag(DEVICE, "Paired"),
        connected: device.flag(DEVICE, "Connected"),
        battery: device
            .number(BATTERY, "Percentage")
            .map(|percent| percent.min(100) as u8),
    })
}

/// The device that is being paired, for whoever asks the questions and whoever answers them.
#[derive(Debug, Default, Clone)]
struct Shared(Arc<Mutex<Option<Pairing>>>);

#[derive(Debug)]
struct Pairing {
    address: String,
    path: String,
    /// The connection of BlueZ. Nobody else may ask.
    bluez: Option<String>,
    waiting: Option<Waiting>,
    given_up: bool,
}

#[derive(Debug)]
struct Waiting {
    answer: oneshot::Sender<Answer>,
    /// The code is a number of up to 6 digits.
    digits: bool,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Option<Pairing>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// Answers BlueZ's questions with the help of the person.
struct Agent {
    pairing: Shared,
    state: Arc<watch::Sender<BluetoothState>>,
}

#[derive(Debug, zbus::DBusError)]
#[zbus(prefix = "org.bluez.Error")]
enum No {
    #[zbus(error)]
    Bus(zbus::Error),
    Rejected(String),
    Canceled(String),
}

impl Agent {
    /// Puts a question into the state. `answered` is false for what is only shown.
    fn show(
        &self,
        header: &Header<'_>,
        device: &ObjectPath<'_>,
        ask: Ask,
        waiting: Option<Waiting>,
    ) -> std::result::Result<(), No> {
        let mut pairing = self.pairing.lock();
        let sender = header.sender().map(|name| name.as_str());
        let Some(pairing) = pairing.as_mut().filter(|pairing| {
            pairing.path == device.as_str()
                && pairing.bluez.is_some()
                && pairing.bluez.as_deref() == sender
                && !pairing.given_up
        }) else {
            return Err(No::Rejected("Doma isn't pairing this device.".into()));
        };
        pairing.waiting = waiting;
        let question = Question {
            address: pairing.address.clone(),
            ask,
        };
        self.state.send_if_modified(|state| {
            let new = state.question.as_ref() != Some(&question);
            state.question = Some(question);
            new
        });
        Ok(())
    }

    async fn ask(
        &self,
        header: &Header<'_>,
        device: &ObjectPath<'_>,
        ask: Ask,
        digits: bool,
    ) -> std::result::Result<Answer, No> {
        let (answer, answered) = oneshot::channel();
        self.show(header, device, ask, Some(Waiting { answer, digits }))?;
        match answered.await {
            Ok(Answer::No) => Err(No::Rejected("The person said no.".into())),
            Ok(answer) => Ok(answer),
            Err(_) => Err(No::Canceled("Pairing was stopped.".into())),
        }
    }

    async fn code(
        &self,
        header: &Header<'_>,
        device: &ObjectPath<'_>,
        digits: bool,
    ) -> std::result::Result<String, No> {
        match self.ask(header, device, Ask::TypeHere, digits).await? {
            Answer::Code(code) => Ok(code),
            _ => Err(No::Rejected("There is no code.".into())),
        }
    }
}

#[zbus::interface(name = "org.bluez.Agent1")]
impl Agent {
    fn release(&self) {}

    async fn request_pin_code(
        &self,
        #[zbus(header)] header: Header<'_>,
        device: OwnedObjectPath,
    ) -> std::result::Result<String, No> {
        self.code(&header, &device, false).await
    }

    async fn request_passkey(
        &self,
        #[zbus(header)] header: Header<'_>,
        device: OwnedObjectPath,
    ) -> std::result::Result<u32, No> {
        let code = self.code(&header, &device, true).await?;
        code.parse()
            .map_err(|_| No::Rejected("The code isn't a number.".into()))
    }

    fn display_pin_code(
        &self,
        #[zbus(header)] header: Header<'_>,
        device: OwnedObjectPath,
        pincode: String,
    ) -> std::result::Result<(), No> {
        self.show(
            &header,
            &device,
            Ask::TypeThere(shown(pincode.as_bytes())),
            None,
        )
    }

    /// BlueZ calls this again for every digit that is typed there.
    fn display_passkey(
        &self,
        #[zbus(header)] header: Header<'_>,
        device: OwnedObjectPath,
        passkey: u32,
        _entered: u16,
    ) -> std::result::Result<(), No> {
        self.show(
            &header,
            &device,
            Ask::TypeThere(format!("{passkey:06}")),
            None,
        )
    }

    async fn request_confirmation(
        &self,
        #[zbus(header)] header: Header<'_>,
        device: OwnedObjectPath,
        passkey: u32,
    ) -> std::result::Result<(), No> {
        let ask = Ask::Same(format!("{passkey:06}"));
        self.ask(&header, &device, ask, false).await.map(drop)
    }

    async fn request_authorization(
        &self,
        #[zbus(header)] header: Header<'_>,
        device: OwnedObjectPath,
    ) -> std::result::Result<(), No> {
        self.ask(&header, &device, Ask::Allow, false)
            .await
            .map(drop)
    }

    /// The person has chosen this device, so it may offer what it has.
    fn authorize_service(
        &self,
        #[zbus(header)] header: Header<'_>,
        device: OwnedObjectPath,
        _uuid: String,
    ) -> std::result::Result<(), No> {
        let pairing = self.pairing.lock();
        let sender = header.sender().map(|name| name.as_str());
        match &*pairing {
            Some(pairing)
                if pairing.path == device.as_str() && pairing.bluez.as_deref() == sender =>
            {
                Ok(())
            }
            _ => Err(No::Rejected("Doma isn't pairing this device.".into())),
        }
    }

    /// The device doesn't want an answer any more.
    fn cancel(&self, #[zbus(header)] header: Header<'_>) {
        let sender = header.sender().map(|name| name.as_str());
        match &mut *self.pairing.lock() {
            Some(pairing) if pairing.bluez.as_deref() == sender => pairing.waiting = None,
            _ => return,
        }
        self.state
            .send_if_modified(|state| state.question.take().is_some());
    }
}

/// An agent that is registered with BlueZ. Whatever happens, it is taken away again, and pairing with it.
struct Registered {
    client: Client,
    pairing: Shared,
    state: Arc<watch::Sender<BluetoothState>>,
    /// Where the agent is.
    place: String,
    device: String,
    slot: Option<OwnedMutexGuard<()>>,
}

impl Registered {
    async fn register(&self, agent: Agent) -> std::result::Result<(), Fault> {
        let server = self.client.connection.object_server();
        server.at(self.place.as_str(), agent).await?;
        let place = ObjectPath::try_from(self.place.as_str())?;
        self.client
            .call(
                "/org/bluez",
                AGENTS,
                "RegisterAgent",
                &(place, "KeyboardDisplay"),
            )
            .await
    }

    /// Takes everything away. With `stop`, BlueZ may still be pairing.
    fn clean_up(&mut self, stop: bool) -> impl Future<Output = ()> + Send + 'static {
        let slot = self.slot.take();
        let client = self.client.clone();
        let place = self.place.clone();
        let device = stop.then(|| self.device.clone());
        *self.pairing.lock() = None;
        self.state
            .send_if_modified(|state| state.question.take().is_some());
        async move {
            if let Some(device) = device {
                // It isn't pairing any more, more often than not.
                let _ = client
                    .call::<_, ()>(&device, DEVICE, "CancelPairing", &())
                    .await;
            }
            if let Ok(agent) = ObjectPath::try_from(place.as_str()) {
                let _ = client
                    .call::<_, ()>("/org/bluez", AGENTS, "UnregisterAgent", &agent)
                    .await;
            }
            let server = client.connection.object_server();
            let _ = server.remove::<Agent, _>(place.as_str()).await;
            drop(slot);
        }
    }
}

impl Drop for Registered {
    fn drop(&mut self) {
        // Whoever wanted to pair isn't interested any more.
        if self.slot.is_some()
            && let Ok(runtime) = tokio::runtime::Handle::try_current()
        {
            runtime.spawn(self.clean_up(true));
        }
    }
}

/// Agents of several adapters can share a connection.
static AGENT: AtomicU32 = AtomicU32::new(0);

impl BlueZ {
    async fn shows(&self, what: impl Fn(&BluetoothState) -> bool) {
        shows(
            &self.seen.state.subscribe(),
            self.client.patience,
            |state| what(state) || !state.available,
        )
        .await;
    }

    /// Turns the kernel's switches, which are what is remembered. True if BlueZ does the rest by itself.
    async fn switch(&self, on: bool) -> bool {
        let Some(before) = self.seen.parts().switch else {
            return false;
        };
        let wishes = self.wishes.clone();
        let turned = tokio::task::spawn_blocking(move || turn(&wishes, For::Bluetooth, on)).await;
        match turned.map_err(std::io::Error::other).flatten() {
            // It turns a radio on that a switch had turned off, and no other.
            Ok(()) => !on || before.soft,
            Err(e) => {
                tracing::warn!("the switch for Bluetooth can't be turned: {e}");
                false
            }
        }
    }

    /// The path of the radio, if there is one that can be used.
    fn adapter(&self) -> Result<String> {
        let (available, radio) = {
            let state = self.seen.state.borrow();
            (state.available, state.radio)
        };
        if !available {
            return Err(words::missing());
        }
        adapter(&self.following.mirror())
            .map(|adapter| adapter.path.to_owned())
            .ok_or_else(|| match radio {
                Radio::Missing => words::no_radio(),
                // It is unplugged while it is off.
                _ => words::off(),
            })
    }

    /// The path of a device, its radio and its name.
    fn find(&self, address: &str) -> Result<(String, String, String)> {
        let adapter = self.adapter()?;
        if self.seen.state.borrow().radio != Radio::On {
            return Err(words::off());
        }
        let mirror = self.following.mirror();
        let mut devices = mirror.with(DEVICE).filter(|device| {
            device.text(DEVICE, "Address") == Some(address)
                && device.link(DEVICE, "Adapter") == Some(adapter.as_str())
        });
        let found = devices.next().ok_or_else(words::unknown)?;
        let name = match device(found) {
            Some(device) if !device.name.is_empty() => device.name,
            _ => address.to_owned(),
        };
        let path = found.path.to_owned();
        Ok((path, adapter, name))
    }

    /// What BlueZ says about a device that it couldn't reach.
    fn explain(&self, fault: Fault, name: &str, doing: &str) -> Error {
        match fault.kind() {
            "NotReady" => words::off(),
            "ConnectionAttemptFailed" => words::no_answer(name),
            "Failed" if fault.name.starts_with("org.bluez.") => words::no_answer(name),
            "InProgress" | "Busy" => Error::Busy(format!(
                "{name} is busy with something else. Try again in a moment."
            )),
            _ => self.client.explain(fault, doing),
        }
    }
}

#[async_trait::async_trait]
impl Bluetooth for BlueZ {
    fn state(&self) -> watch::Receiver<BluetoothState> {
        self.seen.state.subscribe()
    }

    async fn set_on(&self, on: bool) -> Result<()> {
        let radio = self.seen.state.borrow().radio;
        if on && radio == Radio::Blocked {
            return Err(words::blocked());
        }
        if radio != Radio::Missing && self.switch(on).await {
            self.shows(|state| (state.radio == Radio::On) == on).await;
            return Ok(());
        }
        let adapter = self.adapter()?;
        let doing = match on {
            true => "turn Bluetooth on",
            false => "turn Bluetooth off",
        };
        // A computer with a radio on a stick often has another one inside. One is enough, but off means all of them.
        let radios: Vec<String> = match on {
            true => vec![adapter],
            false => self
                .following
                .mirror()
                .with(ADAPTER)
                .filter(|adapter| adapter.flag(ADAPTER, "Powered"))
                .map(|adapter| adapter.path.to_owned())
                .collect(),
        };
        for radio in radios {
            self.client
                .set(&radio, ADAPTER, "Powered", on.into())
                .await
                .map_err(|fault| self.client.explain(fault, doing))?;
        }
        self.shows(|state| (state.radio == Radio::On) == on).await;
        Ok(())
    }

    async fn look(&self) -> Result<()> {
        let adapter = self.adapter()?;
        if self.seen.state.borrow().radio != Radio::On {
            return Err(words::off());
        }
        self.looking.store(true, Ordering::Relaxed);
        match self
            .client
            .call::<_, ()>(&adapter, ADAPTER, "StartDiscovery", &())
            .await
        {
            Err(fault) if fault.kind() != "InProgress" => {
                self.looking.store(false, Ordering::Relaxed);
                return Err(match fault.kind() {
                    "NotReady" => words::off(),
                    _ => self.client.explain(fault, "look for devices"),
                });
            }
            _ => self.shows(|state| state.looking).await,
        }
        Ok(())
    }

    async fn rest(&self) -> Result<()> {
        let adapter = self.adapter()?;
        if !self.looking.swap(false, Ordering::Relaxed) {
            return Ok(());
        }
        match self
            .client
            .call::<_, ()>(&adapter, ADAPTER, "StopDiscovery", &())
            .await
        {
            // It had stopped by itself, for example because Bluetooth is off.
            Err(fault) if !matches!(fault.kind(), "Failed" | "NotReady") => {
                Err(self.client.explain(fault, "stop looking for devices"))
            }
            _ => Ok(()),
        }
    }

    async fn pair(&self, address: &str) -> Result<()> {
        let (path, _, name) = self.find(address)?;
        let place = format!("/os/doma/Pairing{}", AGENT.fetch_add(1, Ordering::Relaxed));
        let slot = match Arc::clone(&self.slot).try_lock_owned() {
            Ok(slot) => slot,
            Err(_) if self.pairing.lock().is_some() => return Err(words::another()),
            // The one before has ended, and is only being cleaned up.
            Err(_) => {
                let slot = Arc::clone(&self.slot).lock_owned();
                let slot = tokio::time::timeout(self.client.patience, slot).await;
                slot.map_err(|_| words::another())?
            }
        };
        *self.pairing.lock() = Some(Pairing {
            address: address.to_owned(),
            path: path.clone(),
            bluez: self.following.owner(),
            waiting: None,
            given_up: false,
        });
        let mut registered = Registered {
            client: self.client.clone(),
            pairing: self.pairing.clone(),
            state: Arc::clone(&self.seen.state),
            place,
            device: path.clone(),
            slot: Some(slot),
        };
        let doing = format!("pair with {name}");
        let agent = Agent {
            pairing: self.pairing.clone(),
            state: Arc::clone(&self.seen.state),
        };
        if let Err(fault) = registered.register(agent).await {
            registered.clean_up(false).await;
            return Err(self.client.explain(fault, &doing));
        }
        let limit = self.client.patience * PAIRING;
        let work = self.client.wait::<_, ()>(&path, DEVICE, "Pair", &());
        let result = self.client.within(limit, work).await;
        let given_up = {
            let pairing = self.pairing.lock();
            pairing.as_ref().is_some_and(|pairing| pairing.given_up)
        };
        let result = match result {
            Ok(()) => Ok(()),
            Err(fault) if fault.kind() == "AlreadyExists" => Ok(()),
            Err(_) if given_up => Err(words::given_up(&name)),
            Err(fault) => Err(match fault.kind() {
                "AuthenticationFailed" | "AuthenticationRejected" => words::refused(&name),
                "AuthenticationCanceled" => words::given_up(&name),
                "AuthenticationTimeout" => Error::Timeout(format!(
                    "Pairing with {name} took too long. Put it into pairing mode and try again."
                )),
                _ => self.explain(fault, &name, &doing),
            }),
        };
        if result.is_ok() {
            // From now on it may connect by itself. Without this, every connection would ask for permission.
            let trusted = self.client.set(&path, DEVICE, "Trusted", true.into()).await;
            if let Err(fault) = trusted {
                tracing::warn!("{name} is paired but not trusted: {}", fault.text);
            }
            // Some have nothing to connect to, such as phones. They are paired all the same.
            let limit = self.client.patience * CONNECTING;
            let work = self.client.wait::<_, ()>(&path, DEVICE, "Connect", &());
            if let Err(fault) = self.client.within(limit, work).await {
                tracing::info!("{name} is paired but doesn't connect: {}", fault.text);
            }
        }
        registered.clean_up(result.is_err()).await;
        if result.is_ok() {
            self.shows(|state| state.device(address).is_none_or(|device| device.paired))
                .await;
        }
        result
    }

    async fn answer(&self, answer: Answer) -> Result<()> {
        {
            let mut pairing = self.pairing.lock();
            let Some(pairing) = &mut *pairing else {
                return Err(words::no_question());
            };
            if let (Some(waiting), Answer::Code(code)) = (&pairing.waiting, &answer) {
                let digits = code.len() <= 6 && code.bytes().all(|b| b.is_ascii_digit());
                // BlueZ takes a PIN of 1 to 16 characters.
                if code.is_empty() || code.len() > 16 || (waiting.digits && !digits) {
                    return Err(words::odd_code());
                }
            }
            pairing.given_up |= answer == Answer::No;
            match pairing.waiting.take() {
                Some(waiting) => {
                    let _ = waiting.answer.send(answer);
                }
                // The code to type on the device needs no answer, but the person can still say no.
                None if answer == Answer::No => {}
                None => return Err(words::no_question()),
            }
        }
        self.seen
            .state
            .send_if_modified(|state| state.question.take().is_some());
        let stop = {
            let pairing = self.pairing.lock();
            pairing.as_ref().is_some_and(|pairing| pairing.given_up)
        };
        if stop {
            self.give_up().await;
        }
        Ok(())
    }

    async fn give_up(&self) {
        let device = {
            let mut pairing = self.pairing.lock();
            let Some(pairing) = &mut *pairing else {
                return;
            };
            pairing.given_up = true;
            pairing.waiting = None;
            pairing.path.clone()
        };
        // It fails if the pairing has ended in the meantime, which is what we want.
        let _ = self
            .client
            .call::<_, ()>(&device, DEVICE, "CancelPairing", &())
            .await;
    }

    async fn connect(&self, address: &str) -> Result<()> {
        let (path, _, name) = self.find(address)?;
        let limit = self.client.patience * CONNECTING;
        let work = self.client.wait::<_, ()>(&path, DEVICE, "Connect", &());
        match self.client.within(limit, work).await {
            Err(fault) if fault.kind() != "AlreadyConnected" => {
                Err(self.explain(fault, &name, &format!("connect {name}")))
            }
            _ => {
                self.shows(|state| state.device(address).is_none_or(|device| device.connected))
                    .await;
                Ok(())
            }
        }
    }

    async fn disconnect(&self, address: &str) -> Result<()> {
        let (path, _, name) = self.find(address)?;
        match self
            .client
            .call::<_, ()>(&path, DEVICE, "Disconnect", &())
            .await
        {
            Err(fault) if fault.kind() != "NotConnected" => {
                Err(self.client.explain(fault, &format!("disconnect {name}")))
            }
            _ => {
                self.shows(|state| state.device(address).is_none_or(|device| !device.connected))
                    .await;
                Ok(())
            }
        }
    }

    async fn forget(&self, address: &str) -> Result<()> {
        let (path, adapter, name) = match self.find(address) {
            Ok(found) => found,
            // Nothing is left to forget.
            Err(Error::NotFound(_)) if self.seen.state.borrow().radio != Radio::Missing => {
                return Ok(());
            }
            Err(e) => return Err(e),
        };
        let device = ObjectPath::try_from(path.as_str()).map_err(|_| words::unknown())?;
        match self
            .client
            .call::<_, ()>(&adapter, ADAPTER, "RemoveDevice", &device)
            .await
        {
            Err(fault) if fault.kind() != "DoesNotExist" => {
                Err(self.client.explain(fault, &format!("forget {name}")))
            }
            _ => {
                self.shows(|state| state.device(address).is_none_or(|device| !device.paired))
                    .await;
                Ok(())
            }
        }
    }
}

impl Drop for BlueZ {
    fn drop(&mut self) {
        // The connection to the bus goes on, so BlueZ would, too.
        if self.looking.load(Ordering::Relaxed)
            && let Ok(adapter) = self.adapter()
            && let Ok(runtime) = tokio::runtime::Handle::try_current()
        {
            let client = self.client.clone();
            runtime.spawn(async move {
                let _ = client
                    .call::<_, ()>(&adapter, ADAPTER, "StopDiscovery", &())
                    .await;
            });
        }
    }
}
