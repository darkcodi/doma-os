//! Wi-Fi, connected to the network and the profile.

use std::sync::Arc;
use std::time::Duration;

use doma_platform::Error;
use doma_platform::network::{self, NetworkState, Security};
use doma_toolkit::{Event, View, ViewCx};
use serde_json::Value;
use zeroize::Zeroizing;

use super::system::System;
use super::wifi::{self, Ask, Hand, Link, Listed, Lock, Network, Seen, Wifi};
use super::{Failure, Radio, Ticket, view};
use crate::desk::Desk;
use crate::page::{Cx, Page, Watch};
use crate::service::Fault;

pub enum Msg {
    /// The network can be asked from now on.
    Ready(Result<Arc<dyn network::Network>, Fault>),
    Seen(NetworkState),
    Done(Ticket, Result<(), Failure>),
    Cooled(Ticket),
}

pub struct WifiPage {
    pub model: Wifi,
    system: Arc<dyn System>,
    network: Option<Arc<dyn network::Network>>,
    /// The network was asked for, and hasn't answered yet.
    starting: bool,
    visible: bool,
    watch: Option<Watch>,
    /// The network that somebody asked for, such as the tray, until it is in the list.
    wanted: Option<String>,
}

impl WifiPage {
    pub fn new(system: Arc<dyn System>) -> WifiPage {
        WifiPage {
            model: Wifi::new(wifi::Saved::default()),
            system,
            network: None,
            starting: false,
            visible: false,
            watch: None,
            wanted: None,
        }
    }

    /// Does something on the page, such as `page.act(cx, Wifi::connect)`.
    pub fn act(&mut self, cx: &mut Cx<Msg>, run: impl FnOnce(&mut Wifi) -> Vec<Ask>) {
        let asks = run(&mut self.model);
        self.carry_out(asks, cx);
    }

    /// **Try again** after the service was gone. A service that is still gone wouldn't say so once more, so this asks for it
    /// anew.
    pub fn again(&mut self, cx: &mut Cx<Msg>) {
        self.network = None;
        self.watch = None;
        self.model.again();
        self.start(cx);
    }

    pub fn refresh(&mut self, cx: &mut Cx<Msg>) {
        if self.network.is_some()
            && let Some(ticket) = self.model.refresh()
        {
            cx.after(Duration::from_secs(3), Msg::Cooled(ticket));
            self.carry_out(vec![Ask::Look(ticket)], cx);
        }
    }

    /// The pointer or the keyboard came to the list, or went away. Then the list may move, and what is selected moves along.
    pub fn hand(&mut self, hand: Hand, there: bool, cx: &mut Cx<Msg>) {
        let before = self.model.selected_row();
        self.model.hand(hand, there);
        self.reveal_first(before, cx);
    }

    /// The network that connects goes to the top, where it has to be seen.
    fn reveal_first(&self, before: Option<usize>, cx: &mut Cx<Msg>) {
        if before != Some(0) && self.model.selected_row() == Some(0) {
            cx.reveal(wifi::NETWORKS, 0);
        }
    }

    fn carry_out(&mut self, asks: Vec<Ask>, cx: &mut Cx<Msg>) {
        for ask in asks {
            let ask = match ask {
                Ask::Change(changes) => {
                    cx.apply(changes);
                    continue;
                }
                Ask::MakeRecoveryKey => {
                    let place = "doma:settings/users/recovery-key";
                    cx.open("settings", vec![place.into()]);
                    continue;
                }
                ask => ask,
            };
            let Some(network) = self.network.clone() else {
                if let Ask::Look(ticket) = ask {
                    self.model.skip_scan(ticket);
                    continue;
                }
                // It is on its way, and the page looks around once it is there.
                self.start(cx);
                continue;
            };
            let system = self.system.clone();
            cx.ask(async move {
                let (ticket, result) = match ask {
                    Ask::Look(ticket) => (ticket, network.scan().await),
                    Ask::Switch { ticket, on } => (ticket, network.set_wifi(on).await),
                    Ask::Connect {
                        ticket,
                        network: id,
                        user,
                        password,
                    } => {
                        let password = password.as_ref().map(|password| password.reveal());
                        let done = match (user, password) {
                            (Some(user), Some(password)) => {
                                network.join_account(&id, &user, password).await
                            }
                            _ => network.join(&id, password).await,
                        };
                        (ticket, done)
                    }
                    Ask::ConnectHidden {
                        ticket,
                        name,
                        password,
                    } => {
                        let password = password.as_ref().map(|password| password.reveal());
                        (ticket, network.join_hidden(&name, password).await)
                    }
                    Ask::Disconnect {
                        ticket,
                        network: id,
                    } => (ticket, network.disconnect(&id).await),
                    Ask::Forget {
                        ticket,
                        network: id,
                    } => (ticket, network.forget(&id).await),
                    Ask::Encrypt {
                        ticket,
                        network: id,
                        secret,
                    } => {
                        let done = encrypt(&*network, &*system, &id, secret).await;
                        return Msg::Done(ticket, done);
                    }
                    Ask::Change(_) | Ask::MakeRecoveryKey => unreachable!("done above"),
                };
                Msg::Done(ticket, result.map_err(failure))
            });
        }
    }

    fn start(&mut self, cx: &mut Cx<Msg>) {
        if !std::mem::replace(&mut self.starting, true) {
            let network = self.system.network();
            cx.ask(async move { Msg::Ready(network.await) });
        }
    }

    fn follow(&mut self, cx: &mut Cx<Msg>) {
        let Some(network) = &self.network else {
            return self.start(cx);
        };
        let mut state = network.state();
        // What is known already is there with the first picture.
        let now = state.borrow_and_update().clone();
        self.watch = Some(cx.watch(|tell| async move {
            while state.changed().await.is_ok() {
                let now = state.borrow_and_update().clone();
                tell.send(Msg::Seen(now));
            }
        }));
        self.take(now, cx);
        self.act(cx, Wifi::open);
    }

    fn take(&mut self, state: NetworkState, cx: &mut Cx<Msg>) {
        let before = self.model.selected_row();
        match seen(state) {
            Some(seen) => self.act(cx, |wifi| wifi.seen(seen)),
            None => self
                .model
                .gone("Wi-Fi isn't available, because the network service isn't running.".into()),
        }
        self.reveal_first(before, cx);
        self.pick_wanted(cx);
    }

    /// Selects the network that was asked for, and puts the cursor where its password goes.
    fn pick_wanted(&mut self, cx: &mut Cx<Msg>) {
        let Some(name) = self.wanted.take() else {
            return;
        };
        if !self.model.select_named(&name) {
            self.wanted = Some(name);
        } else if self.model.details().is_some_and(|details| details.password) {
            cx.focus(wifi::PASSWORD);
        }
    }

    fn read(&mut self, desk: &Desk) {
        let Some(setup) = desk.setup() else { return };
        let listed = setup.wifi.iter().map(|entry| Listed {
            name: entry.name.clone(),
            account: entry.account,
            password: entry.password.clone(),
            computers: desk.this_computer(),
        });
        self.model.profile(listed.collect());
    }
}

impl Page for WifiPage {
    type Msg = Msg;

    fn key(&self) -> &'static str {
        "wifi"
    }

    fn show(&mut self, desk: &Desk, cx: &mut Cx<Msg>) {
        self.visible = true;
        self.read(desk);
        self.follow(cx);
    }

    fn hide(&mut self) {
        self.visible = false;
        self.watch = None;
        // Out of sight, nobody follows the network. What was asked for still goes on.
        self.network = None;
        self.wanted = None;
        self.model.leave();
    }

    fn desk_changed(&mut self, desk: &Desk, _: &mut Cx<Msg>) {
        self.read(desk);
    }

    fn message(&mut self, message: Msg, _: &Desk, cx: &mut Cx<Msg>) {
        match message {
            Msg::Ready(Ok(network)) => {
                self.starting = false;
                if self.visible {
                    self.network = Some(network);
                    self.follow(cx);
                }
            }
            Msg::Ready(Err(fault)) => {
                self.starting = false;
                self.model.gone(fault.text);
            }
            Msg::Seen(state) => self.take(state, cx),
            Msg::Cooled(ticket) => self.model.cooled(ticket),
            Msg::Done(ticket, result) => {
                let again = matches!(result, Err(Failure::WrongPassword(_)));
                self.act(cx, |wifi| wifi.done(ticket, result));
                // The field was gone while it was connecting.
                if again && self.model.details().is_some_and(|details| details.password) {
                    cx.focus(wifi::PASSWORD);
                }
            }
        }
    }

    fn go_to(&mut self, place: &str, _: &Desk, cx: &mut Cx<Msg>) -> Option<String> {
        if let Some(name) = place.strip_prefix("network/") {
            self.wanted = Some(decoded(name));
            self.pick_wanted(cx);
            return None;
        }
        ["on", "networks", "password", "password-in-repo"]
            .contains(&place)
            .then(|| format!("settings.wifi.{place}"))
    }

    fn view(&self, _: &Desk, cx: &ViewCx) -> View {
        view::wifi::view(self, cx)
    }

    fn event(&mut self, event: &Event, _: &Desk, cx: &mut Cx<Msg>) {
        view::wifi::event(self, event, cx);
    }

    fn row_of(&self, list: &str, name: &str, _: &Desk) -> Option<usize> {
        let networks = list == wifi::NETWORKS;
        networks.then(|| self.model.row_of(name)).flatten()
    }

    fn save(&self) -> Value {
        serde_json::to_value(self.model.save()).unwrap_or_default()
    }

    fn restore(&mut self, saved: &Value) {
        if let Ok(saved) = serde_json::from_value(saved.clone()) {
            self.model = Wifi::new(saved);
        }
    }
}

/// `Atelier%20Guests` as the network is called.
fn decoded(name: &str) -> String {
    let mut bytes = Vec::with_capacity(name.len());
    let mut rest = name.as_bytes();
    while let [first, after @ ..] = rest {
        let digit = |at: usize| char::from(*after.get(at)?).to_digit(16);
        let code = (*first == b'%').then(|| Some(digit(0)? * 16 + digit(1)?));
        match code.flatten() {
            Some(code) => {
                bytes.push(code as u8);
                rest = &after[2..];
            }
            None => {
                bytes.push(*first);
                rest = after;
            }
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

async fn encrypt(
    network: &dyn network::Network,
    system: &dyn System,
    id: &str,
    secret: String,
) -> Result<(), Failure> {
    let password = if id.starts_with("login:") {
        let (user, password) = network.account(id).await.map_err(failure)?;
        let (user, password) = (Zeroizing::new(user), Zeroizing::new(password));
        // Three lines in one encrypted file. The reader in nix/modules/wifi-secret.sh checks the method too.
        if user.contains(['\r', '\n'])
            || password.contains(['\r', '\n'])
            || user.len() + password.len() > 4000
        {
            return Err(Failure::said(
                "Doma can't include this sign-in in your repository.",
            ));
        }
        Zeroizing::new(format!(
            "peap-mschapv2\n{}\n{}",
            user.as_str(),
            password.as_str()
        ))
    } else {
        let password = network.password(id).await.map_err(failure)?;
        let Some(password) = password.map(Zeroizing::new) else {
            return Err(Failure::said("No password is saved for this network."));
        };
        password
    };
    let said = |fault: Fault| Failure::Said(fault.text);
    if system.needs_recovery_key().await.map_err(said)? {
        return Err(Failure::NoRecoveryKey);
    }
    system.put_password(secret, password).await.map_err(said)
}

fn failure(error: Error) -> Failure {
    match error {
        Error::WrongPassword(text) => Failure::WrongPassword(text),
        other => Failure::Said(other.to_string()),
    }
}

/// `None` while there is no service that would know.
pub(super) fn seen(state: NetworkState) -> Option<Seen> {
    if !state.available {
        return None;
    }
    let Some(wifi) = state.wifi else {
        return Some(Seen {
            radio: Radio::Missing,
            networks: Vec::new(),
        });
    };
    let networks = wifi.networks.into_iter().map(|network| Network {
        listed_as: network.exact_name().map(str::to_owned),
        id: network.id,
        name: network.name,
        waves: network.waves.unwrap_or(0),
        in_range: network.waves.is_some(),
        lock: match network.security {
            Security::Open => Lock::Open,
            Security::Password => Lock::Password,
            Security::Login => Lock::Account,
        },
        saved: network.saved,
        hidden: network.hidden,
        link: match network.link {
            network::Link::Off => Link::None,
            network::Link::Connecting => Link::Connecting,
            network::Link::On => {
                let details = network.details.unwrap_or_default();
                Link::Connected {
                    address: details.address.map(|address| address.to_string()),
                    speed: details.mbits,
                }
            }
        },
    });
    Some(Seen {
        radio: match (wifi.blocked, wifi.on) {
            (true, _) => Radio::Blocked,
            (_, true) => Radio::On,
            (_, false) => Radio::Off,
        },
        networks: networks.collect(),
    })
}
