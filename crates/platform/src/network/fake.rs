//! Networks that exist only in memory.

use super::manager::{blocked, check_account, check_name, login, needs_password};
use super::{
    Details, Found, Link, Network, NetworkState, Online, Security, Through, Wifi, WifiNetwork,
    Wired, check_password, id, shown,
};
use crate::fake::{Script, Stage};
use crate::{Error, Result};
use std::collections::{HashMap, HashSet};
use std::net::IpAddr;
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;
use tokio::sync::watch;

/// A computer with Wi-Fi that is on, no networks in reach, and one socket called `enp1s0` without a cable.
#[derive(Debug)]
pub struct FakeNetwork {
    stage: Stage<NetworkState>,
    air: Mutex<Air>,
}

#[derive(Debug, Default)]
struct Air {
    /// Routers in reach, by ID.
    routers: HashMap<String, Router>,
    /// Passwords this computer knows, by ID.
    saved: HashMap<String, Option<String>>,
    users: HashMap<String, String>,
    /// The state from before the service stopped.
    before: Option<NetworkState>,
    /// The IDs of those that don't tell their names.
    hidden: HashSet<String>,
    found: Found,
}

#[derive(Debug, Clone)]
struct Router {
    ssid: Vec<u8>,
    security: Security,
    password: Option<String>,
    waves: u8,
    hidden: bool,
}

impl Default for FakeNetwork {
    fn default() -> FakeNetwork {
        FakeNetwork::new()
    }
}

impl FakeNetwork {
    pub fn new() -> FakeNetwork {
        FakeNetwork {
            stage: Stage::new(NetworkState {
                available: true,
                wifi: Some(Wifi {
                    on: true,
                    ..Wifi::default()
                }),
                wired: vec![Wired {
                    id: "enp1s0".into(),
                    cable: false,
                    link: Link::Off,
                }],
                ..NetworkState::default()
            }),
            air: Mutex::default(),
        }
    }

    /// How long a request waits for an answer that never comes.
    pub fn patience(mut self, patience: Duration) -> FakeNetwork {
        self.stage.patience = patience;
        self
    }

    pub fn script(&self) -> &Script {
        &self.stage.script
    }

    /// A network comes into reach, or can be received better or worse than before.
    pub fn router(&self, name: &str, security: Security, password: Option<&str>, waves: u8) {
        self.put(name, security, password, waves, false);
    }

    /// A network that doesn't tell its name.
    pub fn hidden_router(&self, name: &str, password: Option<&str>) {
        let security = match password {
            Some(_) => Security::Password,
            None => Security::Open,
        };
        self.put(name, security, password, 2, true);
    }

    fn put(&self, name: &str, security: Security, password: Option<&str>, waves: u8, hidden: bool) {
        let router = Router {
            ssid: name.as_bytes().to_vec(),
            security,
            password: password.map(str::to_owned),
            waves: waves.min(3),
            hidden,
        };
        let id = id(name.as_bytes(), security);
        let mut air = self.air();
        if hidden {
            air.hidden.insert(id.clone());
        }
        air.routers.insert(id, router);
        drop(air);
        self.refresh(|_| {});
    }

    /// The router is switched off or too far away.
    pub fn router_gone(&self, id: &str) {
        self.air().routers.remove(id);
        self.refresh(|state| {
            let wifi = state.wifi.get_or_insert_default();
            for network in wifi.networks.iter_mut().filter(|network| network.id == id) {
                network.link = Link::Off;
            }
        });
    }

    /// Somebody uses the key or switch for Wi-Fi.
    pub fn block_wifi(&self, blocked: bool) {
        self.refresh(|state| {
            if let Some(wifi) = &mut state.wifi {
                wifi.blocked = blocked;
                wifi.on = wifi.on && !blocked;
            }
        });
    }

    /// The Wi-Fi device is unplugged.
    pub fn lose_wifi(&self) {
        self.stage.change(|state| {
            state.wifi = None;
            connections(state);
        });
    }

    pub fn plug(&self, socket: &str, cable: bool) {
        self.refresh(|state| {
            for wired in state.wired.iter_mut().filter(|wired| wired.id == socket) {
                wired.cable = cable;
                // Plugging one in connects by itself.
                wired.link = match cable {
                    true => Link::On,
                    false => Link::Off,
                };
            }
        });
    }

    /// The service stops. Every request fails until it starts again.
    pub fn stop(&self) {
        let before = self.stage.state.send_replace(NetworkState::default());
        self.air().before = Some(before);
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

    /// Changes something and works out the rest from it.
    fn refresh(&self, change: impl FnOnce(&mut NetworkState)) {
        let air = &mut *self.air();
        self.stage.change(|state| {
            change(state);
            if let Some(wifi) = &mut state.wifi {
                let link = |id: &str| {
                    let network = wifi.networks.iter().find(|network| network.id == id);
                    network.map_or(Link::Off, |network| network.link)
                };
                let mut networks: HashMap<&str, WifiNetwork> = HashMap::new();
                for (id, router) in &air.routers {
                    let saved = air.saved.contains_key(id);
                    if wifi.on && (!router.hidden || saved) {
                        let network = WifiNetwork {
                            id: id.clone(),
                            name: shown(&router.ssid),
                            waves: Some(router.waves),
                            security: router.security,
                            saved,
                            hidden: router.hidden,
                            link: link(id),
                            details: (link(id) == Link::On).then_some(Details {
                                address: Some(IpAddr::from([192, 168, 1, 24])),
                                mbits: Some(866),
                            }),
                        };
                        networks.insert(id, network);
                    }
                }
                for id in air.saved.keys() {
                    let (kind, name) = id.split_once(':').unwrap_or(("open", id));
                    networks.entry(id).or_insert_with(|| WifiNetwork {
                        id: id.clone(),
                        name: name.to_owned(),
                        waves: None,
                        security: match kind {
                            "password" => Security::Password,
                            "login" => Security::Login,
                            _ => Security::Open,
                        },
                        saved: true,
                        hidden: air.hidden.contains(id),
                        link: Link::Off,
                        details: None,
                    });
                }
                let mut networks: Vec<WifiNetwork> = networks.into_values().collect();
                // They come one by one, so nobody has to say since when.
                air.found.sort(&mut networks, &HashMap::new());
                wifi.networks = networks;
            }
            connections(state);
        });
    }

    fn ready(&self) -> Result<()> {
        match self.stage.state.borrow().available {
            true => Ok(()),
            false => Err(Error::Unavailable(
                "The network isn't available, because NetworkManager isn't running.".into(),
            )),
        }
    }

    fn link(&self, id: &str, link: Link) {
        self.refresh(|state| {
            let wifi = state.wifi.get_or_insert_default();
            for network in &mut wifi.networks {
                network.link = match network.id == id {
                    true => link,
                    false => Link::Off,
                };
            }
        });
    }

    fn no_wifi(&self) -> Result<()> {
        match self.stage.state.borrow().wifi {
            Some(_) => Ok(()),
            None => Err(Error::NotFound("This computer has no Wi-Fi.".into())),
        }
    }

    async fn enter(&self, id: &str, name: &str, password: Option<&str>) -> Result<()> {
        let known = self.air().saved.get(id).cloned();
        let offered = password.map(str::to_owned).or(known.clone().flatten());
        if password.is_some() && known.is_some() {
            self.air().saved.insert(id.to_owned(), offered.clone());
        }
        self.link(id, Link::Connecting);
        self.stage
            .turn(format!("join {id}"))
            .await
            .inspect_err(|_| {
                self.link(id, Link::Off);
            })?;
        self.ready()?;
        self.no_wifi()?;
        let router = self.air().routers.get(id).cloned();
        let result = match router {
            None => Err(Error::NotFound(format!("{name} isn't in reach any more."))),
            Some(router) if router.password.is_some() && router.password != offered => Err(
                Error::WrongPassword(format!("The password for {name} is wrong.")),
            ),
            Some(_) => Ok(()),
        };
        if result.is_ok() {
            self.air().saved.insert(id.to_owned(), offered);
            self.refresh(|_| {});
        }
        self.link(
            id,
            match result {
                Ok(()) => Link::On,
                Err(_) => Link::Off,
            },
        );
        result
    }
}

/// How far the computer gets with what is connected.
fn connections(state: &mut NetworkState) {
    let wired = state.wired.iter().map(|wired| (Through::Wired, wired.link));
    let wifi = state.wifi.iter().flat_map(|wifi| &wifi.networks);
    let links: Vec<_> = wired
        .chain(wifi.map(|network| (Through::Wifi, network.link)))
        .collect();
    let through = links.iter().find(|(_, link)| *link == Link::On);
    state.through = through.map(|(through, _)| *through);
    state.online = match through {
        Some(_) => Online::Yes,
        None if links.iter().any(|(_, link)| *link == Link::Connecting) => Online::Connecting,
        None => Online::No,
    };
}

#[async_trait::async_trait]
impl Network for FakeNetwork {
    fn state(&self) -> watch::Receiver<NetworkState> {
        self.stage.state.subscribe()
    }

    async fn set_wifi(&self, on: bool) -> Result<()> {
        self.ready()?;
        self.no_wifi()?;
        let is_blocked = self
            .stage
            .state
            .borrow()
            .wifi
            .as_ref()
            .is_some_and(|w| w.blocked);
        if on && is_blocked {
            return Err(blocked());
        }
        self.stage.turn(format!("set-wifi {on}")).await?;
        self.refresh(|state| {
            if let Some(wifi) = &mut state.wifi {
                wifi.on = on;
                for network in &mut wifi.networks {
                    network.link = Link::Off;
                }
            }
        });
        Ok(())
    }

    async fn scan(&self) -> Result<()> {
        self.ready()?;
        self.no_wifi()?;
        self.stage.turn("scan".into()).await
    }

    async fn join(&self, id: &str, password: Option<&str>) -> Result<()> {
        self.ready()?;
        self.no_wifi()?;
        let network = {
            let state = self.stage.state.borrow();
            let mut networks = state.wifi.iter().flat_map(|wifi| &wifi.networks);
            networks.find(|network| network.id == id).cloned()
        };
        let Some(network) = network else {
            let name = id.split_once(':').map_or(id, |(_, name)| name);
            return Err(Error::NotFound(format!("{name} isn't in reach.")));
        };
        let password = match (network.security, password) {
            (Security::Password, Some(password)) => {
                check_password(password, false)?;
                Some(password)
            }
            (Security::Login, Some(_)) => return Err(login(&network.name)),
            _ => None,
        };
        if network.link == Link::On && password.is_none() {
            return Ok(());
        }
        if !network.saved {
            match network.security {
                Security::Login => return Err(login(&network.name)),
                Security::Password if password.is_none() => {
                    return Err(needs_password(&network.name));
                }
                _ => {}
            }
        }
        self.enter(id, &network.name, password).await
    }

    async fn join_account(&self, id: &str, user: &str, password: &str) -> Result<()> {
        self.ready()?;
        self.no_wifi()?;
        let network = self.stage.state.borrow().network(id).cloned();
        let Some(network) = network else {
            let name = id.split_once(':').map_or(id, |(_, name)| name);
            return Err(Error::NotFound(format!("{name} isn't in reach.")));
        };
        check_account(&network.name, Some(network.security), user, password)?;
        self.enter(id, &network.name, Some(password)).await?;
        self.air().users.insert(id.into(), user.into());
        Ok(())
    }

    async fn join_hidden(&self, name: &str, password: Option<&str>) -> Result<()> {
        self.ready()?;
        self.no_wifi()?;
        check_name(name)?;
        let security = match password {
            Some(password) => {
                check_password(password, false)?;
                Security::Password
            }
            None => Security::Open,
        };
        self.enter(&id(name.as_bytes(), security), name, password)
            .await
    }

    async fn connect_wired(&self, id: &str) -> Result<()> {
        self.ready()?;
        let socket = {
            let state = self.stage.state.borrow();
            state.wired.iter().find(|wired| wired.id == id).cloned()
        };
        let Some(socket) = socket else {
            let text = format!("This computer has no network socket called {id}.");
            return Err(Error::NotFound(text));
        };
        self.stage.turn(format!("connect {id}")).await?;
        if !socket.cable {
            return Err(Error::Failed(format!("There is no cable in {id}.")));
        }
        self.refresh(|state| {
            for wired in state.wired.iter_mut().filter(|wired| wired.id == id) {
                wired.link = Link::On;
            }
        });
        Ok(())
    }

    async fn disconnect(&self, id: &str) -> Result<()> {
        self.ready()?;
        let known = {
            let state = self.stage.state.borrow();
            let mut networks = state.wifi.iter().flat_map(|wifi| &wifi.networks);
            networks.any(|network| network.id == id) || state.wired.iter().any(|w| w.id == id)
        };
        if !known {
            return Err(Error::NotFound(format!("There is no network called {id}.")));
        }
        self.stage.turn(format!("disconnect {id}")).await?;
        self.refresh(|state| {
            for wired in state.wired.iter_mut().filter(|wired| wired.id == id) {
                wired.link = Link::Off;
            }
            let networks = state.wifi.iter_mut().flat_map(|wifi| &mut wifi.networks);
            for network in networks.filter(|network| network.id == id) {
                network.link = Link::Off;
            }
        });
        Ok(())
    }

    async fn forget(&self, id: &str) -> Result<()> {
        self.ready()?;
        self.stage.turn(format!("forget {id}")).await?;
        self.air().saved.remove(id);
        self.air().users.remove(id);
        self.refresh(|state| {
            let networks = state.wifi.iter_mut().flat_map(|wifi| &mut wifi.networks);
            for network in networks.filter(|network| network.id == id) {
                network.link = Link::Off;
            }
        });
        Ok(())
    }

    async fn account(&self, id: &str) -> Result<(String, String)> {
        let password = self.password(id).await?;
        self.air()
            .users
            .get(id)
            .cloned()
            .zip(password)
            .ok_or_else(|| Error::NotFound("No sign-in is saved for this network.".into()))
    }

    async fn password(&self, id: &str) -> Result<Option<String>> {
        self.ready()?;
        self.stage.turn(format!("password {id}")).await?;
        let password = self.air().saved.get(id).cloned();
        password.ok_or_else(|| Error::NotFound("This computer doesn't know this network.".into()))
    }
}
