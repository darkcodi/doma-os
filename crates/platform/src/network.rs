//! Wi-Fi and wired networks.
//!
//! [`NetworkManager`] is the real thing, [`FakeNetwork`] the one for tests and virtual screens.

mod fake;
mod manager;

pub use fake::FakeNetwork;
pub use manager::NetworkManager;

use crate::Result;
use crate::text::shown;
use std::net::IpAddr;
use tokio::sync::watch;

/// Everything about the network that Doma shows.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct NetworkState {
    /// False while NetworkManager isn't running. Everything else is empty then.
    pub available: bool,
    pub online: Online,
    /// What the traffic goes through.
    pub through: Option<Through>,
    /// `None` if this computer has no Wi-Fi.
    pub wifi: Option<Wifi>,
    /// One for each socket for a cable.
    pub wired: Vec<Wired>,
}

impl NetworkState {
    /// A Wi-Fi network, by its ID.
    pub fn network(&self, id: &str) -> Option<&WifiNetwork> {
        let mut networks = self.wifi.iter().flat_map(|wifi| &wifi.networks);
        networks.find(|network| network.id == id)
    }

    /// Whether this computer uses a Wi-Fi network or a socket, by its ID.
    pub fn link(&self, id: &str) -> Link {
        let wired = self.wired.iter().find(|wired| wired.id == id);
        let link = wired.map(|wired| wired.link);
        link.or_else(|| self.network(id).map(|network| network.link))
            .unwrap_or_default()
    }
}

/// How far the connection reaches.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Online {
    #[default]
    No,
    Connecting,
    /// There is a network, but the internet can't be reached.
    Local,
    /// A web page wants a sign-in first, as in a hotel.
    SignIn,
    Yes,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Through {
    Wired,
    Wifi,
    /// A VPN or a phone, for example.
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Wifi {
    pub on: bool,
    /// A key or switch on the computer turned it off. [`Network::set_wifi`] can't turn it on then.
    pub blocked: bool,
    /// Those in reach and those this computer knows, by [`WifiNetwork::id`] once each. The one in use comes first, then those
    /// in reach, each part in the order of their names.
    pub networks: Vec<WifiNetwork>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WifiNetwork {
    /// Stays the same for as long as the network has its name and its kind of security.
    pub id: String,
    /// What it calls itself. Anybody can choose any name.
    pub name: String,
    /// How well it can be received, 0 to 3: the waves above the dot of its sign. `None` if it isn't in reach. For the network
    /// in use it is about the access point in use, and for all others about their strongest one.
    pub waves: Option<u8>,
    pub security: Security,
    /// This computer can join it without asking for anything.
    pub saved: bool,
    pub link: Link,
    /// Only for the network that is in use.
    pub details: Option<Details>,
}

impl WifiNetwork {
    /// Its name exactly as it is, for the profile. `None` if it isn't text.
    pub fn exact_name(&self) -> Option<&str> {
        let (kind, name) = self.id.split_once(':')?;
        (!kind.ends_with("-bytes")).then_some(name)
    }
}

/// How a connection is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Details {
    /// The address of this computer in the network.
    pub address: Option<IpAddr>,
    /// The speed in Mbit/s. It goes up and down all the time, so this only follows larger changes.
    pub mbits: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Security {
    /// Anybody can join.
    Open,
    Password,
    /// Every person has a name and a password of their own, as at a university. See [`Network::join_account`].
    Login,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Link {
    #[default]
    Off,
    Connecting,
    On,
}

/// A socket for a network cable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wired {
    /// The name of the interface, such as `enp5s0`.
    pub id: String,
    /// There is a cable in it, with something at the other end.
    pub cable: bool,
    pub link: Link,
}

/// What Doma does with networks.
///
/// The state follows by itself, whoever changes something. A request ends when its work is done, and the state shows it then.
/// None of them blocks the others or the state.
#[async_trait::async_trait]
pub trait Network: Send + Sync {
    /// What is known now, and a way to wait for the next change.
    fn state(&self) -> watch::Receiver<NetworkState>;

    async fn set_wifi(&self, on: bool) -> Result<()>;

    /// Looks for networks and returns once the state has them.
    async fn scan(&self) -> Result<()>;

    /// Joins a network from the list and returns once it works. A password is needed for a new one, or to replace one that is
    /// wrong now. [`Error::WrongPassword`](crate::Error::WrongPassword) means: ask for it, then call this again. A new network
    /// that couldn't be joined isn't remembered.
    async fn join(&self, id: &str, password: Option<&str>) -> Result<()>;

    /// Joins a network where every person has an account, the way most of them work: PEAP with MSCHAPv2. Nobody tells this
    /// computer which certificate is the right one, so it can't tell the network from a copy of it.
    async fn join_account(&self, id: &str, user: &str, password: &str) -> Result<()>;

    /// Joins a network that doesn't tell its name.
    async fn join_hidden(&self, name: &str, password: Option<&str>) -> Result<()>;

    /// Connects through a cable, after [`disconnect`](Network::disconnect). Plugging one in needs no request.
    async fn connect_wired(&self, id: &str) -> Result<()>;

    /// Leaves a network, by the ID of a Wi-Fi network or a socket. It stays off until the owner or a restart connects again.
    async fn disconnect(&self, id: &str) -> Result<()>;

    /// Forgets a network and its password.
    async fn forget(&self, id: &str) -> Result<()>;

    /// The stored password of a network, to put it into the owner's repository or to show it. `None` if it has none.
    async fn password(&self, id: &str) -> Result<Option<String>>;
}

/// The ID of a network. Names are any bytes, and a network with a password isn't the same as an open one that borrows its name.
fn id(ssid: &[u8], security: Security) -> String {
    let security = match security {
        Security::Open => "open",
        Security::Password => "password",
        Security::Login => "login",
    };
    match std::str::from_utf8(ssid) {
        Ok(name) => format!("{security}:{name}"),
        Err(_) => {
            let hex: String = ssid.iter().map(|byte| format!("{byte:02x}")).collect();
            format!("{security}-bytes:{hex}")
        }
    }
}

/// From how many percent on there are one, two and three waves. Below that there is only the dot.
///
/// | Waves | Network in use | Other networks | Android |
/// | --- | --- | --- | --- |
/// | 1 | 43%, -77 dBm | 43%, -74 dBm | -77 dBm |
/// | 2 | 54%, -66 dBm | 54%, -68 dBm | -66 dBm |
/// | 3 | 65%, -55 dBm | 65%, -61 dBm | -55 dBm |
///
/// Of the large systems, only Android says in dBm where its steps are (`config_wifiRssiLevelThresholds`). GNOME and KDE count in
/// NetworkManager's percent, which is what Doma gets, too, and NetworkManager has two ways to make it from dBm:
///
/// - For the network in use, every six seconds: `100 - 70 * (-20 - dBm) / 70` between -90 and -20 dBm, so 120 + dBm
///   (`nl80211_xbm_to_percent`).
/// - For every network, after a scan: `100 - 100 * (-40 - dBm) / 60` between -100 and -40 dBm
///   (`nm_wifi_utils_level_to_quality`).
///
/// These percents are Android's steps for the network in use, because its sign is always on screen. Both ways agree at -70 dBm,
/// so for the others the steps are close to that.
const WAVES: [u64; 3] = [43, 54, 65];

/// How many percent a network has to fall below a step to lose its wave. After every scan the network in use gets its percent
/// the other way for a few seconds, and without this its sign would flicker.
const SLACK: u64 = 7;

/// Strength in percent as 0 to 3 waves. `before` is how many there are now. Few steps, so that a small change doesn't redraw
/// anything.
fn waves(strength: u64, before: Option<u8>) -> u8 {
    let shown = |(wave, from): &(u8, u64)| match before {
        Some(before) if before >= *wave => strength + SLACK >= *from,
        _ => strength >= *from,
    };
    (1..).zip(WAVES).take_while(shown).count() as u8
}

/// In the order that [`Wifi::networks`] promises.
fn sort(networks: &mut [WifiNetwork]) {
    networks.sort_by_cached_key(|network| {
        (
            network.link == Link::Off,
            network.waves.is_none(),
            network.name.to_lowercase(),
            network.id.clone(),
        )
    });
}

/// Refuses a password that no network can have, before anybody waits for it. Networks with WPA3 alone take any length.
fn check_password(password: &str, any_length: bool) -> Result<()> {
    let hex = password.len() == 64 && password.bytes().all(|b| b.is_ascii_hexdigit());
    match any_length || hex || (8..=63).contains(&password.len()) {
        true if !password.is_empty() => Ok(()),
        _ => Err(crate::Error::WrongPassword(
            "A Wi-Fi password has 8 to 63 characters.".into(),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_better_signal_has_more_waves() {
        let all = [0, 42, 43, 53, 54, 64, 65, 100].map(|strength| waves(strength, None));
        assert_eq!(all, [0, 0, 1, 1, 2, 2, 3, 3]);
        // A wave that is there stays a little longer.
        assert_eq!([58, 57].map(|strength| waves(strength, Some(3))), [3, 2]);
        assert_eq!([36, 35].map(|strength| waves(strength, Some(1))), [1, 0]);
        assert_eq!(waves(0, Some(3)), 0);
    }

    #[test]
    fn a_scan_does_not_make_the_sign_flicker() {
        // What NetworkManager's two functions make of the same signal.
        let in_use = |dbm: i32| {
            let dbm = dbm.clamp(-90, -20) as f32;
            (100.0 - 70.0 * ((-20.0 - dbm) / 70.0)) as u64
        };
        let scanned = |dbm: i32| {
            let below = f64::from((dbm.clamp(-100, -40) + 40).abs());
            100 - (100.0 * below / 60.0) as u64
        };
        for dbm in -100..=-20 {
            let first = waves(in_use(dbm), None);
            let settled = waves(scanned(dbm), Some(first));
            for strength in [in_use(dbm), scanned(dbm)] {
                assert_eq!(waves(strength, Some(settled)), settled, "at {dbm} dBm");
            }
        }
    }

    #[test]
    fn networks_that_only_look_alike_have_different_ids() {
        let all = [
            id(b"Home", Security::Password),
            id(b"Home", Security::Open),
            id(b"Home", Security::Login),
            id(&[0xff], Security::Open),
            id(&[0xfe], Security::Open),
        ];
        let network = |id: &String| WifiNetwork {
            id: id.clone(),
            name: String::new(),
            waves: None,
            security: Security::Open,
            saved: false,
            link: Link::Off,
            details: None,
        };
        assert_eq!(network(&all[0]).exact_name(), Some("Home"));
        assert_eq!(network(&all[3]).exact_name(), None);
        for (i, a) in all.iter().enumerate() {
            assert!(all[i + 1..].iter().all(|b| a != b));
        }
    }

    #[test]
    fn passwords_that_cannot_be_right_are_refused_at_once() {
        assert!(check_password("1234567", false).is_err());
        assert!(check_password("12345678", false).is_ok());
        assert!(check_password(&"a".repeat(64), false).is_ok());
        assert!(check_password(&"g".repeat(64), false).is_err());
        assert!(check_password("short", true).is_ok());
        assert!(check_password("", true).is_err());
    }
}
