use crate::bus::Bus;
use crate::mock::{Call, Mock, Values, path, paths, values};
use crate::{PATIENCE, SHORT, contract, until, when};
use doma_platform::Error;
use doma_platform::network::{
    FakeNetwork, Link, Network, NetworkManager, NetworkState, Online, Security, Through,
};
use std::any::Any;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use zbus::{OwnedObjectPath, OwnedVariant, Variant};

/// Everything around the adapter that a test can change.
#[async_trait::async_trait]
trait World: Sync {
    fn network(&self) -> &dyn Network;
    async fn router(&self, name: &str, security: Security, password: Option<&str>, waves: u8);
    async fn hidden_router(&self, name: &str, password: Option<&str>);
    async fn router_gone(&self, id: &str);
    async fn plug(&self, cable: bool);
    async fn block(&self, blocked: bool);
    async fn lose_wifi(&self);
    fn deny(&self);
    fn never(&self);
    fn hold(&self) -> Box<dyn Any + Send>;
    fn calls(&self) -> usize;
    async fn stop(&self);
    async fn start(&self);
}

contract!(
    lists_the_strongest_networks_first,
    joins_an_open_network,
    ignores_a_password_where_none_is_needed,
    asks_for_a_password_until_it_is_right,
    refuses_a_password_that_no_network_can_have,
    replaces_a_password_that_became_wrong,
    forgets_a_network,
    knows_the_password_of_a_network_out_of_reach,
    joins_a_network_that_hides_its_name,
    joins_a_network_with_personal_logins,
    follows_the_cable,
    turns_wifi_off_and_on,
    says_when_a_switch_has_turned_wifi_off,
    a_refusal_changes_nothing,
    a_late_answer_blocks_nothing_else,
    gives_up_on_an_answer_that_never_comes,
    says_when_the_network_goes_away_while_joining,
    survives_the_loss_of_the_wifi_device,
    survives_the_end_of_the_service,
    does_not_wake_anybody_for_nothing,
    scans,
);

async fn lists_the_strongest_networks_first(world: &dyn World) {
    let mut state = world.network().state();
    world.router("zebra", Security::Open, None, 3).await;
    world
        .router("Home", Security::Password, Some("correct horse"), 1)
        .await;
    world.router("Campus", Security::Login, None, 0).await;
    world.router("Home", Security::Open, None, 3).await;
    let now = until(&mut state, |s| {
        s.wifi.as_ref().is_some_and(|w| w.networks.len() == 4)
    })
    .await;
    let list: Vec<_> = now
        .wifi
        .as_ref()
        .unwrap()
        .networks
        .iter()
        .map(|n| (n.name.as_str(), n.waves, n.security, n.saved))
        .collect();
    assert_eq!(
        list,
        [
            ("zebra", Some(3), Security::Open, false),
            ("Home", Some(3), Security::Open, false),
            ("Home", Some(1), Security::Password, false),
            ("Campus", Some(0), Security::Login, false),
        ]
    );
    assert_eq!(
        (now.available, now.online, now.through),
        (true, Online::No, None)
    );
    world.router_gone("open:zebra").await;
    until(&mut state, |s| s.network("open:zebra").is_none()).await;
}

async fn ignores_a_password_where_none_is_needed(world: &dyn World) {
    let network = world.network();
    let mut state = network.state();
    world.router("Cafe", Security::Open, None, 2).await;
    until(&mut state, |s| s.network("open:Cafe").is_some()).await;
    // For a new network and for one that is known already.
    for _ in 0..2 {
        network.join("open:Cafe", Some("x")).await.unwrap();
        network.disconnect("open:Cafe").await.unwrap();
    }
    let now = state.borrow().clone();
    assert_eq!(now.wifi.unwrap().networks.len(), 1);
    assert_eq!(network.password("open:Cafe").await, Ok(None));
}

async fn joins_an_open_network(world: &dyn World) {
    let mut state = world.network().state();
    world.router("Aaa", Security::Open, None, 3).await;
    world.router("Cafe", Security::Open, None, 0).await;
    until(&mut state, |s| s.network("open:Cafe").is_some()).await;
    world.network().join("open:Cafe", None).await.unwrap();
    // The state is never behind an answer.
    assert_eq!(state.borrow().link("open:Cafe"), Link::On);
    let now = until(&mut state, |s| {
        s.link("open:Cafe") == Link::On && s.online == Online::Yes
    })
    .await;
    assert_eq!(now.through, Some(Through::Wifi));
    let first = &now.wifi.unwrap().networks[0];
    assert_eq!((first.name.as_str(), first.saved), ("Cafe", true));
    let details = first.details.unwrap();
    assert_eq!(details.address, Some([192, 168, 1, 24].into()));
    assert_eq!(details.mbits, Some(866));
    assert_eq!(world.network().password("open:Cafe").await, Ok(None));

    world.network().disconnect("open:Cafe").await.unwrap();
    let now = state.borrow().clone();
    assert_eq!(now.link("open:Cafe"), Link::Off);
    assert_eq!(now.network("open:Cafe").unwrap().details, None);
    assert!(now.network("open:Cafe").unwrap().saved);
    until(&mut state, |s| s.online == Online::No).await;
}

async fn asks_for_a_password_until_it_is_right(world: &dyn World) {
    let (network, id) = (world.network(), "password:Home");
    let mut state = network.state();
    world
        .router("Home", Security::Password, Some("correct horse"), 2)
        .await;
    until(&mut state, |s| s.network(id).is_some()).await;

    let missing = network.join(id, None).await;
    assert!(
        matches!(missing, Err(Error::WrongPassword(_))),
        "{missing:?}"
    );
    let wrong = network.join(id, Some("wrong horse")).await;
    assert_eq!(
        wrong,
        Err(Error::WrongPassword(
            "The password for Home is wrong.".into()
        ))
    );
    // It isn't remembered, or this computer would try it again and again.
    let now = until(&mut state, |s| {
        s.network(id)
            .is_some_and(|n| !n.saved && n.link == Link::Off)
    })
    .await;
    assert_eq!(now.online, Online::No);

    network.join(id, Some("correct horse")).await.unwrap();
    until(&mut state, |s| {
        s.network(id).is_some_and(|n| n.saved && n.link == Link::On)
    })
    .await;
    assert_eq!(network.password(id).await, Ok(Some("correct horse".into())));

    // From now on, it needs none.
    network.disconnect(id).await.unwrap();
    until(&mut state, |s| s.link(id) == Link::Off).await;
    network.join(id, None).await.unwrap();
    until(&mut state, |s| s.link(id) == Link::On).await;
}

async fn refuses_a_password_that_no_network_can_have(world: &dyn World) {
    let id = "password:Home";
    let mut state = world.network().state();
    world
        .router("Home", Security::Password, Some("correct horse"), 2)
        .await;
    until(&mut state, |s| s.network(id).is_some()).await;
    let short = world.network().join(id, Some("short")).await;
    assert!(matches!(short, Err(Error::WrongPassword(_))), "{short:?}");
    let empty = world.network().join_hidden("Secret", Some("")).await;
    assert!(matches!(empty, Err(Error::WrongPassword(_))), "{empty:?}");
    let nameless = world.network().join_hidden("", None).await;
    assert!(matches!(nameless, Err(Error::Refused(_))), "{nameless:?}");
    assert_eq!(world.calls(), 0);
}

async fn replaces_a_password_that_became_wrong(world: &dyn World) {
    let (network, id) = (world.network(), "password:Home");
    let mut state = network.state();
    world
        .router("Home", Security::Password, Some("correct horse"), 2)
        .await;
    until(&mut state, |s| s.network(id).is_some()).await;
    network.join(id, Some("correct horse")).await.unwrap();
    network.disconnect(id).await.unwrap();
    until(&mut state, |s| {
        s.network(id)
            .is_some_and(|n| n.saved && n.link == Link::Off)
    })
    .await;

    // Somebody changes it on the router.
    world
        .router("Home", Security::Password, Some("battery staple"), 2)
        .await;
    let old = network.join(id, None).await;
    assert!(matches!(old, Err(Error::WrongPassword(_))), "{old:?}");
    until(&mut state, |s| {
        s.network(id)
            .is_some_and(|n| n.saved && n.link == Link::Off)
    })
    .await;
    network.join(id, Some("battery staple")).await.unwrap();
    until(&mut state, |s| s.link(id) == Link::On).await;
    assert_eq!(
        network.password(id).await,
        Ok(Some("battery staple".into()))
    );
}

async fn forgets_a_network(world: &dyn World) {
    let (network, id) = (world.network(), "password:Home");
    let mut state = network.state();
    world
        .router("Home", Security::Password, Some("correct horse"), 2)
        .await;
    until(&mut state, |s| s.network(id).is_some()).await;
    network.join(id, Some("correct horse")).await.unwrap();
    until(&mut state, |s| s.network(id).is_some_and(|n| n.saved)).await;

    // It is still in the list when it is out of reach, so that it can be forgotten from anywhere.
    world.router_gone(id).await;
    until(&mut state, |s| {
        s.network(id)
            .is_some_and(|n| n.waves.is_none() && n.link == Link::Off)
    })
    .await;
    network.forget(id).await.unwrap();
    until(&mut state, |s| s.network(id).is_none()).await;
    let password = network.password(id).await;
    assert!(matches!(password, Err(Error::NotFound(_))), "{password:?}");
    let join = network.join(id, None).await;
    assert_eq!(join, Err(Error::NotFound("Home isn't in reach.".into())));
    // Nothing is left to forget, which is what was asked for.
    assert_eq!(network.forget(id).await, Ok(()));
}

async fn knows_the_password_of_a_network_out_of_reach(world: &dyn World) {
    let (network, id) = (world.network(), "password:Home");
    let mut state = network.state();
    world
        .router("Home", Security::Password, Some("correct horse"), 2)
        .await;
    until(&mut state, |s| s.network(id).is_some()).await;
    network.join(id, Some("correct horse")).await.unwrap();
    world.router_gone(id).await;
    until(&mut state, |s| {
        s.network(id).is_some_and(|n| n.waves.is_none() && n.saved)
    })
    .await;
    let password = network.password(id).await.unwrap();
    assert_eq!(password.as_deref(), Some("correct horse"));
}

async fn joins_a_network_that_hides_its_name(world: &dyn World) {
    let network = world.network();
    let mut state = network.state();
    world.hidden_router("Attic", Some("correct horse")).await;
    network
        .join_hidden("Attic", Some("correct horse"))
        .await
        .unwrap();
    until(&mut state, |s| s.link("password:Attic") == Link::On).await;
    let absent = network.join_hidden("Nowhere", None).await;
    assert!(matches!(absent, Err(Error::NotFound(_))), "{absent:?}");
}

async fn joins_a_network_with_personal_logins(world: &dyn World) {
    let mut state = world.network().state();
    world.router("Campus", Security::Login, None, 2).await;
    until(&mut state, |s| s.network("login:Campus").is_some()).await;
    for password in [None, Some("correct horse")] {
        let answer = world.network().join("login:Campus", password).await;
        assert!(matches!(answer, Err(Error::Refused(_))), "{answer:?}");
    }
    let nobody = world.network().join_account("login:Campus", "", "x").await;
    assert!(matches!(nobody, Err(Error::WrongPassword(_))), "{nobody:?}");
    assert_eq!(world.calls(), 0);
    let join = world
        .network()
        .join_account("login:Campus", "ada", "analytical");
    join.await.unwrap();
    until(&mut state, |s| s.link("login:Campus") == Link::On).await;
    assert!(state.borrow().network("login:Campus").unwrap().saved);
    world.router_gone("login:Campus").await;
    assert_eq!(
        world.network().account("login:Campus").await.unwrap(),
        ("ada".into(), "analytical".into())
    );
}

async fn follows_the_cable(world: &dyn World) {
    let network = world.network();
    let mut state = network.state();
    assert_eq!(state.borrow().wired[0].id, "enp1s0");
    world.plug(true).await;
    let now = until(&mut state, |s| {
        s.wired[0].link == Link::On && s.online == Online::Yes
    })
    .await;
    assert_eq!(
        (now.wired[0].cable, now.through),
        (true, Some(Through::Wired))
    );
    network.disconnect("enp1s0").await.unwrap();
    let now = until(&mut state, |s| s.wired[0].link == Link::Off).await;
    assert!(now.wired[0].cable);
    network.connect_wired("enp1s0").await.unwrap();
    until(&mut state, |s| s.wired[0].link == Link::On).await;
    world.plug(false).await;
    until(&mut state, |s| {
        !s.wired[0].cable && s.wired[0].link == Link::Off
    })
    .await;
    let absent = network.connect_wired("enp9s0").await;
    assert!(matches!(absent, Err(Error::NotFound(_))), "{absent:?}");
}

async fn turns_wifi_off_and_on(world: &dyn World) {
    let mut state = world.network().state();
    world.router("Cafe", Security::Open, None, 2).await;
    until(&mut state, |s| s.network("open:Cafe").is_some()).await;
    world.network().set_wifi(false).await.unwrap();
    assert!(!state.borrow().wifi.as_ref().unwrap().on);
    until(&mut state, |s| {
        s.wifi
            .as_ref()
            .is_some_and(|w| !w.on && w.networks.is_empty())
    })
    .await;
    world.network().set_wifi(true).await.unwrap();
    until(&mut state, |s| {
        s.wifi.as_ref().is_some_and(|w| w.on) && s.network("open:Cafe").is_some()
    })
    .await;
}

async fn says_when_a_switch_has_turned_wifi_off(world: &dyn World) {
    let mut state = world.network().state();
    world.block(true).await;
    until(&mut state, |s| {
        s.wifi.as_ref().is_some_and(|w| w.blocked && !w.on)
    })
    .await;
    let answer = world.network().set_wifi(true).await;
    assert!(matches!(answer, Err(Error::Refused(_))), "{answer:?}");
    assert_eq!(world.calls(), 0);
}

async fn a_refusal_changes_nothing(world: &dyn World) {
    let network = world.network();
    let mut state = network.state();
    world.router("Cafe", Security::Open, None, 2).await;
    let before = until(&mut state, |s| s.network("open:Cafe").is_some()).await;
    world.deny();
    let answer = network.join("open:Cafe", None).await;
    assert!(matches!(answer, Err(Error::Denied(_))), "{answer:?}");
    world.deny();
    let answer = network.set_wifi(false).await;
    assert!(matches!(answer, Err(Error::Denied(_))), "{answer:?}");
    assert_eq!(*state.borrow(), before);
    // The next one works again.
    network.join("open:Cafe", None).await.unwrap();
}

async fn a_late_answer_blocks_nothing_else(world: &dyn World) {
    let network = world.network();
    let mut state = network.state();
    world.router("Cafe", Security::Open, None, 2).await;
    until(&mut state, |s| s.network("open:Cafe").is_some()).await;
    let gate = world.hold();
    let join = network.join("open:Cafe", None);
    tokio::pin!(join);
    let others = async {
        // The state goes on, and so do other requests.
        world.router("Library", Security::Open, None, 1).await;
        until(&mut state, |s| s.network("open:Library").is_some()).await;
        world.plug(true).await;
        until(&mut state, |s| s.wired[0].link == Link::On).await;
        when(|| world.calls() > 0).await;
        network.disconnect("enp1s0").await.unwrap();
        until(&mut state, |s| s.wired[0].link == Link::Off).await;
    };
    tokio::select! {
        biased;
        answer = &mut join => panic!("it didn't wait: {answer:?}"),
        () = others => {}
    }
    drop(gate);
    join.await.unwrap();
    let now = until(&mut state, |s| s.link("open:Cafe") == Link::On).await;
    assert!(now.network("open:Library").is_some());
}

async fn gives_up_on_an_answer_that_never_comes(world: &dyn World) {
    world.never();
    let answer = world.network().set_wifi(false).await;
    assert!(matches!(answer, Err(Error::Timeout(_))), "{answer:?}");
    assert!(world.network().state().borrow().wifi.as_ref().unwrap().on);
}

async fn says_when_the_network_goes_away_while_joining(world: &dyn World) {
    let network = world.network();
    let mut state = network.state();
    world.router("Bus", Security::Open, None, 0).await;
    until(&mut state, |s| s.network("open:Bus").is_some()).await;
    let gate = world.hold();
    let gone = async {
        when(|| world.calls() > 0).await;
        world.router_gone("open:Bus").await;
        drop(gate);
    };
    let (answer, ()) = tokio::join!(network.join("open:Bus", None), gone);
    assert_eq!(
        answer,
        Err(Error::NotFound("Bus isn't in reach any more.".into()))
    );
    until(&mut state, |s| {
        s.network("open:Bus").is_none() && s.online == Online::No
    })
    .await;
}

async fn survives_the_loss_of_the_wifi_device(world: &dyn World) {
    let network = world.network();
    let mut state = network.state();
    world.router("Cafe", Security::Open, None, 2).await;
    until(&mut state, |s| s.network("open:Cafe").is_some()).await;
    network.join("open:Cafe", None).await.unwrap();
    world.lose_wifi().await;
    let now = until(&mut state, |s| s.wifi.is_none() && s.online == Online::No).await;
    assert!(now.available && now.through.is_none());
    for answer in [
        network.scan().await,
        network.set_wifi(true).await,
        network.join("open:Cafe", None).await,
        network.join_hidden("Cafe", None).await,
    ] {
        assert_eq!(
            answer,
            Err(Error::NotFound("This computer has no Wi-Fi.".into()))
        );
    }
}

async fn survives_the_end_of_the_service(world: &dyn World) {
    let network = world.network();
    let mut state = network.state();
    world.router("Cafe", Security::Open, None, 2).await;
    until(&mut state, |s| s.network("open:Cafe").is_some()).await;
    world.stop().await;
    let now = until(&mut state, |s| !s.available).await;
    assert_eq!(now, NetworkState::default());
    for answer in [
        network.scan().await,
        network.set_wifi(false).await,
        network.join("open:Cafe", None).await,
        network.disconnect("open:Cafe").await,
        network.forget("open:Cafe").await,
        network.connect_wired("enp1s0").await,
        network.password("open:Cafe").await.map(drop),
    ] {
        assert!(matches!(answer, Err(Error::Unavailable(_))), "{answer:?}");
    }
    world.start().await;
    until(&mut state, |s| s.network("open:Cafe").is_some()).await;
    network.join("open:Cafe", None).await.unwrap();
}

async fn does_not_wake_anybody_for_nothing(world: &dyn World) {
    let mut state = world.network().state();
    world.router("Cafe", Security::Open, None, 2).await;
    until(&mut state, |s| s.network("open:Cafe").is_some()).await;
    // The same number of waves, whatever the exact strength is now.
    world.router("Cafe", Security::Open, None, 2).await;
    world.router("Library", Security::Open, None, 2).await;
    tokio::time::timeout(crate::DEADLINE, state.changed())
        .await
        .unwrap()
        .unwrap();
    assert!(state.borrow_and_update().network("open:Library").is_some());
}

async fn scans(world: &dyn World) {
    world.network().scan().await.unwrap();
    assert_eq!(world.calls(), 1);
}

// The fake

struct Fake(FakeNetwork);

impl Fake {
    async fn new() -> Fake {
        Fake(FakeNetwork::new().patience(PATIENCE))
    }
}

#[async_trait::async_trait]
impl World for Fake {
    fn network(&self) -> &dyn Network {
        &self.0
    }
    async fn router(&self, name: &str, security: Security, password: Option<&str>, waves: u8) {
        self.0.router(name, security, password, waves);
    }
    async fn hidden_router(&self, name: &str, password: Option<&str>) {
        self.0.hidden_router(name, password);
    }
    async fn router_gone(&self, id: &str) {
        self.0.router_gone(id);
    }
    async fn plug(&self, cable: bool) {
        self.0.plug("enp1s0", cable);
    }
    async fn block(&self, blocked: bool) {
        self.0.block_wifi(blocked);
    }
    async fn lose_wifi(&self) {
        self.0.lose_wifi();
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

// NetworkManager's stand-in. What it does follows the documentation of its D-Bus interface.

const ROOT: &str = "/org/freedesktop/NetworkManager";
const NM: &str = "org.freedesktop.NetworkManager";
const DEVICE: &str = "org.freedesktop.NetworkManager.Device";
const WIRELESS: &str = "org.freedesktop.NetworkManager.Device.Wireless";
const WIRED: &str = "org.freedesktop.NetworkManager.Device.Wired";
const POINT: &str = "org.freedesktop.NetworkManager.AccessPoint";
const ACTIVE: &str = "org.freedesktop.NetworkManager.Connection.Active";
const SAVED: &str = "org.freedesktop.NetworkManager.Settings.Connection";
const SOCKET: &str = "/org/freedesktop/NetworkManager/Devices/1";
const RADIO: &str = "/org/freedesktop/NetworkManager/Devices/2";
const CABLE: &str = "/org/freedesktop/NetworkManager/Settings/1";
const IP: &str = "/org/freedesktop/NetworkManager/IP4Config/1";
const IP4: &str = "org.freedesktop.NetworkManager.IP4Config";
const SECRETS: &str = "802-11-wireless-security";

type Settings = HashMap<String, Values>;

#[derive(Default)]
struct Air {
    /// Routers by ID: the path of the access point, SSID, password, and whether it tells its name.
    routers: HashMap<String, (String, Vec<u8>, Option<String>, bool)>,
    saved: HashMap<String, Settings>,
    count: u32,
}

struct Real {
    bus: Bus,
    mock: Mock,
    air: Arc<Mutex<Air>>,
    network: NetworkManager,
    /// The name on the bus of the connection that the adapter uses.
    name: String,
}

fn copy(settings: &Settings) -> Settings {
    let copy = |values: &Values| {
        let values = values.iter();
        values
            .map(|(k, v)| (k.clone(), v.try_clone().unwrap()))
            .collect()
    };
    settings.iter().map(|(k, v)| (k.clone(), copy(v))).collect()
}

fn text(settings: &Settings, part: &str, name: &str) -> Option<String> {
    let value = settings.get(part)?.get(name)?.try_clone().unwrap();
    String::try_from(value).ok()
}

impl Real {
    async fn new() -> Real {
        let bus = Bus::start();
        let air = Arc::new(Mutex::new(Air::default()));
        let mock = Mock::new(NM, Some("/org/freedesktop"), {
            let air = Arc::clone(&air);
            move |call| answer(Arc::clone(&air), call)
        });
        let root = values([
            ("State", 20u32.into()),
            ("Connectivity", 1u32.into()),
            ("WirelessEnabled", true.into()),
            ("WirelessHardwareEnabled", true.into()),
            ("PrimaryConnectionType", "".into()),
        ]);
        mock.add(ROOT, [(NM, root)]).await;
        let device = |name: &str, kind: u32, state: u32| {
            values([
                ("Interface", name.into()),
                ("DeviceType", kind.into()),
                ("State", state.into()),
                ("ActiveConnection", path("/")),
            ])
        };
        let wired = values([("Carrier", false.into()), ("Speed", 1000u32.into())]);
        mock.add(SOCKET, [(DEVICE, device("enp1s0", 1, 20)), (WIRED, wired)])
            .await;
        let wireless = values([
            ("AccessPoints", paths(&[])),
            ("LastScan", 1i64.into()),
            ("Bitrate", 866_700u32.into()),
        ]);
        mock.add(
            RADIO,
            [(DEVICE, device("wlp2s0", 2, 30)), (WIRELESS, wireless)],
        )
        .await;
        // Things that look like something to connect to, but aren't.
        let bridge = values([("Carrier", true.into())]);
        mock.add(
            "/org/freedesktop/NetworkManager/Devices/3",
            [(DEVICE, device("br0", 13, 100)), (WIRED, bridge)],
        )
        .await;
        save(
            &mock,
            &air,
            CABLE,
            HashMap::from([(
                "connection".into(),
                values([("type", "802-3-ethernet".into())]),
            )]),
        )
        .await;
        mock.start(&bus).await;
        let connection = bus.connect().await;
        let network = NetworkManager::with_patience(&connection, PATIENCE).await;
        let name = connection.unique_name().unwrap().to_string();
        Real {
            bus,
            mock,
            air,
            network,
            name,
        }
    }
}

async fn save(mock: &Mock, air: &Mutex<Air>, at: &str, settings: Settings) {
    air.lock().unwrap().saved.insert(at.to_owned(), settings);
    mock.add(at, [(SAVED, values([("Flags", 0u32.into())]))])
        .await;
}

/// Changes the state of a device, with the signal that NetworkManager sends for it.
async fn device(mock: &Mock, at: &str, state: u32, reason: u32) {
    let old: u32 = mock.get(at, DEVICE, "State").unwrap_or(0);
    if mock.has(at) {
        mock.set(at, DEVICE, "State", state.into()).await;
        mock.signal(at, DEVICE, "StateChanged", &(state, old, reason))
            .await;
    }
}

async fn end(mock: &Mock, at: &str, why: (u32, u32)) {
    let active: Option<OwnedObjectPath> = mock.get(at, DEVICE, "ActiveConnection");
    let active = active.filter(|active| active.as_str() != "/");
    if why.0 != 0 {
        device(mock, at, 120, why.0).await;
    }
    if let Some(active) = active {
        mock.set(active.as_str(), ACTIVE, "State", 4u32.into())
            .await;
        mock.signal(active.as_str(), ACTIVE, "StateChanged", &(4u32, why.1))
            .await;
        if mock.has(at) {
            mock.set(at, DEVICE, "ActiveConnection", path("/")).await;
        }
        mock.remove(active.as_str()).await;
    }
    device(mock, at, 30, 0).await;
    mock.set(ROOT, NM, "PrimaryConnectionType", "".into()).await;
    mock.set(ROOT, NM, "State", 20u32.into()).await;
}

/// Goes through the states that a real connection goes through.
async fn activate(mock: Mock, air: Arc<Mutex<Air>>, saved: String, at: String, active: String) {
    let (kind, wanted, offered) = {
        let air = air.lock().unwrap();
        let settings = air.saved.get(&saved).unwrap();
        let ssid = settings
            .get("802-11-wireless")
            .and_then(|part| Vec::<u8>::try_from(part.get("ssid")?.try_clone().unwrap()).ok());
        let kind = text(settings, "connection", "type").unwrap();
        (kind, ssid, text(settings, SECRETS, "psk"))
    };
    device(&mock, &at, 40, 0).await;
    device(&mock, &at, 50, 0).await;
    if let Some(ssid) = wanted {
        let password = {
            let air = air.lock().unwrap();
            let mut routers = air.routers.values();
            routers
                .find(|router| router.1 == ssid && router.2.is_some() == offered.is_some())
                .map(|router| router.2.clone())
        };
        match password {
            None => return end(&mock, &at, (53, 1)).await,
            Some(password) if password != offered => {
                device(&mock, &at, 60, 8).await;
                return end(&mock, &at, (7, 9)).await;
            }
            Some(_) => {}
        }
    } else if mock.get(&at, WIRED, "Carrier") != Some(true) {
        return end(&mock, &at, (40, 3)).await;
    }
    device(&mock, &at, 70, 0).await;
    let address = |text: &str| HashMap::from([("address", Variant::from(text.to_owned()))]);
    let addresses = vec![address("192.168.1.24"), address("192.168.1.25")];
    mock.add(IP, [(IP4, values([("AddressData", addresses.into())]))])
        .await;
    mock.set(&at, DEVICE, "Ip4Config", path(IP)).await;
    device(&mock, &at, 100, 0).await;
    mock.set(&active, ACTIVE, "State", 2u32.into()).await;
    mock.signal(&active, ACTIVE, "StateChanged", &(2u32, 1u32))
        .await;
    mock.set(ROOT, NM, "PrimaryConnectionType", kind.into())
        .await;
    mock.set(ROOT, NM, "Connectivity", 4u32.into()).await;
    mock.set(ROOT, NM, "State", 70u32.into()).await;
}

/// Creates the active connection. The caller answers, and then the rest happens.
async fn begin(mock: &Mock, air: &Mutex<Air>, saved: &str, at: &str) -> String {
    let count = {
        let mut air = air.lock().unwrap();
        air.count += 1;
        air.count
    };
    let active = format!("{ROOT}/ActiveConnection/{count}");
    let shown = values([("Connection", path(saved)), ("State", 1u32.into())]);
    mock.add(&active, [(ACTIVE, shown)]).await;
    mock.set(at, DEVICE, "ActiveConnection", path(&active))
        .await;
    active
}

async fn answer(air: Arc<Mutex<Air>>, call: Call) {
    type Options = Values;
    let mock = call.mock.clone();
    let body = call.message.body();
    let object = |path: &str| OwnedObjectPath::try_from(path).unwrap();
    match call.what.as_str() {
        "AddAndActivateConnection2" => {
            let (settings, at, _, _): (Settings, OwnedObjectPath, OwnedObjectPath, Options) =
                body.deserialize().unwrap();
            let count = {
                let mut air = air.lock().unwrap();
                air.count += 1;
                air.count
            };
            let saved = format!("{ROOT}/Settings/new{count}");
            save(&mock, &air, &saved, settings).await;
            let active = begin(&mock, &air, &saved, at.as_str()).await;
            call.answer(&(object(&saved), object(&active), Values::new()))
                .await;
            activate(mock, air, saved, at.to_string(), active).await;
        }
        "ActivateConnection" => {
            let (saved, at, _): (OwnedObjectPath, OwnedObjectPath, OwnedObjectPath) =
                body.deserialize().unwrap();
            let saved = match saved.as_str() {
                "/" => CABLE.to_owned(),
                saved => saved.to_owned(),
            };
            let active = begin(&mock, &air, &saved, at.as_str()).await;
            call.answer(&object(&active)).await;
            activate(mock, air, saved, at.to_string(), active).await;
        }
        "Device.Disconnect" => {
            end(&mock, &call.path, (0, 2)).await;
            call.answer(&()).await;
        }
        "Settings.Connection.GetSettings" => {
            let settings = air.lock().unwrap().saved.get(&call.path).map(copy);
            let Some(mut settings) = settings else {
                return call
                    .refuse("org.freedesktop.DBus.Error.UnknownMethod", "No such object")
                    .await;
            };
            // Passwords are never part of this.
            if let Some(part) = settings.get_mut(SECRETS) {
                part.remove("psk");
            }
            if let Some(part) = settings.get_mut("802-1x") {
                part.remove("password");
                // A saved connection can spell out defaults omitted when it was added.
                part.extend(values([
                    ("auth-timeout", 0i32.into()),
                    ("phase1-auth-flags", 0u32.into()),
                    ("optional", false.into()),
                    ("system-ca-certs", false.into()),
                    ("altsubject-matches", Vec::<String>::new().into()),
                ]));
                settings.get_mut(SECRETS).unwrap().extend(values([
                    ("auth-alg", "open".into()),
                    ("pmf", 0i32.into()),
                    ("wps-method", 0u32.into()),
                    ("proto", Vec::<String>::new().into()),
                ]));
            }
            call.answer(&settings).await;
        }
        "Settings.Connection.GetSecrets" => {
            let section: String = body.deserialize().unwrap();
            let key = if section == "802-1x" {
                "password"
            } else {
                "psk"
            };
            let secret = {
                let air = air.lock().unwrap();
                text(air.saved.get(&call.path).unwrap(), &section, key)
            };
            match secret {
                Some(value) => {
                    let part = values([(key, value.into())]);
                    call.answer(&HashMap::from([(section, part)])).await;
                }
                None => {
                    call.refuse(
                        "org.freedesktop.NetworkManager.Settings.Connection.SettingNotFound",
                        "No such setting",
                    )
                    .await;
                }
            }
        }
        "Settings.Connection.Update2" => {
            let (settings, flags, _): (Settings, u32, Options) = body.deserialize().unwrap();
            assert_eq!(flags, 1);
            air.lock()
                .unwrap()
                .saved
                .insert(call.path.clone(), settings);
            mock.signal(&call.path, SAVED, "Updated", &()).await;
            call.answer(&Values::new()).await;
        }
        "Settings.Connection.Delete" => {
            air.lock().unwrap().saved.remove(&call.path);
            mock.remove(&call.path).await;
            call.answer(&()).await;
        }
        "Device.Wireless.RequestScan" => {
            call.answer(&()).await;
            mock.set(&call.path, WIRELESS, "LastScan", 2i64.into())
                .await;
        }
        "Set WirelessEnabled" => {
            let on = bool::try_from(call.value()).unwrap();
            mock.set(ROOT, NM, "WirelessEnabled", on.into()).await;
            radio(&mock, &air, on).await;
            call.answer(&()).await;
        }
        other => panic!("nobody told the mock about {other}"),
    }
}

/// The access points come and go with the radio.
async fn radio(mock: &Mock, air: &Mutex<Air>, on: bool) {
    let routers: Vec<_> = {
        let air = air.lock().unwrap();
        air.routers
            .iter()
            .map(|(id, router)| (id.clone(), router.clone()))
            .collect()
    };
    for (id, (at, ssid, _, hidden)) in routers {
        match on {
            true => point(mock, &at, &ssid, &id, hidden, 60).await,
            false => mock.remove(&at).await,
        }
    }
}

async fn point(mock: &Mock, at: &str, ssid: &[u8], id: &str, hidden: bool, strength: u8) {
    let (flags, keys) = match id.split_once(':').unwrap().0 {
        "password" => (1u32, 0x188u32),
        "login" => (1, 0x288),
        _ => (0, 0),
    };
    let ssid = if hidden { Vec::new() } else { ssid.to_vec() };
    let shown = values([
        ("Ssid", ssid.into()),
        ("Strength", strength.into()),
        ("Flags", flags.into()),
        ("WpaFlags", 0u32.into()),
        ("RsnFlags", keys.into()),
    ]);
    mock.add(at, [(POINT, shown)]).await;
    let mut points: Vec<OwnedObjectPath> = mock.get(RADIO, WIRELESS, "AccessPoints").unwrap();
    points.push(OwnedObjectPath::try_from(at).unwrap());
    let points: Vec<&str> = points.iter().map(|point| point.as_str()).collect();
    mock.set(RADIO, WIRELESS, "AccessPoints", paths(&points))
        .await;
}

impl Real {
    async fn put(
        &self,
        name: &str,
        security: Security,
        password: Option<&str>,
        waves: u8,
        hidden: bool,
    ) {
        let kind = match security {
            Security::Open => "open",
            Security::Password => "password",
            Security::Login => "login",
        };
        let id = format!("{kind}:{name}");
        let (at, known) = {
            let mut air = self.air.lock().unwrap();
            air.count += 1;
            let new = format!("{ROOT}/AccessPoint/{}", air.count);
            let old = air.routers.get(&id).map(|router| router.0.clone());
            let at = old.clone().unwrap_or(new);
            let router = (
                at.clone(),
                name.as_bytes().to_vec(),
                password.map(str::to_owned),
                hidden,
            );
            air.routers.insert(id.clone(), router);
            (at, old.is_some())
        };
        // Never exactly at the border between two steps, and never the same twice.
        let strength = [20, 44, 55, 75][usize::from(waves)] + (at.len() % 3) as u8;
        match known {
            true => {
                self.mock
                    .set(&at, POINT, "Strength", (strength + 5).into())
                    .await
            }
            false => point(&self.mock, &at, name.as_bytes(), &id, hidden, strength).await,
        }
    }
}

#[async_trait::async_trait]
impl World for Real {
    fn network(&self) -> &dyn Network {
        &self.network
    }
    async fn router(&self, name: &str, security: Security, password: Option<&str>, waves: u8) {
        self.put(name, security, password, waves, false).await;
    }
    async fn hidden_router(&self, name: &str, password: Option<&str>) {
        let security = match password {
            Some(_) => Security::Password,
            None => Security::Open,
        };
        self.put(name, security, password, 2, true).await;
    }
    async fn router_gone(&self, id: &str) {
        let router = self.air.lock().unwrap().routers.remove(id);
        let (at, ssid, ..) = router.unwrap();
        self.mock.remove(&at).await;
        // The device notices, if it was using it.
        let active: Option<OwnedObjectPath> = self.mock.get(RADIO, DEVICE, "ActiveConnection");
        let used = active.is_some_and(|active| {
            let saved: Option<OwnedObjectPath> =
                self.mock.get(active.as_str(), ACTIVE, "Connection");
            let air = self.air.lock().unwrap();
            let part = saved.and_then(|saved| {
                air.saved
                    .get(saved.as_str())?
                    .get("802-11-wireless")?
                    .get("ssid")?
                    .try_clone()
                    .ok()
            });
            part.and_then(|part| Vec::<u8>::try_from(part).ok()) == Some(ssid)
        });
        if used {
            end(&self.mock, RADIO, (53, 3)).await;
        }
    }
    async fn plug(&self, cable: bool) {
        self.mock.set(SOCKET, WIRED, "Carrier", cable.into()).await;
        match cable {
            true => {
                let active = begin(&self.mock, &self.air, CABLE, SOCKET).await;
                activate(
                    self.mock.clone(),
                    Arc::clone(&self.air),
                    CABLE.into(),
                    SOCKET.into(),
                    active,
                )
                .await;
            }
            false => end(&self.mock, SOCKET, (40, 3)).await,
        }
    }
    async fn block(&self, blocked: bool) {
        self.mock
            .set(ROOT, NM, "WirelessHardwareEnabled", (!blocked).into())
            .await;
        self.mock
            .set(ROOT, NM, "WirelessEnabled", (!blocked).into())
            .await;
    }
    async fn lose_wifi(&self) {
        end(&self.mock, RADIO, (36, 14)).await;
        radio(&self.mock, &self.air, false).await;
        self.mock.remove(RADIO).await;
    }
    fn deny(&self) {
        self.mock.fail(
            "org.freedesktop.NetworkManager.PermissionDenied",
            "Not authorized to control networking.",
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
    }
    async fn start(&self) {
        self.mock.start(&self.bus).await;
    }
}

// What only the real adapter has to deal with

fn signal_strength(strength: u8) -> Variant<'static> {
    strength.into()
}

#[tokio::test]
async fn a_slow_service_shows_up_late() {
    crate::soon(async {
        let real = Real::new().await;
        real.put("Cafe", Security::Open, None, 2, false).await;
        let gate = real.mock.hold_reads();
        let network = NetworkManager::with_patience(&real.bus.connect().await, SHORT).await;
        let mut state = network.state();
        assert_eq!(*state.borrow(), NetworkState::default());
        // What happens in the meantime isn't lost, and isn't undone by the late answer.
        real.put("Library", Security::Open, None, 2, false).await;
        real.router_gone("open:Cafe").await;
        gate.open();
        let now = until(&mut state, |s| s.available).await;
        assert!(now.network("open:Library").is_some());
        assert!(now.network("open:Cafe").is_none());
    })
    .await;
}

#[tokio::test]
async fn a_service_that_starts_later_is_found() {
    crate::soon(async {
        let real = Real::new().await;
        real.mock.stop().await;
        let network =
            NetworkManager::with_patience(&real.bus.connect().await, crate::DEADLINE).await;
        // It is known at once that nobody is there.
        let mut state = network.state();
        assert!(!state.borrow().available);
        real.mock.start(&real.bus).await;
        until(&mut state, |s| s.available && s.wifi.is_some()).await;
    })
    .await;
}

#[tokio::test]
async fn others_cannot_pretend_to_be_the_service() {
    crate::soon(async {
        let real = Real::new().await;
        real.put("Cafe", Security::Open, None, 0, false).await;
        let mut state = real.network.state();
        until(&mut state, |s| s.network("open:Cafe").is_some()).await;
        let at = real.air.lock().unwrap().routers["open:Cafe"].0.clone();
        // Another service, which this program listens to for other reasons, sends the same signal.
        let stranger = real.bus.connect().await;
        let changed = HashMap::from([("Strength", signal_strength(100))]);
        let properties = "org.freedesktop.DBus.Properties";
        let us = &real.name;
        stranger
            .emit_signal(
                Some(us.as_str()),
                at.as_str(),
                properties,
                "PropertiesChanged",
                &(POINT, changed, Vec::<String>::new()),
            )
            .await
            .unwrap();
        real.put("Library", Security::Open, None, 1, false).await;
        let now = until(&mut state, |s| s.network("open:Library").is_some()).await;
        assert_eq!(now.network("open:Cafe").unwrap().waves, Some(0));
    })
    .await;
}

#[tokio::test]
async fn a_network_is_where_its_best_access_point_puts_it() {
    crate::soon(async {
        let real = Real::new().await;
        for name in ["Library", "Museum", "Cafe"] {
            real.put(name, Security::Open, None, 1, false).await;
        }
        let mut state = real.network.state();
        let order = |s: &NetworkState| -> Vec<String> {
            let networks = &s.wifi.as_ref().unwrap().networks;
            networks.iter().map(|n| n.name.clone()).collect()
        };
        // They are equally strong, so the one that was found first is the first.
        let found = ["Library", "Museum", "Cafe"];
        until(&mut state, |s| order(s) == found).await;
        // On the way to the second floor of the museum.
        let upstairs = format!("{ROOT}/AccessPoint/900");
        point(&real.mock, &upstairs, b"Museum", "open:Museum", false, 90).await;
        until(&mut state, |s| order(s) == ["Museum", "Library", "Cafe"]).await;
        real.mock.remove(&upstairs).await;
        until(&mut state, |s| order(s) == found).await;
    })
    .await;
}

#[tokio::test]
async fn the_network_in_use_has_the_strength_of_the_access_point_in_use() {
    crate::soon(async {
        let real = Real::new().await;
        real.put("Cafe", Security::Open, None, 1, false).await;
        let near = format!("{ROOT}/AccessPoint/near");
        point(&real.mock, &near, b"Cafe", "open:Cafe", false, 90).await;
        let mut state = real.network.state();
        let waves = |s: &NetworkState| s.network("open:Cafe").and_then(|n| n.waves);
        // Joining it leads to the best one.
        until(&mut state, |s| waves(s) == Some(3)).await;
        real.network.join("open:Cafe", None).await.unwrap();
        let far = real.air.lock().unwrap().routers["open:Cafe"].0.clone();
        let used = Variant::from(zbus::ObjectPath::try_from(far.as_str()).unwrap());
        real.mock
            .set(RADIO, WIRELESS, "ActiveAccessPoint", used)
            .await;
        until(&mut state, |s| waves(s) == Some(1)).await;
    })
    .await;
}

#[tokio::test]
async fn odd_data_does_no_harm() {
    crate::soon(async {
        let real = Real::new().await;
        let mut state = real.network.state();
        let odd: [(&str, OwnedVariant); 3] = [
            (
                "Ssid",
                Variant::from("text and not bytes")
                    .try_into_owned()
                    .unwrap(),
            ),
            (
                "Strength",
                Variant::from("strong").try_into_owned().unwrap(),
            ),
            ("RsnFlags", Variant::from(-1i32).try_into_owned().unwrap()),
        ];
        let odd = odd.into_iter().map(|(k, v)| (k.to_owned(), v)).collect();
        real.mock
            .add(
                "/org/freedesktop/NetworkManager/AccessPoint/odd",
                [(POINT, odd)],
            )
            .await;
        let empty = "/org/freedesktop/NetworkManager/AccessPoint/empty";
        real.mock.add(empty, [(POINT, Values::new())]).await;
        real.mock
            .signal(
                empty,
                "org.freedesktop.DBus.Properties",
                "PropertiesChanged",
                &("nonsense", 7u32),
            )
            .await;
        real.put("Cafe", Security::Open, None, 1, false).await;
        let now = until(&mut state, |s| s.network("open:Cafe").is_some()).await;
        assert_eq!(now.wifi.unwrap().networks.len(), 1);
    })
    .await;
}

#[tokio::test]
async fn the_speed_only_follows_larger_changes() {
    crate::soon(async {
        let real = Real::new().await;
        real.put("Cafe", Security::Open, None, 2, false).await;
        let mut state = real.network.state();
        until(&mut state, |s| s.network("open:Cafe").is_some()).await;
        real.network.join("open:Cafe", None).await.unwrap();
        let mbits = |s: &NetworkState| s.network("open:Cafe")?.details?.mbits;
        for (kbits, shown) in [
            (780_000u32, 866),
            (300_000, 300),
            (320_000, 300),
            (866_700, 866),
        ] {
            real.mock
                .set(RADIO, WIRELESS, "Bitrate", kbits.into())
                .await;
            // Something that is always shown, sent after it.
            let blocked = !state.borrow().wifi.as_ref().unwrap().blocked;
            real.mock
                .set(ROOT, NM, "WirelessHardwareEnabled", (!blocked).into())
                .await;
            let now = until(&mut state, |s| s.wifi.as_ref().unwrap().blocked == blocked).await;
            assert_eq!(mbits(&now), Some(shown));
        }
    })
    .await;
}

#[tokio::test]
async fn an_adapter_leaves_nothing_behind() {
    crate::soon(async {
        let real = Real::new().await;
        let connection = real.bus.connect().await;
        // The first one starts what the connection itself needs.
        drop(NetworkManager::with_patience(&connection, PATIENCE).await);
        let tasks = || {
            tokio::runtime::Handle::current()
                .metrics()
                .num_alive_tasks()
        };
        let settle = async || {
            // Tasks that were told to end need a moment to do so.
            for _ in 0..50 {
                tokio::task::yield_now().await;
            }
        };
        settle().await;
        let before = tasks();
        for _ in 0..100 {
            let network = NetworkManager::with_patience(&connection, PATIENCE).await;
            assert!(network.state().borrow().available);
            network.scan().await.unwrap();
        }
        let calm = async {
            while tasks() > before {
                tokio::task::yield_now().await;
            }
        };
        tokio::time::timeout(crate::DEADLINE, calm)
            .await
            .expect("tasks are left");
    })
    .await;
}
