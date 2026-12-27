use crate::bus::Bus;
use crate::mock::{Call, Mock, Values, path, values};
use crate::{PATIENCE, contract, until, when};
use doma_platform::Error;
use doma_platform::bluetooth::{
    Answer, Ask, BlueZ, Bluetooth, BluetoothState, FakeBluetooth, FakeDevice, Radio, Sort,
};
use doma_switches::Sort as For;
use doma_switches::fake::Kernel;
use std::any::Any;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use tempfile::TempDir;
use tokio::sync::watch;
use zbus::OwnedObjectPath;

/// Everything around the adapter that a test can change.
#[async_trait::async_trait]
trait World: Sync {
    fn bluetooth(&self) -> &dyn Bluetooth;
    /// Switches a device on.
    async fn device(&self, device: FakeDevice);
    async fn device_gone(&self, address: &str);
    /// The person types the code on the device.
    fn typed(&self);
    async fn block(&self);
    async fn lose_radio(&self);
    fn deny(&self);
    fn never(&self);
    fn hold(&self) -> Box<dyn Any + Send>;
    fn calls(&self) -> usize;
    async fn stop(&self);
    async fn start(&self);
}

contract!(
    finds_devices_while_it_looks,
    pairs_a_device_that_asks_nothing,
    compares_codes,
    stops_when_the_codes_differ,
    takes_the_code_of_the_device,
    shows_a_code_to_type_there,
    asks_whether_a_silent_device_may_connect,
    pairs_one_device_at_a_time,
    gives_up_pairing,
    forgets_a_pairing_that_nobody_waits_for,
    connects_and_disconnects,
    says_when_a_device_does_not_answer,
    forgets_a_device,
    turns_off_and_on,
    says_when_a_switch_has_turned_it_off,
    a_refusal_changes_nothing,
    a_late_answer_blocks_nothing_else,
    gives_up_on_an_answer_that_never_comes,
    survives_the_loss_of_the_radio,
    survives_the_end_of_the_service_while_pairing,
);

const BUDS: &str = "AC:DE:48:00:11:22";
const KEYS: &str = "AC:DE:48:00:11:33";

fn buds() -> FakeDevice {
    FakeDevice {
        address: BUDS.into(),
        name: "Studio Buds".into(),
        sort: Sort::Headphones,
        battery: Some(82),
        ask: None,
        code: String::new(),
    }
}

fn keyboard(ask: Ask) -> FakeDevice {
    FakeDevice {
        address: KEYS.into(),
        name: "Travel Keys".into(),
        sort: Sort::Keyboard,
        battery: None,
        ask: Some(ask),
        code: "0042".into(),
    }
}

async fn found(world: &dyn World, device: FakeDevice) -> (watch::Receiver<BluetoothState>, String) {
    let mut state = world.bluetooth().state();
    let address = device.address.clone();
    world.device(device).await;
    world.bluetooth().look().await.unwrap();
    until(&mut state, |s| s.device(&address).is_some()).await;
    (state, address)
}

async fn finds_devices_while_it_looks(world: &dyn World) {
    let bluetooth = world.bluetooth();
    let mut state = bluetooth.state();
    world.device(buds()).await;
    let now = state.borrow().clone();
    assert_eq!(
        (now.available, now.radio, now.looking),
        (true, Radio::On, false)
    );
    assert!(now.devices.is_empty());
    bluetooth.look().await.unwrap();
    assert!(state.borrow().looking);
    let nameless = FakeDevice {
        address: "00:11:22:33:44:55".into(),
        name: String::new(),
        sort: Sort::Other,
        ..buds()
    };
    world.device(nameless).await;
    world.device(keyboard(Ask::Allow)).await;
    let now = until(&mut state, |s| s.devices.len() == 3).await;
    let list: Vec<_> = now
        .devices
        .iter()
        .map(|d| (d.name.as_str(), d.sort, d.paired, d.connected, d.battery))
        .collect();
    assert_eq!(
        list,
        [
            ("Studio Buds", Sort::Headphones, false, false, None),
            ("Travel Keys", Sort::Keyboard, false, false, None),
            ("", Sort::Other, false, false, None),
        ]
    );
    bluetooth.rest().await.unwrap();
    until(&mut state, |s| !s.looking).await;
    // Twice is fine.
    bluetooth.rest().await.unwrap();
}

async fn pairs_a_device_that_asks_nothing(world: &dyn World) {
    let (mut state, address) = found(world, buds()).await;
    world.bluetooth().pair(&address).await.unwrap();
    assert!(state.borrow().device(BUDS).unwrap().paired);
    let now = until(&mut state, |s| {
        s.device(BUDS)
            .is_some_and(|d| d.connected && d.battery == Some(82))
    })
    .await;
    assert_eq!(now.question, None);
    // It is there in the next session, too.
    world.bluetooth().rest().await.unwrap();
    world.stop().await;
    until(&mut state, |s| !s.available).await;
    world.start().await;
    until(&mut state, |s| s.device(BUDS).is_some_and(|d| d.paired)).await;
}

/// Pairs, and answers the question that comes up.
async fn pair_and(world: &dyn World, address: &str, ask: Ask, answer: Answer) -> Result<(), Error> {
    let mut state = world.bluetooth().state();
    let reply = async {
        let now = until(&mut state, |s| s.question.is_some()).await;
        let question = now.question.unwrap();
        assert_eq!((question.address.as_str(), &question.ask), (address, &ask));
        world.bluetooth().answer(answer).await.unwrap();
    };
    let (result, ()) = tokio::join!(world.bluetooth().pair(address), reply);
    assert_eq!(state.borrow().question, None);
    result
}

async fn compares_codes(world: &dyn World) {
    let ask = Ask::Same("004217".into());
    let (state, address) = found(world, keyboard(ask.clone())).await;
    pair_and(world, &address, ask, Answer::Yes).await.unwrap();
    assert!(state.borrow().device(KEYS).unwrap().paired);
}

async fn stops_when_the_codes_differ(world: &dyn World) {
    let ask = Ask::Same("004217".into());
    let (state, address) = found(world, keyboard(ask.clone())).await;
    let result = pair_and(world, &address, ask.clone(), Answer::No).await;
    assert_eq!(
        result,
        Err(Error::Failed(
            "Pairing with Travel Keys was stopped.".into()
        ))
    );
    assert!(!state.borrow().device(KEYS).unwrap().paired);
    // Trying again is possible at once.
    pair_and(world, &address, ask, Answer::Yes).await.unwrap();
}

async fn takes_the_code_of_the_device(world: &dyn World) {
    let (mut state, address) = found(world, keyboard(Ask::TypeHere)).await;
    let nobody = world.bluetooth().answer(Answer::Yes).await;
    assert!(matches!(nobody, Err(Error::NotFound(_))), "{nobody:?}");

    let wrong = pair_and(world, &address, Ask::TypeHere, Answer::Code("1111".into())).await;
    assert!(matches!(wrong, Err(Error::Failed(_))), "{wrong:?}");
    assert!(!state.borrow().device(KEYS).unwrap().paired);

    let typing = async {
        until(&mut state, |s| s.question.is_some()).await;
        // A slip of the finger doesn't end it.
        let empty = world.bluetooth().answer(Answer::Code(String::new())).await;
        assert!(matches!(empty, Err(Error::Refused(_))), "{empty:?}");
        assert!(state.borrow().question.is_some());
        world
            .bluetooth()
            .answer(Answer::Code("0042".into()))
            .await
            .unwrap();
    };
    let (result, ()) = tokio::join!(world.bluetooth().pair(&address), typing);
    result.unwrap();
    assert!(state.borrow().device(KEYS).unwrap().paired);
}

async fn shows_a_code_to_type_there(world: &dyn World) {
    let ask = Ask::TypeThere("004217".into());
    let (state, address) = found(world, keyboard(ask.clone())).await;
    let mut watch = state.clone();
    let person = async {
        let now = until(&mut watch, |s| s.question.is_some()).await;
        assert_eq!(now.question.unwrap().ask, ask);
        world.typed();
    };
    let (result, ()) = tokio::join!(world.bluetooth().pair(&address), person);
    result.unwrap();
    let now = state.borrow();
    assert!(now.device(KEYS).unwrap().paired && now.question.is_none());
}

async fn asks_whether_a_silent_device_may_connect(world: &dyn World) {
    let (state, address) = found(world, keyboard(Ask::Allow)).await;
    pair_and(world, &address, Ask::Allow, Answer::Yes)
        .await
        .unwrap();
    assert!(state.borrow().device(KEYS).unwrap().paired);
}

async fn pairs_one_device_at_a_time(world: &dyn World) {
    let (mut state, first) = found(world, keyboard(Ask::Allow)).await;
    world.device(buds()).await;
    until(&mut state, |s| s.device(BUDS).is_some()).await;
    let second = async {
        until(&mut state, |s| s.question.is_some()).await;
        let second = world.bluetooth().pair(BUDS).await;
        assert!(matches!(second, Err(Error::Busy(_))), "{second:?}");
        world.bluetooth().answer(Answer::Yes).await.unwrap();
    };
    let (first, ()) = tokio::join!(world.bluetooth().pair(&first), second);
    first.unwrap();
    world.bluetooth().pair(BUDS).await.unwrap();
}

async fn gives_up_pairing(world: &dyn World) {
    let (mut state, address) = found(world, keyboard(Ask::TypeThere("004217".into()))).await;
    let person = async {
        until(&mut state, |s| s.question.is_some()).await;
        world.bluetooth().give_up().await;
    };
    let (result, ()) = tokio::join!(world.bluetooth().pair(&address), person);
    assert_eq!(
        result,
        Err(Error::Failed(
            "Pairing with Travel Keys was stopped.".into()
        ))
    );
    assert_eq!(state.borrow().question, None);
    // Without a pairing, there is nothing to give up.
    world.bluetooth().give_up().await;
}

async fn forgets_a_pairing_that_nobody_waits_for(world: &dyn World) {
    let (mut state, address) = found(world, keyboard(Ask::Allow)).await;
    // The window with the question is closed.
    tokio::select! {
        result = world.bluetooth().pair(&address) => panic!("{result:?}"),
        _ = until(&mut state, |s| s.question.is_some()) => {}
    }
    until(&mut state, |s| s.question.is_none()).await;
    // The old one may take a moment to end.
    pair_and(world, &address, Ask::Allow, Answer::Yes)
        .await
        .unwrap();
}

async fn connects_and_disconnects(world: &dyn World) {
    let (mut state, address) = found(world, buds()).await;
    let bluetooth = world.bluetooth();
    bluetooth.pair(&address).await.unwrap();
    until(&mut state, |s| s.device(BUDS).is_some_and(|d| d.connected)).await;
    bluetooth.disconnect(&address).await.unwrap();
    assert!(!state.borrow().device(BUDS).unwrap().connected);
    until(&mut state, |s| {
        s.device(BUDS).is_some_and(|d| d.battery.is_none())
    })
    .await;
    bluetooth.connect(&address).await.unwrap();
    assert!(state.borrow().device(BUDS).unwrap().connected);
}

async fn says_when_a_device_does_not_answer(world: &dyn World) {
    let (mut state, address) = found(world, buds()).await;
    let bluetooth = world.bluetooth();
    bluetooth.pair(&address).await.unwrap();
    world.device_gone(&address).await;
    until(&mut state, |s| s.device(BUDS).is_some_and(|d| !d.connected)).await;
    let answer = bluetooth.connect(&address).await;
    let Err(Error::Failed(text)) = &answer else {
        panic!("{answer:?}");
    };
    assert!(text.starts_with("Studio Buds doesn't answer."), "{text}");
    let unknown = bluetooth.connect("00:00:00:00:00:01").await;
    assert!(matches!(unknown, Err(Error::NotFound(_))), "{unknown:?}");
}

async fn forgets_a_device(world: &dyn World) {
    let (mut state, address) = found(world, buds()).await;
    let bluetooth = world.bluetooth();
    bluetooth.pair(&address).await.unwrap();
    bluetooth.rest().await.unwrap();
    until(&mut state, |s| !s.looking).await;
    bluetooth.forget(&address).await.unwrap();
    assert!(state.borrow().device(BUDS).is_none());
    bluetooth.forget(&address).await.unwrap();
}

async fn turns_off_and_on(world: &dyn World) {
    let (mut state, address) = found(world, buds()).await;
    let bluetooth = world.bluetooth();
    bluetooth.pair(&address).await.unwrap();
    bluetooth.set_on(false).await.unwrap();
    assert_eq!(state.borrow().radio, Radio::Off);
    until(&mut state, |s| {
        !s.looking && s.device(BUDS).is_some_and(|d| !d.connected)
    })
    .await;
    for answer in [
        bluetooth.look().await,
        bluetooth.connect(&address).await,
        bluetooth.pair(&address).await,
    ] {
        assert_eq!(answer, Err(Error::Refused("Bluetooth is off.".into())));
    }
    bluetooth.set_on(true).await.unwrap();
    assert_eq!(state.borrow().radio, Radio::On);
}

async fn says_when_a_switch_has_turned_it_off(world: &dyn World) {
    let mut state = world.bluetooth().state();
    world.block().await;
    until(&mut state, |s| s.radio == Radio::Blocked).await;
    let answer = world.bluetooth().set_on(true).await;
    assert!(matches!(answer, Err(Error::Refused(_))), "{answer:?}");
    assert_eq!(world.calls(), 0);
}

async fn a_refusal_changes_nothing(world: &dyn World) {
    let (state, address) = found(world, buds()).await;
    let before = state.borrow().clone();
    world.deny();
    let answer = world.bluetooth().pair(&address).await;
    assert!(matches!(answer, Err(Error::Denied(_))), "{answer:?}");
    world.deny();
    let answer = world.bluetooth().set_on(false).await;
    assert!(matches!(answer, Err(Error::Denied(_))), "{answer:?}");
    assert_eq!(*state.borrow(), before);
    world.bluetooth().pair(&address).await.unwrap();
}

async fn a_late_answer_blocks_nothing_else(world: &dyn World) {
    let (mut state, address) = found(world, buds()).await;
    let bluetooth = world.bluetooth();
    let gate = world.hold();
    let calls = world.calls();
    let pair = bluetooth.pair(&address);
    tokio::pin!(pair);
    let others = async {
        when(|| world.calls() > calls).await;
        world.device(keyboard(Ask::Allow)).await;
        until(&mut state, |s| s.device(KEYS).is_some()).await;
        bluetooth.rest().await.unwrap();
        until(&mut state, |s| !s.looking).await;
    };
    tokio::select! {
        biased;
        answer = &mut pair => panic!("it didn't wait: {answer:?}"),
        () = others => {}
    }
    drop(gate);
    pair.await.unwrap();
    assert!(state.borrow().device(BUDS).unwrap().paired);
}

async fn gives_up_on_an_answer_that_never_comes(world: &dyn World) {
    world.never();
    let answer = world.bluetooth().set_on(false).await;
    assert!(matches!(answer, Err(Error::Timeout(_))), "{answer:?}");
    assert_eq!(world.bluetooth().state().borrow().radio, Radio::On);
}

async fn survives_the_loss_of_the_radio(world: &dyn World) {
    let (mut state, address) = found(world, buds()).await;
    world.lose_radio().await;
    let now = until(&mut state, |s| {
        s.radio == Radio::Missing && s.devices.is_empty()
    })
    .await;
    assert!(now.available && !now.looking);
    let bluetooth = world.bluetooth();
    for answer in [
        bluetooth.set_on(true).await,
        bluetooth.look().await,
        bluetooth.pair(&address).await,
        bluetooth.connect(&address).await,
        bluetooth.forget(&address).await,
    ] {
        assert_eq!(
            answer,
            Err(Error::NotFound("This computer has no Bluetooth.".into()))
        );
    }
}

async fn survives_the_end_of_the_service_while_pairing(world: &dyn World) {
    let (mut state, address) = found(world, keyboard(Ask::Allow)).await;
    let crash = async {
        until(&mut state, |s| s.question.is_some()).await;
        world.stop().await;
    };
    let (result, ()) = tokio::join!(world.bluetooth().pair(&address), crash);
    assert!(matches!(result, Err(Error::Unavailable(_))), "{result:?}");
    let now = until(&mut state, |s| !s.available).await;
    assert_eq!(now, BluetoothState::default());
    let answer = world.bluetooth().look().await;
    assert!(matches!(answer, Err(Error::Unavailable(_))), "{answer:?}");
    world.start().await;
    until(&mut state, |s| s.radio == Radio::On).await;
    found(world, buds()).await;
    world.bluetooth().pair(BUDS).await.unwrap();
}

// The fake

struct Fake(FakeBluetooth);

impl Fake {
    async fn new() -> Fake {
        Fake(FakeBluetooth::new().patience(PATIENCE))
    }
}

#[async_trait::async_trait]
impl World for Fake {
    fn bluetooth(&self) -> &dyn Bluetooth {
        &self.0
    }
    async fn device(&self, device: FakeDevice) {
        self.0.device(device);
    }
    async fn device_gone(&self, address: &str) {
        self.0.device_gone(address);
    }
    fn typed(&self) {
        self.0.typed();
    }
    async fn block(&self) {
        self.0.block(true);
    }
    async fn lose_radio(&self) {
        self.0.lose_radio();
    }
    fn deny(&self) {
        self.0.script().deny();
    }
    fn never(&self) {
        self.0.script().never();
    }
    fn hold(&self) -> Box<dyn Any + Send> {
        Box::new(self.0.script().hold())
    }
    fn calls(&self) -> usize {
        self.0.script().calls().len()
    }
    async fn stop(&self) {
        self.0.stop();
    }
    async fn start(&self) {
        self.0.start();
    }
}

// BlueZ's stand-in. What it does follows the manual pages org.bluez.Adapter, Device, Agent and AgentManager.

const RADIO: &str = "/org/bluez/hci0";
const ADAPTER: &str = "org.bluez.Adapter1";
const DEVICE: &str = "org.bluez.Device1";
const BATTERY: &str = "org.bluez.Battery1";
const AGENT: &str = "org.bluez.Agent1";

struct Air {
    near: BTreeMap<String, FakeDevice>,
    /// Whose agent, and where.
    agent: Option<(String, String)>,
    /// Changes when the person types the code on the device, or somebody cancels.
    outcome: watch::Sender<(u32, bool)>,
}

struct Real {
    bus: Bus,
    mock: Mock,
    air: Arc<Mutex<Air>>,
    bluetooth: BlueZ,
}

fn at(address: &str) -> String {
    format!("{RADIO}/dev_{}", address.replace(':', "_"))
}

impl Real {
    async fn new() -> Real {
        let bus = Bus::start();
        let air = Arc::new(Mutex::new(Air {
            near: BTreeMap::new(),
            agent: None,
            outcome: watch::Sender::new((0, false)),
        }));
        let mock = Mock::new("org.bluez", Some("/"), {
            let air = Arc::clone(&air);
            move |call| answer(Arc::clone(&air), call)
        });
        let radio = values([
            ("Powered", true.into()),
            ("PowerState", "on".into()),
            ("Discovering", false.into()),
        ]);
        mock.add(RADIO, [(ADAPTER, radio)]).await;
        mock.start(&bus).await;
        let bluetooth = BlueZ::with_patience(&bus.connect().await, PATIENCE).await;
        Real {
            bus,
            mock,
            air,
            bluetooth,
        }
    }
}

async fn show(mock: &Mock, device: &FakeDevice) {
    let place = at(&device.address);
    if mock.has(&place) {
        return;
    }
    let mut shown = values([
        ("Address", device.address.as_str().into()),
        ("Adapter", path(RADIO)),
        ("Paired", false.into()),
        ("Connected", false.into()),
        ("Trusted", false.into()),
        ("RSSI", (-60i16).into()),
    ]);
    // Without a name, there is no such property, and the alias is made from the address.
    if device.name.is_empty() {
        shown.extend(values([("Alias", device.address.replace(':', "-").into())]));
    } else {
        let name = device.name.as_str();
        shown.extend(values([("Name", name.into()), ("Alias", name.into())]));
    }
    let icon = match device.sort {
        Sort::Headphones => "audio-headset",
        Sort::Keyboard => "input-keyboard",
        _ => "",
    };
    if !icon.is_empty() {
        shown.extend(values([("Icon", icon.into())]));
    }
    mock.add(&place, [(DEVICE, shown)]).await;
}

async fn connected(mock: &Mock, place: &str, battery: Option<u8>) {
    mock.set(place, DEVICE, "Connected", true.into()).await;
    if let Some(battery) = battery {
        mock.add(place, [(BATTERY, values([("Percentage", battery.into())]))])
            .await;
    }
}

async fn disconnected(mock: &Mock, place: &str) {
    if mock.has(place) {
        mock.set(place, DEVICE, "Connected", false.into()).await;
        mock.remove_interface(place, BATTERY).await;
    }
}

/// Asks the agent what this device wants to know. The name of BlueZ's error if it doesn't go well.
async fn ask(call: &Call, air: &Mutex<Air>, device: &FakeDevice) -> Result<(), &'static str> {
    let (agent, mut outcome) = {
        let air = air.lock().unwrap();
        let caller = call.sender();
        // Only the agent of whoever pairs counts.
        let agent = air.agent.clone().filter(|(owner, _)| *owner == caller);
        (agent, air.outcome.subscribe())
    };
    let Some(question) = &device.ask else {
        return Ok(());
    };
    let (owner, agent) = agent.ok_or("AuthenticationFailed")?;
    let place = OwnedObjectPath::try_from(call.path.as_str()).unwrap();
    let number = |code: &str| code.parse::<u32>().unwrap();
    let asking = async {
        let reply = match question {
            Ask::Same(code) => {
                call.ask(
                    &owner,
                    &agent,
                    AGENT,
                    "RequestConfirmation",
                    &(place, number(code)),
                )
                .await
            }
            Ask::TypeThere(code) => {
                call.ask(
                    &owner,
                    &agent,
                    AGENT,
                    "DisplayPasskey",
                    &(place, number(code), 0u16),
                )
                .await
                .unwrap();
                return Err("none");
            }
            Ask::TypeHere => {
                call.ask(&owner, &agent, AGENT, "RequestPasskey", &place)
                    .await
            }
            Ask::Allow => {
                call.ask(&owner, &agent, AGENT, "RequestAuthorization", &place)
                    .await
            }
        };
        let reply = reply.map_err(|_| "AuthenticationRejected")?;
        match question {
            Ask::TypeHere if reply.body().deserialize::<u32>() != Ok(number(&device.code)) => {
                Err("AuthenticationFailed")
            }
            _ => Ok(()),
        }
    };
    outcome.borrow_and_update();
    tokio::select! {
        reply = asking => if reply != Err("none") { return reply },
        _ = outcome.changed() => {}
    }
    if !matches!(question, Ask::TypeThere(_)) {
        // Cancelled from the other side.
        let _ = call.ask(&owner, &agent, AGENT, "Cancel", &()).await;
        return Err("AuthenticationCanceled");
    }
    if !outcome.has_changed().unwrap() && outcome.borrow().0 == 0 {
        outcome.changed().await.unwrap();
    }
    match outcome.borrow().1 {
        true => Ok(()),
        false => Err("AuthenticationCanceled"),
    }
}

async fn answer(air: Arc<Mutex<Air>>, call: Call) {
    let mock = call.mock.clone();
    let device = || {
        let air = air.lock().unwrap();
        air.near
            .values()
            .find(|device| at(&device.address) == call.path)
            .cloned()
    };
    let error = |kind: &str| format!("org.bluez.Error.{kind}");
    match call.what.as_str() {
        "AgentManager1.RegisterAgent" => {
            let body = call.message.body();
            let (agent, ability): (OwnedObjectPath, String) = body.deserialize().unwrap();
            assert_eq!(ability, "KeyboardDisplay");
            let taken = {
                let mut air = air.lock().unwrap();
                let taken = air.agent.is_some();
                air.agent.get_or_insert((call.sender(), agent.to_string()));
                taken
            };
            match taken {
                true => call.refuse(&error("AlreadyExists"), "Already Exists").await,
                false => call.answer(&()).await,
            }
        }
        "AgentManager1.UnregisterAgent" => {
            air.lock().unwrap().agent = None;
            call.answer(&()).await;
        }
        "Adapter1.StartDiscovery" => {
            call.answer(&()).await;
            mock.set(RADIO, ADAPTER, "Discovering", true.into()).await;
            let near: Vec<_> = air.lock().unwrap().near.values().cloned().collect();
            for device in &near {
                show(&mock, device).await;
            }
        }
        "Adapter1.StopDiscovery" => {
            call.answer(&()).await;
            mock.set(RADIO, ADAPTER, "Discovering", false.into()).await;
        }
        "Adapter1.RemoveDevice" => {
            let body = call.message.body();
            let device: OwnedObjectPath = body.deserialize().unwrap();
            mock.remove(device.as_str()).await;
            call.answer(&()).await;
        }
        "Device1.Pair" => {
            let Some(device) = device() else {
                return call
                    .refuse(&error("ConnectionAttemptFailed"), "Page Timeout")
                    .await;
            };
            match ask(&call, &air, &device).await {
                Ok(()) => {
                    mock.set(&call.path, DEVICE, "Paired", true.into()).await;
                    call.answer(&()).await;
                }
                Err(kind) => call.refuse(&error(kind), kind).await,
            }
        }
        "Device1.CancelPairing" => {
            let outcome = &air.lock().unwrap().outcome;
            outcome.send_modify(|(count, typed)| (*count, *typed) = (*count + 1, false));
        }
        "Device1.Connect" => match device() {
            Some(device) => {
                connected(&mock, &call.path, device.battery).await;
                call.answer(&()).await;
            }
            None => {
                call.refuse(&error("Failed"), "br-connection-page-timeout")
                    .await
            }
        },
        "Device1.Disconnect" => {
            disconnected(&mock, &call.path).await;
            call.answer(&()).await;
        }
        "Set Trusted" => {
            mock.set(&call.path, DEVICE, "Trusted", true.into()).await;
            call.answer(&()).await;
        }
        "Set Powered" => {
            let on = bool::try_from(call.value()).unwrap();
            power(&mock, &call.path, on, if on { "on" } else { "off" }).await;
            call.answer(&()).await;
        }
        other => panic!("nobody told the mock about {other}"),
    }
    if call.what == "Device1.CancelPairing" {
        call.answer(&()).await;
    }
}

async fn power(mock: &Mock, radio: &str, on: bool, state: &str) {
    mock.set(radio, ADAPTER, "PowerState", state.into()).await;
    mock.set(radio, ADAPTER, "Powered", on.into()).await;
    if !on {
        mock.set(radio, ADAPTER, "Discovering", false.into()).await;
        let devices: Vec<String> = mock.read(|objects| {
            let devices = objects
                .keys()
                .filter(|path| path.starts_with(&format!("{radio}/dev_")));
            devices.cloned().collect()
        });
        for device in devices {
            disconnected(mock, &device).await;
        }
    }
}

#[async_trait::async_trait]
impl World for Real {
    fn bluetooth(&self) -> &dyn Bluetooth {
        &self.bluetooth
    }
    async fn device(&self, device: FakeDevice) {
        self.air
            .lock()
            .unwrap()
            .near
            .insert(device.address.clone(), device.clone());
        if self.mock.get(RADIO, ADAPTER, "Discovering") == Some(true) {
            show(&self.mock, &device).await;
        }
    }
    async fn device_gone(&self, address: &str) {
        self.air.lock().unwrap().near.remove(address);
        disconnected(&self.mock, &at(address)).await;
    }
    fn typed(&self) {
        let outcome = &self.air.lock().unwrap().outcome;
        outcome.send_modify(|(count, typed)| (*count, *typed) = (*count + 1, true));
    }
    async fn block(&self) {
        power(&self.mock, RADIO, false, "off-blocked").await;
    }
    async fn lose_radio(&self) {
        let all: Vec<String> = self
            .mock
            .read(|objects| objects.keys().rev().cloned().collect());
        for path in all {
            self.mock.remove(&path).await;
        }
    }
    fn deny(&self) {
        self.mock.fail(
            "org.freedesktop.DBus.Error.AccessDenied",
            "Rejected send message",
        );
    }
    fn never(&self) {
        self.mock.never();
    }
    fn hold(&self) -> Box<dyn Any + Send> {
        Box::new(self.mock.hold())
    }
    fn calls(&self) -> usize {
        self.mock.calls().len()
    }
    async fn stop(&self) {
        self.mock.stop().await;
        // It remembers paired devices, and nothing else.
        self.air.lock().unwrap().agent = None;
        self.mock.quietly(|objects| {
            objects.retain(|_, object| {
                let paired = object.get(DEVICE).and_then(|device| device.get("Paired"));
                paired.is_none_or(|paired| bool::try_from(paired) == Ok(true))
            });
            if let Some(radio) = objects
                .get_mut(RADIO)
                .and_then(|radio| radio.get_mut(ADAPTER))
            {
                radio.extend(values([("Discovering", false.into())]));
            }
        });
    }
    async fn start(&self) {
        self.mock.start(&self.bus).await;
    }
}

// What only the real adapter has to deal with

#[tokio::test]
async fn only_bluez_may_ask() {
    crate::soon(async {
        let real = Real::new().await;
        let (mut state, address) = found(&real, keyboard(Ask::TypeHere)).await;
        let stranger = async {
            until(&mut state, |s| s.question.is_some()).await;
            let (owner, agent) = real.air.lock().unwrap().agent.clone().unwrap();
            let bus = real.bus.connect().await;
            let device = OwnedObjectPath::try_from(at(KEYS)).unwrap();
            // Otherwise any program could show a code of its own and have the person confirm it.
            let asked = bus
                .call_method(
                    Some(owner.as_str()),
                    agent.as_str(),
                    Some(AGENT),
                    "RequestConfirmation",
                    &(&device, 7u32),
                )
                .await;
            assert!(asked.is_err());
            assert_eq!(state.borrow().question.as_ref().unwrap().ask, Ask::TypeHere);
            let service = bus
                .call_method(
                    Some(owner.as_str()),
                    agent.as_str(),
                    Some(AGENT),
                    "AuthorizeService",
                    &(&device, "uuid"),
                )
                .await;
            assert!(service.is_err());
            let _ = bus
                .call_method(
                    Some(owner.as_str()),
                    agent.as_str(),
                    Some(AGENT),
                    "Cancel",
                    &(),
                )
                .await;
            assert!(state.borrow().question.is_some());
            real.bluetooth
                .answer(Answer::Code("0042".into()))
                .await
                .unwrap();
        };
        let (result, ()) = tokio::join!(real.bluetooth.pair(&address), stranger);
        result.unwrap();
        // Afterwards there is no agent any more.
        assert_eq!(real.air.lock().unwrap().agent, None);
    })
    .await;
}

#[tokio::test]
async fn a_paired_device_is_trusted() {
    crate::soon(async {
        let real = Real::new().await;
        let (_, address) = found(&real, buds()).await;
        real.bluetooth.pair(&address).await.unwrap();
        assert_eq!(real.mock.get(&at(BUDS), DEVICE, "Trusted"), Some(true));
    })
    .await;
}

/// A radio on a stick, beside the one inside.
#[tokio::test]
async fn off_means_every_radio() {
    crate::soon(async {
        let real = Real::new().await;
        let stick = "/org/bluez/hci1";
        let radio = values([("Powered", true.into()), ("PowerState", "on".into())]);
        real.mock.add(stick, [(ADAPTER, radio)]).await;
        // What comes after the radio on the bus is known, so the radio is, too.
        let (state, _) = found(&real, buds()).await;
        real.bluetooth.set_on(false).await.unwrap();
        assert_eq!(state.borrow().radio, Radio::Off);
        for radio in [RADIO, stick] {
            assert_eq!(real.mock.get(radio, ADAPTER, "Powered"), Some(false));
        }
        real.bluetooth.set_on(true).await.unwrap();
        assert_eq!(state.borrow().radio, Radio::On);
        assert_eq!(real.mock.get(stick, ADAPTER, "Powered"), Some(false));
    })
    .await;
}

/// With a radio in the bus, and the kernel's switch number 0, which every ThinkPad has beside the one of the radio.
async fn with_switches(on: bool) -> (Kernel, Real, TempDir) {
    let folder = tempfile::tempdir().unwrap();
    let kernel = Kernel::new(folder.path()).unwrap();
    kernel.add(For::Bluetooth, Some(on));
    // Wi-Fi is somebody else's business.
    let wifi = kernel.add(For::Wifi, Some(false));
    kernel.block(wifi, true);
    let mut real = Real::new().await;
    let bus = real.bus.connect().await;
    let (events, wishes) = (kernel.events(), kernel.wishes());
    real.bluetooth = BlueZ::with_switches(&bus, PATIENCE, &events, &wishes).await;
    (kernel, real, folder)
}

/// Waits until somebody has turned all switches for Bluetooth.
async fn turned(kernel: &Kernel, on: bool) {
    let mut switches = kernel.switches();
    let all = switches.wait_for(|all| {
        let mut all = all.values().filter(|(sort, _)| *sort == For::Bluetooth);
        all.all(|(_, switch)| switch.soft != on)
    });
    all.await.unwrap();
}

/// What is remembered for the next start is the kernel's switch, so that is what has to be turned.
#[tokio::test]
async fn turns_the_switch_of_the_kernel() {
    crate::soon(async {
        let (kernel, real, _folder) = with_switches(true).await;
        kernel.add(For::Bluetooth, None);
        let state = real.bluetooth.state();
        assert_eq!(state.borrow().radio, Radio::On);
        let off = async {
            turned(&kernel, false).await;
            power(&real.mock, RADIO, false, "off-blocked").await;
        };
        let (done, ()) = tokio::join!(real.bluetooth.set_on(false), off);
        done.unwrap();
        // Not blocked: a program did it, so a program can turn it on.
        assert_eq!(state.borrow().radio, Radio::Off);
        let on = async {
            turned(&kernel, true).await;
            power(&real.mock, RADIO, true, "on").await;
        };
        let (done, ()) = tokio::join!(real.bluetooth.set_on(true), on);
        done.unwrap();
        assert_eq!(state.borrow().radio, Radio::On);
        let calls = real.mock.calls();
        assert!(!calls.contains(&"Set Powered".into()), "{calls:?}");
    })
    .await;
}

/// A ThinkPad unplugs the radio, and BlueZ doesn't even start if it was unplugged from the beginning.
#[tokio::test]
async fn turns_on_a_radio_that_is_unplugged_while_it_is_off() {
    crate::soon(async {
        let (kernel, real, _folder) = with_switches(false).await;
        let mut state = real.bluetooth.state();
        real.lose_radio().await;
        until(&mut state, |s| s.radio == Radio::Off).await;
        real.stop().await;
        let refused = real.bluetooth.look().await.unwrap_err();
        assert_eq!(refused, Error::Refused("Bluetooth is off.".into()));
        assert!(state.borrow().available);
        let on = async {
            turned(&kernel, true).await;
            let radio = values([("Powered", true.into()), ("PowerState", "on".into())]);
            real.start().await;
            real.mock.add(RADIO, [(ADAPTER, radio)]).await;
            kernel.add(For::Bluetooth, None)
        };
        let (done, radio) = tokio::join!(real.bluetooth.set_on(true), on);
        done.unwrap();
        assert_eq!(state.borrow().radio, Radio::On);
        // Without any switch there is no Bluetooth. A stick that was pulled out, for example.
        real.lose_radio().await;
        kernel.remove(0);
        kernel.remove(radio);
        until(&mut state, |s| s.radio == Radio::Missing).await;
    })
    .await;
}

/// `bluetoothctl` turns off only the radio. And a switch on the outside of a computer is stronger than Doma.
#[tokio::test]
async fn knows_who_turned_it_off() {
    crate::soon(async {
        let (kernel, real, _folder) = with_switches(true).await;
        let mut state = real.bluetooth.state();
        power(&real.mock, RADIO, false, "off").await;
        until(&mut state, |s| s.radio == Radio::Off).await;
        real.bluetooth.set_on(true).await.unwrap();
        assert_eq!(state.borrow().radio, Radio::On);
        kernel.block(0, true);
        power(&real.mock, RADIO, false, "off-blocked").await;
        until(&mut state, |s| s.radio == Radio::Blocked).await;
        real.bluetooth.set_on(true).await.unwrap_err();
    })
    .await;
}

#[tokio::test]
async fn stops_looking_when_nobody_uses_it_any_more() {
    crate::soon(async {
        let real = Real::new().await;
        real.bluetooth.look().await.unwrap();
        let Real {
            bus: _bus,
            mock,
            bluetooth,
            ..
        } = real;
        drop(bluetooth);
        when(|| {
            mock.calls()
                .iter()
                .any(|call| call == "Adapter1.StopDiscovery")
        })
        .await;
    })
    .await;
}

#[tokio::test]
async fn odd_devices_do_no_harm() {
    crate::soon(async {
        let real = Real::new().await;
        let mut state = real.bluetooth.state();
        real.mock
            .add("/org/bluez/hci0/dev_none", [(DEVICE, Values::new())])
            .await;
        let odd = values([
            ("Address", "11:11:11:11:11:11".into()),
            ("Adapter", path(RADIO)),
            ("Alias", "Evil\n\u{202e}name".into()),
            ("Paired", "yes".into()),
        ]);
        real.mock
            .add(
                "/org/bluez/hci0/dev_odd",
                [
                    (DEVICE, odd),
                    (BATTERY, values([("Percentage", 250u8.into())])),
                ],
            )
            .await;
        let now = until(&mut state, |s| !s.devices.is_empty()).await;
        assert_eq!(now.devices.len(), 1);
        let device = &now.devices[0];
        assert_eq!(
            (device.name.as_str(), device.paired, device.battery),
            ("Evil\u{fffd}\u{fffd}name", false, Some(100))
        );
    })
    .await;
}
