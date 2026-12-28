//! Wi-Fi and wired networks.
//!
//! [`NetworkManager`] is the real thing, [`FakeNetwork`] the one for tests and virtual screens.

mod fake;
mod manager;

pub use fake::FakeNetwork;
pub use manager::NetworkManager;

use crate::Result;
use crate::text::shown;
use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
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
    /// in reach, the strongest first, and then the others in the order of their names.
    ///
    /// The order is calm: it follows [`WifiNetwork::waves`], and of two that have as many, the one that was found first stays
    /// first. While somebody may be about to click in the list, it still has to be [held still](hold_still).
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
    /// This computer knows that it doesn't tell its name. Others only find it if they know that, too.
    pub hidden: bool,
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
    /// The identity and password of a saved PEAP connection, only when it can be restored without losing settings.
    async fn account(&self, id: &str) -> Result<(String, String)>;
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

/// What the signs of a network show, in words: `Strong, secured`. Without waves it isn't in reach.
pub fn signal_words(waves: Option<u8>, secured: bool) -> String {
    let strength = match waves {
        None => "Out of range",
        Some(0) => "Very weak",
        Some(1) => "Weak",
        Some(2) => "Good",
        Some(3..) => "Strong",
    };
    let security = if secured { "secured" } else { "open" };
    format!("{strength}, {security}")
}

/// Which networks were found first, so that those that are equally strong never change places.
#[derive(Debug, Default)]
struct Found {
    /// Those in reach, by ID: how many were found before.
    places: HashMap<String, u64>,
    count: u64,
}

impl Found {
    /// Puts networks into the order that [`Wifi::networks`] promises. `since` has a number for each one in reach, which is lower
    /// for those that are there for longer. So a program that starts later comes to the same order.
    fn sort(&mut self, networks: &mut [WifiNetwork], since: &HashMap<String, u64>) {
        let near = networks.iter().filter(|network| network.waves.is_some());
        let near: HashSet<&String> = near.map(|network| &network.id).collect();
        self.places.retain(|id, _| near.contains(id));
        let mut new: Vec<(u64, &String)> = near
            .into_iter()
            .filter(|id| !self.places.contains_key(*id))
            .map(|id| (since.get(id).copied().unwrap_or(u64::MAX), id))
            .collect();
        new.sort_unstable();
        for (_, id) in new {
            self.places.insert(id.clone(), self.count);
            self.count += 1;
        }
        networks.sort_by_cached_key(|network| {
            (
                match network.link {
                    Link::On => 0,
                    Link::Connecting => 1,
                    Link::Off => 2,
                },
                Reverse(network.waves),
                self.places.get(&network.id).copied(),
                network.name.to_lowercase(),
                network.id.clone(),
            )
        });
    }
}

/// A list while somebody may be about to click in it: what they see stays where it is, whatever the best order is by now. What
/// isn't there any more keeps its place as well, after `gone` has said so on it. Returns this, and then what is new, in the
/// order of `now`. It belongs wherever it moves nothing.
pub fn hold_still<T: Clone, K: PartialEq + ?Sized>(
    shown: &[T],
    now: &[T],
    id: impl Fn(&T) -> &K,
    gone: impl Fn(&mut T),
) -> (Vec<T>, Vec<T>) {
    let find = |list: &[T], wanted: &T| list.iter().find(|one| id(one) == id(wanted)).cloned();
    let still = shown.iter().map(|old| {
        find(now, old).unwrap_or_else(|| {
            let mut old = old.clone();
            gone(&mut old);
            old
        })
    });
    let new = now.iter().filter(|one| find(shown, one).is_none());
    (still.collect(), new.cloned().collect())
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

    fn network(id: &str, waves: Option<u8>) -> WifiNetwork {
        WifiNetwork {
            id: id.into(),
            name: id.into(),
            waves,
            security: Security::Open,
            saved: false,
            hidden: false,
            link: Link::Off,
            details: None,
        }
    }

    fn ids(networks: &[WifiNetwork]) -> Vec<String> {
        networks.iter().map(|network| network.id.clone()).collect()
    }

    /// The order of networks with these IDs and waves, which were found in this order. The one in use is still connecting.
    fn sorted(places: &mut Found, found: &[(&str, u8)], used: &str) -> Vec<String> {
        let since = (0..).zip(found).map(|(at, (id, _))| ((*id).to_owned(), at));
        let networks = found.iter().map(|(id, waves)| network(id, Some(*waves)));
        let mut networks: Vec<_> = networks.collect();
        for network in networks.iter_mut().filter(|network| network.id == used) {
            network.link = Link::Connecting;
        }
        places.sort(&mut networks, &since.collect());
        ids(&networks)
    }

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
        let network = |id: &str| network(id, None);
        assert_eq!(network(&all[0]).exact_name(), Some("Home"));
        assert_eq!(network(&all[3]).exact_name(), None);
        for (i, a) in all.iter().enumerate() {
            assert!(all[i + 1..].iter().all(|b| a != b));
        }
    }

    #[test]
    fn the_one_in_use_comes_first_and_then_the_strongest() {
        let found = [("weak", 0), ("a", 3), ("used", 0), ("best", 3), ("b", 1)];
        let mut places = Found::default();
        assert_eq!(
            sorted(&mut places, &found, "used"),
            ["used", "a", "best", "b", "weak"]
        );
        // Once it isn't in use, it is one of the others.
        assert_eq!(
            sorted(&mut places, &found, ""),
            ["a", "best", "b", "weak", "used"]
        );
        // A network that is known and out of reach is behind all others, whatever it is called.
        let mut networks = [
            network("Aunt", None),
            network("aBC", None),
            network("weak", Some(0)),
        ];
        places.sort(&mut networks, &HashMap::new());
        assert_eq!(ids(&networks), ["weak", "aBC", "Aunt"]);
    }

    #[test]
    fn a_new_network_is_the_last_one_of_its_step() {
        let mut places = Found::default();
        sorted(&mut places, &[("m", 3), ("n", 1)], "");
        let found = [("m", 3), ("n", 1), ("a", 3)];
        assert_eq!(sorted(&mut places, &found, ""), ["m", "a", "n"]);
        // A program that starts only now comes to the same order.
        assert_eq!(sorted(&mut Found::default(), &found, ""), ["m", "a", "n"]);
    }

    #[test]
    fn the_order_hardly_moves_while_the_strength_goes_up_and_down() {
        let mut places = Found::default();
        let mut shown = [None; 6];
        let mut orders = Vec::new();
        // The strength of all of them wavers by 6 percent all the time, for some right at the border between two steps.
        for round in 0..200_u64 {
            let waver = |seed: u64| (round * 5 + seed * 3) % 7;
            let strengths = [62, 40, 70, 51, 45, 20].map(|least| least + waver(least));
            for (shown, strength) in shown.iter_mut().zip(strengths) {
                *shown = Some(waves(strength, *shown));
            }
            let found = ["a", "b", "c", "d", "e", "f"].into_iter().zip(shown);
            let found: Vec<_> = found.map(|(id, waves)| (id, waves.unwrap())).collect();
            orders.push(sorted(&mut places, &found, ""));
        }
        let moves = orders.windows(2).filter(|two| two[0] != two[1]).count();
        assert!(moves <= 3, "it moved {moves} times");
        assert_eq!(orders[199], ["a", "c", "d", "b", "e", "f"]);
    }

    #[test]
    fn a_list_that_is_held_still_moves_nothing() {
        let shown = [("a", 1), ("b", 1), ("c", 1)];
        let now = [("new", 2), ("c", 2), ("a", 2)];
        let (still, new) = hold_still(&shown, &now, |one| one.0, |one| one.1 = 0);
        assert_eq!(still, [("a", 2), ("b", 0), ("c", 2)]);
        assert_eq!(new, [("new", 2)]);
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
