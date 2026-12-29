//! Networks through NetworkManager.

use super::{
    Details as InUse, Found, Link, Network, NetworkState, Online, Security, Through, Wifi,
    WifiNetwork, Wired, check_password, id, shown, waves,
};
use crate::client::{Client, Fault, PATIENCE, shows};
use crate::follow::{Details, Following, Listener, Plan, Source, part};
use crate::mirror::{Mirror, Object, Values};
use crate::{Error, Result};
use futures_util::StreamExt;
use std::collections::{BTreeMap, HashMap};
use std::net::IpAddr;
use std::num::NonZeroUsize;
use std::time::Duration;
use tokio::sync::watch;
use zbus::message::Type;
use zbus::{Connection, MatchRule, MessageStream, ObjectPath, OwnedObjectPath, Variant};

const SERVICE: &str = "org.freedesktop.NetworkManager";
const ROOT: &str = "/org/freedesktop/NetworkManager";

const MANAGER: &str = "org.freedesktop.NetworkManager";
const DEVICE: &str = "org.freedesktop.NetworkManager.Device";
const WIRELESS: &str = "org.freedesktop.NetworkManager.Device.Wireless";
const WIRED: &str = "org.freedesktop.NetworkManager.Device.Wired";
const ACCESS_POINT: &str = "org.freedesktop.NetworkManager.AccessPoint";
const ACTIVE: &str = "org.freedesktop.NetworkManager.Connection.Active";
const SAVED: &str = "org.freedesktop.NetworkManager.Settings.Connection";

const IP4: &str = "org.freedesktop.NetworkManager.IP4Config";
const IP6: &str = "org.freedesktop.NetworkManager.IP6Config";

const WIFI_PART: &str = part!("802-11-wireless");
const SECURITY_PART: &str = part!("802-11-wireless-security");

/// Only the form that join_new writes, including defaults NetworkManager can spell out.
/// Never drop a CA, a server name or another EAP method.
fn account_identity(settings: &HashMap<String, Values>) -> Option<String> {
    let security = settings.get("802-11-wireless-security")?;
    let account = settings.get("802-1x")?;
    let text = |part: &Values, key: &str| match &**part.get(key)? {
        Variant::Str(value) => Some(value.to_string()),
        _ => None,
    };
    let Variant::Array(methods) = &**account.get("eap")? else {
        return None;
    };
    if text(security, "key-mgmt")? != "wpa-eap"
        || !security.iter().all(|(key, value)| match key.as_str() {
            "key-mgmt" => true,
            // Open System at the 802.11 layer. WPA-EAP still authenticates the connection.
            "auth-alg" => {
                matches!(&**value, Variant::Str(algorithm) if algorithm.as_str() == "open")
            }
            "proto" | "pairwise" | "group" => {
                matches!(&**value, Variant::Array(list) if list.is_empty())
            }
            "pmf" | "fils" => matches!(&**value, Variant::I32(0)),
            "wps-method" | "psk-flags" | "wep-key-flags" | "leap-password-flags" => {
                matches!(&**value, Variant::U32(0))
            }
            _ => false,
        })
        || methods.len() != 1
        || !matches!(methods.iter().next(), Some(Variant::Str(method)) if method.as_str() == "peap")
        || text(account, "phase2-auth")? != "mschapv2"
        || !account.iter().all(|(key, value)| match key.as_str() {
            "eap" | "phase2-auth" | "identity" => true,
            "password-flags"
            | "password-raw-flags"
            | "pin-flags"
            | "phase1-auth-flags"
            | "ca-cert-password-flags"
            | "phase2-ca-cert-password-flags" => matches!(&**value, Variant::U32(0)),
            "auth-timeout" => matches!(&**value, Variant::I32(0)),
            "system-ca-certs" | "optional" => matches!(&**value, Variant::Bool(false)),
            "altsubject-matches" | "phase2-altsubject-matches" => {
                matches!(&**value, Variant::Array(list) if list.is_empty())
            }
            _ => false,
        })
    {
        return None;
    }
    text(account, "identity").filter(|user| !user.is_empty())
}

/// `NMDeviceState`
const UNMANAGED: u64 = 10;
const FAILED: u32 = 120;

/// `NM80211ApSecurityFlags`
const PSK: u64 = 0x100;
const ENTERPRISE: u64 = 0x200 | 0x2000;
const SAE: u64 = 0x400;
const OWE: u64 = 0x800 | 0x1000;

/// `NMActiveConnectionState`
const ACTIVATING: u64 = 1;
const ACTIVATED: u64 = 2;
const DEACTIVATED: u64 = 4;

/// Joining takes longer than an answer: NetworkManager itself allows 25 seconds for the password and 45 for an address.
const JOINING: u32 = 9;

/// A scan is over after a few seconds. If NetworkManager doesn't say so, the list is as good as it gets.
const SCANNING: Duration = Duration::from_secs(15);

type Settings<'a> = HashMap<&'a str, HashMap<&'a str, Variant<'a>>>;

/// NetworkManager, on the system bus.
#[derive(Debug)]
pub struct NetworkManager {
    client: Client,
    state: watch::Receiver<NetworkState>,
    following: Following,
}

impl NetworkManager {
    /// Returns once the state is known, or after a few seconds if NetworkManager is slow. The state then follows later.
    pub async fn start(system_bus: &Connection) -> NetworkManager {
        NetworkManager::with_patience(system_bus, PATIENCE).await
    }

    /// As [`start`](NetworkManager::start), with another deadline for answers.
    pub async fn with_patience(system_bus: &Connection, patience: Duration) -> NetworkManager {
        let (tell, state) = watch::channel(NetworkState::default());
        let plan = Plan {
            service: SERVICE,
            source: Source::Tree("/org/freedesktop"),
            interfaces: &[
                MANAGER,
                DEVICE,
                WIRELESS,
                WIRED,
                ACCESS_POINT,
                ACTIVE,
                SAVED,
                IP4,
                IP6,
            ],
            details: Some(Details {
                interface: SAVED,
                method: "GetSettings",
                changed: "Updated",
            }),
        };
        let following = Following::start(
            system_bus,
            plan,
            News {
                tell,
                found: Found::default(),
            },
        );
        following.known(patience).await;
        NetworkManager {
            client: Client {
                connection: system_bus.clone(),
                service: SERVICE,
                name: "NetworkManager",
                what: "The network",
                patience,
            },
            state,
            following,
        }
    }
}

struct News {
    tell: watch::Sender<NetworkState>,
    found: Found,
}

impl Listener for News {
    fn update(&mut self, mirror: Option<&Mirror>) {
        let mut now = match mirror {
            Some(mirror) => read(mirror, &self.tell.borrow(), &mut self.found),
            None => NetworkState::default(),
        };
        self.tell.send_if_modified(|state| {
            steady(state, &mut now);
            let changed = *state != now;
            *state = now;
            changed
        });
    }
}

/// Keeps the speed that is shown unless it has changed by a quarter. The radio adapts it every few seconds.
fn steady(before: &NetworkState, now: &mut NetworkState) {
    for network in now.wifi.iter_mut().flat_map(|wifi| &mut wifi.networks) {
        if let Some(details) = &mut network.details
            && let Some(was) = before
                .network(&network.id)
                .and_then(|before| before.details?.mbits)
            && details.mbits.is_some_and(|is| is.abs_diff(was) < was / 4)
        {
            details.mbits = Some(was);
        }
    }
}

/// The address of a device and how fast its radio is.
fn details(mirror: &Mirror, device: Object<'_>) -> InUse {
    let address = |link, interface| {
        let path = device.link(DEVICE, link)?;
        let Variant::Array(list) = mirror.object(path).value(interface, "AddressData")? else {
            return None;
        };
        let addresses = list.iter().filter_map(|entry| {
            let Variant::Dict(entry) = entry else {
                return None;
            };
            let address: Option<&str> = entry.get(&"address").ok()?;
            address?.parse::<IpAddr>().ok()
        });
        // `fe80::` addresses mean nothing to anybody.
        let mut addresses = addresses.filter(|address| match address {
            IpAddr::V4(_) => true,
            IpAddr::V6(address) => !address.is_unicast_link_local(),
        });
        addresses.next()
    };
    InUse {
        address: address("Ip4Config", IP4).or_else(|| address("Ip6Config", IP6)),
        // It is given in kbit/s, and 0 means unknown.
        mbits: device
            .number(WIRELESS, "Bitrate")
            .and_then(|kbits| u32::try_from(kbits / 1000).ok())
            .filter(|mbits| *mbits > 0),
    }
}

/// How an access point protects itself.
fn protection(point: Object<'_>) -> Security {
    let flags = |name| point.number(ACCESS_POINT, name).unwrap_or(0);
    let keys = flags("WpaFlags") | flags("RsnFlags");
    if keys & (PSK | SAE) != 0 {
        Security::Password
    } else if keys & ENTERPRISE != 0 {
        Security::Login
    } else if keys & OWE == 0 && flags("Flags") & 1 != 0 {
        // WEP, from another century.
        Security::Password
    } else {
        Security::Open
    }
}

/// The name of a saved network and how it is protected. `None` for everything that isn't ordinary Wi-Fi.
fn saved_network(saved: Object<'_>) -> Option<(Vec<u8>, Security)> {
    let ssid = saved.bytes(WIFI_PART, "ssid")?;
    if matches!(saved.text(WIFI_PART, "mode"), Some(mode) if mode != "infrastructure") {
        return None;
    }
    let security = match saved.text(SECURITY_PART, "key-mgmt") {
        None | Some("owe") => Security::Open,
        Some("wpa-eap" | "wpa-eap-suite-b-192" | "ieee8021x") => Security::Login,
        Some(_) => Security::Password,
    };
    Some((ssid, security))
}

/// Devices that NetworkManager is in charge of.
fn devices<'a>(mirror: &'a Mirror, kind: &'static str) -> impl Iterator<Item = Object<'a>> {
    mirror
        .with(kind)
        .filter(|device| device.number(DEVICE, "State").unwrap_or(0) > UNMANAGED)
}

/// The connection that a device has or is making, and its state.
fn active<'a>(mirror: &'a Mirror, device: Object<'a>) -> Option<(Object<'a>, Link)> {
    let active = mirror.object(device.link(DEVICE, "ActiveConnection")?);
    let link = match active.number(ACTIVE, "State")? {
        ACTIVATING => Link::Connecting,
        ACTIVATED => Link::On,
        _ => return None,
    };
    Some((active, link))
}

/// The network that a Wi-Fi device uses.
fn network_in_use(mirror: &Mirror, device: Object<'_>) -> Option<(String, Link)> {
    let (active, link) = active(mirror, device)?;
    let saved = mirror.object(active.link(ACTIVE, "Connection")?);
    let (ssid, security) = saved_network(saved)?;
    Some((id(&ssid, security), link))
}

/// `before` is what was shown until now.
fn read(mirror: &Mirror, before: &NetworkState, found: &mut Found) -> NetworkState {
    let manager = mirror.object(ROOT);
    let online = match (
        manager.number(MANAGER, "State"),
        manager.number(MANAGER, "Connectivity"),
    ) {
        (Some(50..), Some(2)) => Online::SignIn,
        (Some(70), _) => Online::Yes,
        (Some(50 | 60), _) => Online::Local,
        (Some(40), _) => Online::Connecting,
        _ => Online::No,
    };
    let through = match manager.text(MANAGER, "PrimaryConnectionType") {
        None => None,
        Some("802-3-ethernet") => Some(Through::Wired),
        Some("802-11-wireless") => Some(Through::Wifi),
        Some(_) => Some(Through::Other),
    };
    let has_wifi = mirror.with(WIRELESS).next().is_some();
    let mut wired: Vec<Wired> = devices(mirror, WIRED)
        // `NM_DEVICE_TYPE_ETHERNET`. Bridges and the like have this interface, too.
        .filter(|device| device.number(DEVICE, "DeviceType") == Some(1))
        .map(|device| Wired {
            id: device
                .text(DEVICE, "Interface")
                .unwrap_or_default()
                .to_owned(),
            cable: device.flag(WIRED, "Carrier"),
            link: active(mirror, device).map_or(Link::Off, |(_, link)| link),
        })
        .collect();
    wired.sort_by(|a, b| a.id.cmp(&b.id));
    NetworkState {
        available: true,
        online,
        through,
        wifi: has_wifi.then(|| Wifi {
            on: manager.flag(MANAGER, "WirelessEnabled"),
            blocked: !manager.flag(MANAGER, "WirelessHardwareEnabled"),
            networks: networks(mirror, before, found),
        }),
        wired,
    }
}

fn networks(mirror: &Mirror, before: &NetworkState, found: &mut Found) -> Vec<WifiNetwork> {
    let mut networks: BTreeMap<String, WifiNetwork> = BTreeMap::new();
    // Of the best access point of each network, in percent.
    let mut strengths: BTreeMap<String, u64> = BTreeMap::new();
    let mut since: HashMap<String, u64> = HashMap::new();
    let mut add = |ssid: &[u8], security: Security, strength: Option<u64>, saved: Option<bool>| {
        // An access point can keep its name to itself. There is nothing to show then.
        if ssid.iter().all(|byte| *byte == 0) {
            return None;
        }
        let id = id(ssid, security);
        if let Some(strength) = strength {
            let best = strengths.entry(id.clone()).or_default();
            *best = strength.max(*best);
        }
        let network = networks.entry(id.clone()).or_insert_with(|| WifiNetwork {
            id,
            name: shown(ssid),
            waves: None,
            security,
            saved: false,
            hidden: false,
            link: Link::Off,
            details: None,
        });
        if let Some(hidden) = saved {
            network.saved = true;
            network.hidden |= hidden;
        }
        Some(network.id.clone())
    };
    for point in mirror.with(ACCESS_POINT) {
        if let Some(ssid) = point.bytes(ACCESS_POINT, "Ssid") {
            let strength = point.number(ACCESS_POINT, "Strength").unwrap_or(0);
            let id = add(&ssid, protection(point), Some(strength), None);
            // NetworkManager numbers them in the order in which it finds them. The oldest one counts.
            let number = point.path.rsplit('/').next();
            if let (Some(id), Some(Ok(number))) = (id, number.map(str::parse)) {
                let since = since.entry(id).or_insert(number);
                *since = number.min(*since);
            }
        }
    }
    for saved in mirror.with(SAVED) {
        if let Some((ssid, security)) = saved_network(saved) {
            let hidden = saved.flag(WIFI_PART, "hidden");
            add(&ssid, security, None, Some(hidden));
        }
    }
    for device in devices(mirror, WIRELESS) {
        if let Some((id, link)) = network_in_use(mirror, device)
            && let Some(network) = networks.get_mut(&id)
        {
            network.link = link;
            network.details = (link == Link::On).then(|| details(mirror, device));
            // A network can have several access points, and another one may be closer than the one in use.
            if let Some(point) = device.link(WIRELESS, "ActiveAccessPoint")
                && let Some(strength) = mirror.object(point).number(ACCESS_POINT, "Strength")
            {
                strengths.insert(id, strength);
            }
        }
    }
    for (id, strength) in strengths {
        let shown = before.network(&id).and_then(|network| network.waves);
        if let Some(network) = networks.get_mut(&id) {
            network.waves = Some(waves(strength, shown));
        }
    }
    let mut networks: Vec<WifiNetwork> = networks.into_values().collect();
    found.sort(&mut networks, &since);
    networks
}

/// Everything that joining a network needs from the bus.
#[derive(Debug, Default, PartialEq, Eq)]
struct Target {
    device: String,
    /// The strongest access point in reach.
    point: Option<String>,
    ssid: Vec<u8>,
    /// How to protect a new connection. `None` for no protection.
    keys: Option<&'static str>,
    any_length: bool,
    security: Option<Security>,
    saved: Option<String>,
    link: Link,
}

fn wifi_device(mirror: &Mirror) -> Option<String> {
    devices(mirror, WIRELESS)
        .next()
        .map(|device| device.path.to_owned())
}

fn target(mirror: &Mirror, wanted: &str) -> Option<Target> {
    let mut target = Target {
        device: wifi_device(mirror)?,
        ..Target::default()
    };
    let points = mirror.object(&target.device);
    let point = mirror
        .with(ACCESS_POINT)
        .filter(|point| {
            let ssid = point.bytes(ACCESS_POINT, "Ssid").unwrap_or_default();
            id(&ssid, protection(*point)) == wanted
        })
        // Best one that this device receives itself, if there are several devices.
        .max_by_key(|point| {
            let own = match points.value(WIRELESS, "AccessPoints") {
                Some(Variant::Array(own)) => own.iter().any(
                    |own| matches!(own, Variant::ObjectPath(path) if path.as_str() == point.path),
                ),
                _ => false,
            };
            (own, point.number(ACCESS_POINT, "Strength"))
        });
    if let Some(point) = point {
        target.point = Some(point.path.to_owned());
        target.ssid = point.bytes(ACCESS_POINT, "Ssid").unwrap_or_default();
        let flags = |name| point.number(ACCESS_POINT, name).unwrap_or(0);
        let keys = flags("WpaFlags") | flags("RsnFlags");
        target.keys = match protection(point) {
            Security::Open if keys & OWE != 0 => Some("owe"),
            Security::Open => None,
            Security::Password if keys & PSK != 0 => Some("wpa-psk"),
            Security::Password if keys & SAE != 0 => Some("sae"),
            Security::Password => Some("none"),
            Security::Login => Some("wpa-eap"),
        };
        target.any_length = keys & PSK == 0;
        target.security = Some(protection(point));
    }
    let saved = mirror.with(SAVED).find_map(|saved| {
        let (ssid, security) = saved_network(saved)?;
        (id(&ssid, security) == wanted).then_some((saved, ssid, security))
    });
    if let Some((saved, ssid, security)) = saved {
        target.saved = Some(saved.path.to_owned());
        target.ssid = ssid;
        target.any_length = saved.text(SECURITY_PART, "key-mgmt") != Some("wpa-psk");
        target.security = Some(security);
    }
    for device in devices(mirror, WIRELESS) {
        if let Some((id, link)) = network_in_use(mirror, device)
            && id == wanted
        {
            target.device = device.path.to_owned();
            target.link = link;
        }
    }
    (target.point.is_some() || target.saved.is_some()).then_some(target)
}

/// The part of a connection that holds the password.
fn secrets<'a>(keys: &'a str, password: Option<&'a str>) -> HashMap<&'a str, Variant<'a>> {
    let mut part = HashMap::from([("key-mgmt", Variant::from(keys))]);
    if let Some(password) = password {
        // 0: NetworkManager stores it itself, where only root can read it.
        match keys {
            "none" => {
                part.insert("wep-key0", password.into());
                part.insert("wep-key-flags", 0u32.into());
            }
            _ => {
                part.insert("psk", password.into());
                part.insert("psk-flags", 0u32.into());
            }
        }
    }
    part
}

/// What `NMDeviceStateReason` means for whoever wanted to join a network.
fn why_not(reason: Option<u32>, name: &str) -> Error {
    match reason {
        Some(7) => Error::WrongPassword(format!("The password for {name} is wrong.")),
        Some(53) => Error::NotFound(format!("{name} isn't in reach any more.")),
        Some(8..=11) => Error::Failed(format!(
            "{name} ended the connection. Move closer to it, or check the password."
        )),
        Some(5 | 6 | 15..=17) => Error::Failed(format!(
            "{name} gave this computer no address. Try again, or restart the router."
        )),
        Some(36) => Error::NotFound("The Wi-Fi device is gone.".into()),
        Some(39 | 60) => Error::Failed(format!("Joining {name} was stopped.")),
        Some(reason) => Error::Failed(format!(
            "Doma can't join {name}. NetworkManager gives reason {reason}."
        )),
        None => Error::Failed(format!("Doma can't join {name}. Try again.")),
    }
}

impl NetworkManager {
    async fn shows(&self, what: impl Fn(&NetworkState) -> bool) {
        shows(&self.state, self.client.patience, |state| {
            what(state) || !state.available
        })
        .await;
    }

    fn no_wifi(&self) -> Error {
        match self.state.borrow().available {
            true => Error::NotFound("This computer has no Wi-Fi.".into()),
            false => self.client.missing(),
        }
    }

    fn unknown(&self, id: &str) -> Error {
        if self.state.borrow().wifi.is_none() {
            return self.no_wifi();
        }
        let name = id.split_once(':').map_or(id, |(_, name)| name);
        Error::NotFound(format!("{} isn't in reach.", shown(name.as_bytes())))
    }

    /// Signals about the progress of connections and devices.
    async fn progress(&self) -> Result<MessageStream> {
        let rule = || -> zbus::Result<_> {
            MatchRule::builder()
                .msg_type(Type::Signal)
                .sender(SERVICE)
                .path_namespace(ROOT)
                .member("StateChanged")
                .build()
        };
        let explain = |e: zbus::Error| self.client.explain(e.into(), "follow the connection");
        MessageStream::for_match_rule(
            rule().map_err(explain)?,
            &self.client.connection,
            NonZeroUsize::new(256),
        )
        .await
        .map_err(explain)
    }

    /// Waits until a connection works or has failed.
    async fn settled(
        &self,
        progress: &mut MessageStream,
        device: &str,
        active: &str,
        name: &str,
    ) -> Result<()> {
        let mut state = self.state.clone();
        let mut reason = None;
        let gone = state.wait_for(|state| !state.available);
        tokio::pin!(gone);
        let work = async {
            loop {
                let message = tokio::select! {
                    message = progress.next() => message,
                    _ = &mut gone => None,
                };
                let Some(Ok(message)) = message else {
                    return Err(self.client.missing());
                };
                let header = message.header();
                let path = header.path().map(|path| path.as_str());
                match header.interface().map(|interface| interface.as_str()) {
                    Some(DEVICE) if path == Some(device) => {
                        if let Ok((FAILED, _, why)) =
                            message.body().deserialize::<(u32, u32, u32)>()
                        {
                            reason = Some(why);
                        }
                    }
                    Some(ACTIVE) if path == Some(active) => {
                        match message.body().deserialize::<(u32, u32)>() {
                            Ok((state, _)) if u64::from(state) == ACTIVATED => return Ok(()),
                            Ok((state, why)) if u64::from(state) == DEACTIVATED => {
                                // `NO_SECRETS`, if the device didn't say it
                                let password = (why == 9).then_some(7);
                                return Err(why_not(reason.or(password), name));
                            }
                            _ => {}
                        }
                    }
                    _ => {}
                }
            }
        };
        let limit = self.client.patience * JOINING;
        match tokio::time::timeout(limit, work).await {
            Ok(result) => result,
            Err(_) => Err(Error::Timeout(format!(
                "Joining {name} takes unusually long. It may still work."
            ))),
        }
    }

    /// Adds a connection and uses it. Takes it away again if that fails.
    async fn join_new(
        &self,
        target: &Target,
        password: Option<&str>,
        account: Option<(&str, &str)>,
        hidden: bool,
        name: &str,
    ) -> Result<()> {
        let mut wifi = HashMap::from([
            ("ssid", Variant::from(target.ssid.clone())),
            ("mode", "infrastructure".into()),
        ]);
        if hidden {
            wifi.insert("hidden", true.into());
        }
        let connection = HashMap::from([
            ("id", Variant::from(name)),
            ("type", "802-11-wireless".into()),
        ]);
        let mut settings: Settings<'_> =
            HashMap::from([("connection", connection), ("802-11-wireless", wifi)]);
        if let Some(keys) = target.keys {
            settings.insert("802-11-wireless-security", secrets(keys, password));
        }
        if let Some((user, password)) = account {
            let account = HashMap::from([
                ("eap", Variant::from(vec!["peap"])),
                ("phase2-auth", "mschapv2".into()),
                ("identity", user.into()),
                ("password", password.into()),
                ("password-flags", 0u32.into()),
            ]);
            settings.insert("802-1x", account);
        }
        let doing = format!("join {name}");
        let mut progress = self.progress().await?;
        let options: HashMap<&str, Variant<'_>> = HashMap::new();
        let (added, active, _): (OwnedObjectPath, OwnedObjectPath, Values) = self
            .client
            .ask(
                ROOT,
                MANAGER,
                "AddAndActivateConnection2",
                &(
                    settings,
                    path(&target.device)?,
                    path(target.point.as_deref().unwrap_or("/"))?,
                    options,
                ),
                &doing,
            )
            .await?;
        let result = self
            .settled(&mut progress, &target.device, active.as_str(), name)
            .await;
        if !matches!(
            result,
            Ok(()) | Err(Error::Timeout(_) | Error::Unavailable(_))
        ) && let Err(e) = self
            .client
            .call::<_, ()>(added.as_str(), SAVED, "Delete", &())
            .await
        {
            tracing::warn!("a network that doesn't work is still known: {}", e.text);
        }
        result
    }

    async fn join_saved(
        &self,
        target: &Target,
        saved: &str,
        password: Option<&str>,
        name: &str,
    ) -> Result<()> {
        let doing = format!("join {name}");
        if let Some(password) = password {
            let mut settings: HashMap<String, Values> = self
                .client
                .ask(saved, SAVED, "GetSettings", &(), &doing)
                .await?;
            let part = settings
                .entry("802-11-wireless-security".into())
                .or_default();
            let keys = match part.get("key-mgmt").map(|value| &**value) {
                Some(Variant::Str(keys)) => keys.to_string(),
                _ => target.keys.unwrap_or("wpa-psk").to_owned(),
            };
            for (name, value) in secrets(&keys, Some(password)) {
                let value = value
                    .try_into_owned()
                    .map_err(|e| self.client.explain(e.into(), &doing))?;
                part.insert(name.to_owned(), value);
            }
            let options: HashMap<&str, Variant<'_>> = HashMap::new();
            // 1: to the disk
            let _: Values = self
                .client
                .ask(saved, SAVED, "Update2", &(settings, 1u32, options), &doing)
                .await?;
        }
        let mut progress = self.progress().await?;
        let active: OwnedObjectPath = self
            .client
            .ask(
                ROOT,
                MANAGER,
                "ActivateConnection",
                &(
                    path(saved)?,
                    path(&target.device)?,
                    path(target.point.as_deref().unwrap_or("/"))?,
                ),
                &doing,
            )
            .await?;
        self.settled(&mut progress, &target.device, active.as_str(), name)
            .await
    }

    /// The saved connections of a network. There can be several.
    fn saved(&self, wanted: &str) -> Vec<String> {
        let mirror = self.following.mirror();
        mirror
            .with(SAVED)
            .filter(|saved| {
                saved_network(*saved).is_some_and(|(ssid, security)| id(&ssid, security) == wanted)
            })
            .map(|saved| saved.path.to_owned())
            .collect()
    }

    fn wired(&self, wanted: &str) -> Option<String> {
        let mirror = self.following.mirror();
        devices(&mirror, WIRED)
            .find(|device| device.text(DEVICE, "Interface") == Some(wanted))
            .map(|device| device.path.to_owned())
    }
}

fn path(path: &str) -> Result<ObjectPath<'_>> {
    ObjectPath::try_from(path).map_err(|e| Error::Failed(format!("{path} isn't an object: {e}.")))
}

#[async_trait::async_trait]
impl Network for NetworkManager {
    async fn account(&self, id: &str) -> Result<(String, String)> {
        // Never pick another identity just because two connections have the same SSID.
        let saved = self.saved(id);
        let [path] = saved.as_slice() else {
            return Err(Error::Refused(
                "Doma needs one saved sign-in for this network.".into(),
            ));
        };
        let doing = "read the sign-in of this network";
        let settings: HashMap<String, Values> = self
            .client
            .ask(path, SAVED, "GetSettings", &(), doing)
            .await?;
        let user = account_identity(&settings).ok_or_else(|| {
            Error::Refused(
                "Doma can't include this sign-in without losing some of its settings.".into(),
            )
        })?;
        let mut secrets: HashMap<String, Values> = self
            .client
            .ask(path, SAVED, "GetSecrets", &"802-1x", doing)
            .await?;
        let password = secrets
            .get_mut("802-1x")
            .and_then(|part| part.remove("password"))
            .and_then(|value| String::try_from(value).ok())
            .filter(|text| !text.is_empty())
            .ok_or_else(|| Error::Refused("No password is saved for this network.".into()))?;
        Ok((user, password))
    }

    fn state(&self) -> watch::Receiver<NetworkState> {
        self.state.clone()
    }

    async fn set_wifi(&self, on: bool) -> Result<()> {
        let wifi = self.state.borrow().wifi.clone();
        let Some(wifi) = wifi else {
            return Err(self.no_wifi());
        };
        if on && wifi.blocked {
            return Err(blocked());
        }
        let doing = match on {
            true => "turn Wi-Fi on",
            false => "turn Wi-Fi off",
        };
        self.client
            .set(ROOT, MANAGER, "WirelessEnabled", on.into())
            .await
            .map_err(|fault| self.client.explain(fault, doing))?;
        self.shows(|state| state.wifi.as_ref().is_none_or(|wifi| wifi.on == on))
            .await;
        Ok(())
    }

    async fn scan(&self) -> Result<()> {
        let device = wifi_device(&self.following.mirror()).ok_or_else(|| self.no_wifi())?;
        let doing = "look for networks";
        let explain = |e: zbus::Error| self.client.explain(e.into(), doing);
        let rule = MatchRule::builder()
            .msg_type(Type::Signal)
            .sender(SERVICE)
            .path(device.as_str())
            .member("PropertiesChanged")
            .add_arg(WIRELESS)
            .build();
        let mut changes = MessageStream::for_match_rule(
            rule.map_err(explain)?,
            &self.client.connection,
            NonZeroUsize::new(256),
        )
        .await
        .map_err(explain)?;
        let options: HashMap<&str, Variant<'_>> = HashMap::new();
        match self
            .client
            .call::<_, ()>(&device, WIRELESS, "RequestScan", &(options,))
            .await
        {
            Ok(()) => {}
            // One is going on or was just now, so the list is new enough.
            Err(fault) if fault.kind() == "NotAllowed" => return Ok(()),
            Err(fault) => return Err(self.client.explain(fault, doing)),
        }
        let done = async {
            while let Some(Ok(message)) = changes.next().await {
                type Changes = (String, Values, Vec<String>);
                if let Ok((_, changed, _)) = message.body().deserialize::<Changes>()
                    && changed.contains_key("LastScan")
                {
                    break;
                }
            }
        };
        let _ = tokio::time::timeout(SCANNING, done).await;
        Ok(())
    }

    async fn join(&self, id: &str, password: Option<&str>) -> Result<()> {
        let target = target(&self.following.mirror(), id).ok_or_else(|| self.unknown(id))?;
        let name = shown(&target.ssid);
        let password = match (target.security, password) {
            (Some(Security::Password), Some(password)) => {
                check_password(password, target.any_length)?;
                Some(password)
            }
            // One password isn't enough there, and would take the place of what works.
            (Some(Security::Login), Some(_)) => return Err(login(&name)),
            _ => None,
        };
        if let Some(saved) = &target.saved {
            if target.link == Link::On && password.is_none() {
                return Ok(());
            }
            self.join_saved(&target, saved, password, &name).await?;
        } else {
            match target.security {
                Some(Security::Login) => return Err(login(&name)),
                Some(Security::Password) if password.is_none() => {
                    return Err(needs_password(&name));
                }
                _ => {}
            }
            self.join_new(&target, password, None, false, &name).await?;
        }
        self.shows(|state| state.link(id) == Link::On).await;
        Ok(())
    }

    async fn join_account(&self, id: &str, user: &str, password: &str) -> Result<()> {
        let target = target(&self.following.mirror(), id).ok_or_else(|| self.unknown(id))?;
        let name = shown(&target.ssid);
        check_account(&name, target.security, user, password)?;
        // The old account would stay beside the new one, and nobody could say which one is used.
        for saved in self.saved(id) {
            let doing = format!("join {name}");
            let _: () = self
                .client
                .ask(&saved, SAVED, "Delete", &(), &doing)
                .await?;
        }
        self.join_new(&target, None, Some((user, password)), false, &name)
            .await?;
        self.shows(|state| state.link(id) == Link::On).await;
        Ok(())
    }

    async fn join_hidden(&self, name: &str, password: Option<&str>) -> Result<()> {
        check_name(name)?;
        if let Some(password) = password {
            check_password(password, false)?;
        }
        let target = Target {
            device: wifi_device(&self.following.mirror()).ok_or_else(|| self.no_wifi())?,
            ssid: name.as_bytes().to_vec(),
            keys: password.map(|_| "wpa-psk"),
            ..Target::default()
        };
        self.join_new(&target, password, None, true, &shown(name.as_bytes()))
            .await?;
        let security = match password {
            Some(_) => Security::Password,
            None => Security::Open,
        };
        let id = id(name.as_bytes(), security);
        self.shows(|state| state.link(&id) == Link::On).await;
        Ok(())
    }

    async fn connect_wired(&self, id: &str) -> Result<()> {
        let device = self.wired(id).ok_or_else(|| self.no_socket(id))?;
        let doing = format!("connect {id}");
        let mut progress = self.progress().await?;
        let active: OwnedObjectPath = self
            .client
            .ask(
                ROOT,
                MANAGER,
                "ActivateConnection",
                &(path("/")?, path(&device)?, path("/")?),
                &doing,
            )
            .await?;
        self.settled(&mut progress, &device, active.as_str(), id)
            .await?;
        self.shows(|state| state.link(id) == Link::On).await;
        Ok(())
    }

    async fn disconnect(&self, id: &str) -> Result<()> {
        let device = {
            let mirror = self.following.mirror();
            devices(&mirror, WIRELESS)
                .find(|device| network_in_use(&mirror, *device).is_some_and(|(used, _)| used == id))
                .map(|device| device.path.to_owned())
        };
        let Some(device) = device.or_else(|| self.wired(id)) else {
            // Not connected is what was asked for.
            let state = self.state.borrow();
            return match state.available {
                false => Err(self.client.missing()),
                _ if state.network(id).is_some() => Ok(()),
                _ => Err(Error::NotFound(format!("There is no network called {id}."))),
            };
        };
        match self
            .client
            .call::<_, ()>(&device, DEVICE, "Disconnect", &())
            .await
        {
            Err(fault) if fault.kind() != "NotActive" => {
                return Err(self.client.explain(fault, "disconnect"));
            }
            _ => self.shows(|state| state.link(id) == Link::Off).await,
        }
        Ok(())
    }

    async fn forget(&self, id: &str) -> Result<()> {
        let saved = self.saved(id);
        if saved.is_empty() && !self.state.borrow().available {
            return Err(self.client.missing());
        }
        for saved in saved {
            self.client
                .ask::<_, ()>(&saved, SAVED, "Delete", &(), "forget this network")
                .await?;
        }
        self.shows(|state| state.network(id).is_none_or(|network| !network.saved))
            .await;
        Ok(())
    }

    async fn password(&self, id: &str) -> Result<Option<String>> {
        let Some(saved) = self.saved(id).into_iter().next() else {
            return match self.state.borrow().available {
                true => Err(Error::NotFound(
                    "This computer doesn't know this network.".into(),
                )),
                false => Err(self.client.missing()),
            };
        };
        let secrets: std::result::Result<HashMap<String, Values>, Fault> = self
            .client
            .call(&saved, SAVED, "GetSecrets", &"802-11-wireless-security")
            .await;
        let mut secrets = match secrets {
            Ok(secrets) => secrets,
            // It has no such part, because it is open.
            Err(fault) if fault.kind() == "SettingNotFound" => return Ok(None),
            Err(fault) => {
                return Err(self
                    .client
                    .explain(fault, "read the password of this network"));
            }
        };
        let mut part = secrets
            .remove("802-11-wireless-security")
            .unwrap_or_default();
        let password = part.remove("psk").or_else(|| part.remove("wep-key0"));
        Ok(password.and_then(|password| String::try_from(password).ok()))
    }
}

impl NetworkManager {
    fn no_socket(&self, id: &str) -> Error {
        match self.state.borrow().available {
            true => Error::NotFound(format!("This computer has no network socket called {id}.")),
            false => self.client.missing(),
        }
    }
}

pub(super) fn blocked() -> Error {
    Error::Refused("Wi-Fi is turned off with a key or switch on this computer.".into())
}

pub(super) fn needs_password(name: &str) -> Error {
    Error::WrongPassword(format!("{name} needs a password."))
}

pub(super) fn login(name: &str) -> Error {
    Error::Refused(format!("{name} wants your user name as well."))
}

/// Refuses an account that can't work, before anybody waits for it.
pub(super) fn check_account(
    name: &str,
    security: Option<Security>,
    user: &str,
    password: &str,
) -> Result<()> {
    if security != Some(Security::Login) {
        return Err(Error::Refused(format!("{name} has no user names.")));
    }
    match user.is_empty() || password.is_empty() {
        true => Err(Error::WrongPassword(format!(
            "{name} needs your user name and your password."
        ))),
        false => Ok(()),
    }
}

pub(super) fn check_name(name: &str) -> Result<()> {
    match name.len() {
        1..=32 => Ok(()),
        _ => Err(Error::Refused(
            "The name of a network has 1 to 32 characters.".into(),
        )),
    }
}

#[cfg(test)]
#[test]
fn a_sign_in_never_loses_server_verification() {
    use crate::mirror::values;
    let mut settings = HashMap::from([
        (
            "802-11-wireless-security".into(),
            values([("key-mgmt", "wpa-eap".into())]),
        ),
        (
            "802-1x".into(),
            values([
                ("identity", "ada".into()),
                ("eap", vec!["peap"].into()),
                ("phase2-auth", "mschapv2".into()),
            ]),
        ),
    ]);
    assert_eq!(account_identity(&settings).as_deref(), Some("ada"));
    let security = "802-11-wireless-security";
    settings
        .get_mut(security)
        .unwrap()
        .extend(values([("auth-alg", "open".into())]));
    assert_eq!(account_identity(&settings).as_deref(), Some("ada"));
    for (key, value) in [
        ("auth-alg", "leap".into()),
        ("auth-alg", 0u32.into()),
        ("pmf", 3i32.into()),
        ("proto", vec!["rsn"].into()),
        ("unknown-setting", 0u32.into()),
    ] {
        settings
            .get_mut(security)
            .unwrap()
            .extend(values([(key, value)]));
        assert_eq!(account_identity(&settings), None);
        settings.get_mut(security).unwrap().remove(key);
    }
    for (key, value) in [
        ("system-ca-certs", true.into()),
        ("phase1-auth-flags", 1u32.into()),
        ("password-flags", 1u32.into()),
        ("altsubject-matches", vec!["DNS:example.org"].into()),
    ] {
        settings
            .get_mut("802-1x")
            .unwrap()
            .extend(values([(key, value)]));
        assert_eq!(account_identity(&settings), None);
        settings.get_mut("802-1x").unwrap().remove(key);
    }
    for key in [
        "ca-cert",
        "domain-suffix-match",
        "system-ca-certs",
        "anonymous-identity",
        "client-cert",
    ] {
        let extra = values([(key, "verification".into())]);
        settings.get_mut("802-1x").unwrap().extend(extra);
        assert_eq!(account_identity(&settings), None);
        settings.get_mut("802-1x").unwrap().remove(key);
    }
}
