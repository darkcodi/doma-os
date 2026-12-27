//! Tailscale: the way into the private network, its devices, and the way to the internet through one of them.
//!
//! That it runs, and whether other devices may connect, are settings of the profile. Everything else stays with tailscaled,
//! and [`doma_platform::tailscale`] says how it is.

pub mod browser;

use super::devices::system::System;
use super::scope::Scope;
use super::services::pending;
use crate::desk::{Desk, Reach};
use crate::page::{Cx, Latest, Page, Watch};
use crate::service::Fault;
use crate::view;
use crate::words;
use doma_bus::types::PendingState;
use doma_platform::tailscale::{Device, OWN_SERVER, Offer, Sort, Status, TailscaleState};
use doma_profile::Change;
use doma_toolkit::{Event, MenuItem, Selection, View, ViewCx, WindowSpec};
use std::sync::Arc;
use std::time::Duration;

pub const TURN_ON: &str = "settings.tailscale.turn-on";
pub const CHANGES: &str = "settings.tailscale.changes";
pub const AGAIN: &str = "settings.tailscale.try-again";
pub const SIGN_IN: &str = "settings.tailscale.sign-in";
pub const OTHER_SERVER: &str = "settings.tailscale.own-server";
pub const SERVER: &str = "settings.tailscale.server";
pub const OPEN_PAGE: &str = "settings.tailscale.open-page";
pub const COPY_PAGE: &str = "settings.tailscale.copy-page";
pub const SIGN_OUT: &str = "settings.tailscale.sign-out";
pub const CONNECT: &str = "settings.tailscale.connect";
pub const DISCONNECT: &str = "settings.tailscale.disconnect";
pub const DEVICES: &str = "settings.tailscale.devices";
pub const COPY_NAME: &str = "settings.tailscale.copy-name";
pub const COPY_ADDRESS: &str = "settings.tailscale.copy-address";
pub const SSH: &str = "settings.tailscale.ssh";
/// Uses the chosen device as an exit node, or stops that.
pub const USE_EXIT: &str = "settings.tailscale.use-exit-node";
/// Stops using one that isn't in the network any more.
pub const NO_EXIT: &str = "settings.tailscale.no-exit-node";
pub const LOCAL: &str = "settings.tailscale.local-network";
pub const OFFER: &str = "settings.tailscale.offer";
/// Where an admin allows it.
pub const ALLOW: &str = "settings.tailscale.offer.allow";
pub const INCOMING: &str = "settings.tailscale.incoming";
/// The question before signing out.
pub const QUESTION: &str = "tailscale.sign-out";

const KEY: &str = "services.tailscale";
/// The page about the devices of a network, on Tailscale's own server.
const MACHINES: &str = "https://login.tailscale.com/admin/machines";
pub const INCOMING_KEY: &str = "services.tailscale-incoming";

/// So long the service has to start before the page says that it doesn't.
const PATIENCE: Duration = Duration::from_secs(10);

pub type Network = Arc<dyn doma_platform::tailscale::Tailscale>;

pub enum Msg {
    /// Tailscale can be asked from now on.
    Ready(Result<Network, Fault>),
    Seen(Box<TailscaleState>),
    /// A request has ended. The page to sign in on, if there is one.
    Done(u64, Result<Option<String>, String>),
    /// The browser or a terminal didn't open.
    NotOpened(String),
    Opened,
    /// The service had its time to answer.
    Late(u64),
}

/// What the page shows, from the first click to the list of devices.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Scene {
    /// Nobody has answered yet.
    Loading,
    /// It isn't on in the profile, and doesn't run.
    TurnedOff,
    /// On in the profile, and not in the running system yet.
    NotActive(PendingState),
    /// On and active, and still there is no service.
    Silent,
    SignedOut,
    /// The address of the web page where the person signs in.
    SigningIn(String),
    Approval,
    Expired,
    Disconnected,
    Connecting,
    Connected,
}

/// What was asked for last and isn't done yet.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Doing {
    SignIn,
    SignOut,
    Connect(bool),
    Exit(Option<String>),
    Local(bool),
    Offer(bool),
}

/// A device in the list. The first one is this computer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    /// The control ID.
    pub id: String,
    /// `None` for this computer.
    pub key: Option<String>,
    pub name: String,
    pub full_name: String,
    pub address: String,
    pub icon: &'static str,
    /// Such as `macOS`.
    pub system: String,
    pub owner: String,
    pub online: bool,
    /// `Online`, or when it was the last time.
    pub seen: String,
    /// It offers itself as an exit node.
    pub offers: bool,
    /// Everything goes to the internet through it.
    pub used: bool,
    /// There can be a terminal with SSH.
    pub ssh: bool,
}

pub struct Tailscale {
    pub scope: Scope,
    system: Arc<dyn System>,
    network: Option<Network>,
    starting: bool,
    visible: bool,
    follows: Option<Watch>,
    seen: TailscaleState,
    /// The device that was clicked. `None` is this computer.
    chosen: Option<String>,
    doing: Option<(u64, Doing)>,
    asked: Latest,
    trouble: Option<String>,
    /// What was chosen here: the address of a server that somebody runs themselves, as far as it is typed, or with `Some(None)`
    /// Tailscale's own. Without a choice, it is the one from before.
    server: Option<Option<String>>,
    asks: bool,
    waits: Latest,
    late: bool,
}

impl Tailscale {
    pub fn new(system: Arc<dyn System>) -> Tailscale {
        Tailscale {
            scope: Scope::of_one(INCOMING_KEY),
            system,
            network: None,
            starting: false,
            visible: false,
            follows: None,
            seen: TailscaleState::default(),
            chosen: None,
            doing: None,
            asked: Latest::default(),
            trouble: None,
            server: None,
            asks: false,
            waits: Latest::default(),
            late: false,
        }
    }

    // What there is to see.

    pub fn state(&self) -> &TailscaleState {
        &self.seen
    }

    fn wanted(&self, desk: &Desk) -> Option<bool> {
        Some(super::services::is_on(desk.setup()?, KEY))
    }

    pub fn scene(&self, desk: &Desk) -> Scene {
        if self.seen.available {
            return match &self.seen.status {
                Status::SignedOut => Scene::SignedOut,
                // Another server has another page.
                Status::SigningIn { .. } if self.server.is_some() => Scene::SignedOut,
                Status::SigningIn { page } => Scene::SigningIn(page.clone()),
                Status::Approval => Scene::Approval,
                Status::Expired => Scene::Expired,
                Status::Off => Scene::Disconnected,
                Status::Connecting => Scene::Connecting,
                Status::On => Scene::Connected,
            };
        }
        match self.wanted(desk) {
            None => Scene::Loading,
            Some(false) => Scene::TurnedOff,
            Some(true) => match pending(desk, KEY) {
                Some(state) => Scene::NotActive(state),
                None if self.late => Scene::Silent,
                None => Scene::Loading,
            },
        }
    }

    /// Something is on its way that changes the scene. Its button waits.
    pub fn is_busy(&self) -> bool {
        let doing = self.doing.as_ref().map(|(_, doing)| doing);
        matches!(
            doing,
            Some(Doing::SignIn | Doing::SignOut | Doing::Connect(_))
        )
    }

    /// `Connected as Ana Costa`.
    pub fn status_words(&self, scene: &Scene) -> String {
        let person = self.seen.person.as_ref().map(|person| person.name.as_str());
        match (scene, person) {
            (Scene::Connected, Some(name)) => format!("Connected as {name}"),
            (Scene::Connected, None) => "Connected".into(),
            (Scene::Connecting, _) => "Connecting…".into(),
            (_, Some(name)) => format!("Not connected. Signed in as {name}"),
            (_, None) => "Not connected".into(),
        }
    }

    /// Until when the sign-in lasts, `14 May 2027`.
    pub fn until(&self, desk: &Desk) -> Option<String> {
        let until = self.seen.computer.as_ref()?.until?;
        let day = until.to_zoned_datetime(desk.now().time_zone().clone());
        Some(words::whole_date(day.date()))
    }

    /// This computer first, and then the others: online first, then by name.
    pub fn rows(&self, desk: &Desk) -> Vec<Row> {
        let here = self.seen.computer.iter().map(|computer| Row {
            id: row_id(&computer.name),
            key: None,
            name: computer.name.clone(),
            full_name: computer.full_name.clone(),
            address: words_of(computer.address),
            icon: "computer",
            system: "Doma".into(),
            owner: "You".into(),
            online: self.seen.status == Status::On,
            seen: "This computer".into(),
            offers: false,
            used: false,
            ssh: false,
        });
        let used = self.seen.exit.as_ref().map(|exit| exit.id.as_str());
        let others = self.seen.devices.iter().map(|device| Row {
            id: row_id(&device.name),
            key: Some(device.id.clone()),
            name: device.name.clone(),
            full_name: device.full_name.clone(),
            address: words_of(device.address),
            icon: match device.sort {
                Sort::Computer | Sort::Other => "computer",
                Sort::Phone => "phone",
            },
            system: device.system.clone(),
            owner: owner(device),
            online: device.online,
            seen: last_seen(device, desk),
            offers: device.exit,
            used: used == Some(device.id.as_str()),
            ssh: device.online && device.sort != Sort::Phone,
        });
        here.chain(others).collect()
    }

    /// The row that the buttons are about.
    pub fn chosen(&self, desk: &Desk) -> Option<Row> {
        let mut rows = self.rows(desk);
        let at = rows.iter().position(|row| row.key == self.chosen);
        // A device that is gone leaves this computer behind.
        (!rows.is_empty()).then(|| rows.swap_remove(at.unwrap_or(0)))
    }

    pub fn selection(&self, desk: &Desk) -> Selection {
        let rows = self.rows(desk);
        let at = rows.iter().position(|row| row.key == self.chosen);
        Selection::maybe(at.or((!rows.is_empty()).then_some(0)))
    }

    /// There is nobody else in the network yet.
    pub fn is_alone(&self) -> bool {
        self.seen.status == Status::On && self.seen.devices.is_empty()
    }

    /// The exit node in use, if it isn't in the network any more.
    pub fn lost_exit(&self) -> Option<&str> {
        let exit = self.seen.exit.as_ref()?;
        let there = self.seen.devices.iter().any(|device| device.id == exit.id);
        (!there && self.exit().is_some()).then_some(exit.name.as_str())
    }

    /// The exit node that was chosen, also while that is still on its way.
    pub fn exit(&self) -> Option<&str> {
        match &self.doing {
            Some((_, Doing::Exit(id))) => id.as_deref(),
            _ => self.seen.exit.as_ref().map(|exit| exit.id.as_str()),
        }
    }

    pub fn local_network(&self) -> bool {
        match self.doing {
            Some((_, Doing::Local(on))) => on,
            _ => self.seen.local_network,
        }
    }

    pub fn offers(&self) -> bool {
        match self.doing {
            Some((_, Doing::Offer(on))) => on,
            _ => self.seen.offer != Offer::No,
        }
    }

    /// What stands beside the offer.
    pub fn offer_note(&self) -> Option<&'static str> {
        match self.seen.offer {
            Offer::No => None,
            // Tailscale turns away what goes through this computer together with what goes to it.
            _ if !self.seen.incoming => Some("Only works if devices may connect here"),
            Offer::Waiting => Some("An admin has to allow it first"),
            Offer::Yes => None,
        }
    }

    /// Whether that is about an admin and there is a web page for it. In a network of one's own, one is the admin without
    /// knowing it.
    pub fn has_admin_page(&self) -> bool {
        self.seen.incoming && self.seen.server.is_none()
    }

    /// What the exit node does, for somebody who has never heard of it.
    pub fn exit_words(&self) -> &'static str {
        match (self.exit(), &self.seen.status) {
            (None, Status::On) if self.exits().len() == 1 => {
                "None of your devices offers itself as one"
            }
            (None, Status::On) => "Choose a device to go to the internet through",
            (None, _) => "Connect to choose one",
            (Some(_), Status::On) => "Everything goes to the internet through it",
            (Some(_), _) => "It is used while this computer is connected",
        }
    }

    /// Whether other devices may connect, as the profile has it.
    pub fn incoming(&self, desk: &Desk) -> Option<bool> {
        Some(super::services::is_on(desk.setup()?, INCOMING_KEY))
    }

    pub fn incoming_note(&self, desk: &Desk) -> Option<&'static str> {
        super::services::note(desk, INCOMING_KEY)
    }

    /// Everything that isn't as it should be, the worst first.
    pub fn problems(&self, desk: &Desk) -> Vec<String> {
        let mut problems = Vec::from_iter(self.trouble.clone());
        let state = &self.seen;
        if !state.available {
            return problems;
        }
        if let Some(exit) = &state.exit
            && !exit.works
            && state.status == Status::On
        {
            let why = match state.device(&exit.id) {
                Some(device) if !device.online => "is offline",
                Some(_) => "is no exit node any more",
                None => "isn't in the network any more",
            };
            problems.push(format!(
                "{} {why}, so nothing reaches the internet. Choose another one, or none.",
                exit.name
            ));
        }
        if state.unreachable && self.trouble.is_none() {
            problems.push(match state.status {
                Status::On => "The server of Tailscale can't be reached. What you see here may be old.".into(),
                _ => "The server of Tailscale can't be reached. Check your connection to the internet.".into(),
            });
        }
        if self.wanted(desk) == Some(false) {
            problems.push(
                "Tailscale is off in your profile. It goes on until you activate that in Your changes."
                    .into(),
            );
        }
        problems.extend(state.problems.iter().cloned());
        problems
    }

    /// What is in the field for the address of a server, if there is one.
    pub fn server(&self) -> Option<&str> {
        match (&self.server, &self.seen.status) {
            (Some(chosen), _) => chosen.as_deref(),
            (None, Status::SigningIn { .. }) => None,
            (None, _) => self.seen.server.as_deref(),
        }
    }

    // What a person does.

    /// The switch, as on the page Services.
    pub fn turn_on(&mut self, desk: &Desk, cx: &mut Cx<Msg>) {
        if self.wanted(desk) == Some(false) {
            let own = desk.is_own(KEY);
            self.set(
                KEY,
                true,
                if own { Reach::Here } else { Reach::All },
                desk,
                cx,
            );
        }
    }

    pub fn set_incoming(&mut self, on: bool, desk: &Desk, cx: &mut Cx<Msg>) {
        self.set(INCOMING_KEY, on, self.scope.reach(desk), desk, cx);
    }

    fn set(&self, key: &str, on: bool, reach: Reach, desk: &Desk, cx: &mut Cx<Msg>) {
        cx.apply(vec![Change::Set {
            key: key.into(),
            value: on.into(),
            computers: desk.reach(reach),
        }]);
    }

    /// For which computers the switch for incoming connections counts.
    pub fn count_for(&mut self, reach: Reach, desk: &Desk, cx: &mut Cx<Msg>) {
        let Some(on) = self.incoming(desk) else {
            return;
        };
        match reach {
            Reach::Here => self.scope.only_here(),
            Reach::All => self.scope.for_all(desk, cx, |key| {
                Some(Change::Set {
                    key: key.into(),
                    value: on.into(),
                    computers: desk.reach(Reach::All),
                })
            }),
        }
    }

    /// Asks for the page to sign in on, and opens it in the browser. The state follows by itself.
    pub fn sign_in(&mut self, cx: &mut Cx<Msg>) {
        let server = self.server.as_ref().and_then(|chosen| {
            match chosen.as_deref().unwrap_or_default().trim() {
                "" => self.seen.server.is_some().then(|| OWN_SERVER.to_owned()),
                server if server.contains("://") => Some(server.to_owned()),
                server => Some(format!("https://{server}")),
            }
        });
        self.ask(Doing::SignIn, cx, |network| async move {
            network.sign_in(server.as_deref()).await
        });
    }

    /// Shows the field for the address of another server, or goes back to Tailscale's own.
    pub fn toggle_server(&mut self, cx: &mut Cx<Msg>) {
        self.server = Some(match self.server() {
            None => {
                cx.focus(SERVER);
                Some(self.seen.server.clone().unwrap_or_default())
            }
            Some(_) => None,
        });
    }

    pub fn type_server(&mut self, text: String) {
        self.server = Some(Some(text));
        self.trouble = None;
    }

    pub fn open_page(&mut self, page: String, cx: &mut Cx<Msg>) {
        let answer = self.system.open_page(page);
        cx.ask(async move {
            match answer.await {
                Ok(()) => Msg::Opened,
                Err(fault) => Msg::NotOpened(fault.text),
            }
        });
    }

    /// The page on which an admin allows the exit node.
    pub fn open_machines(&mut self, cx: &mut Cx<Msg>) {
        self.open_page(MACHINES.into(), cx);
    }

    pub fn ask_to_sign_out(&mut self) {
        self.asks = true;
    }

    pub fn stay(&mut self) {
        self.asks = false;
    }

    pub fn sign_out(&mut self, cx: &mut Cx<Msg>) {
        self.asks = false;
        self.chosen = None;
        self.ask(Doing::SignOut, cx, |network| async move {
            network.sign_out().await.map(|()| None)
        });
    }

    pub fn connect(&mut self, on: bool, cx: &mut Cx<Msg>) {
        self.ask(Doing::Connect(on), cx, move |network| async move {
            network.set_connected(on).await.map(|()| None)
        });
    }

    pub fn choose(&mut self, at: usize, desk: &Desk) {
        if let Some(row) = self.rows(desk).into_iter().nth(at) {
            self.chosen = row.key;
        }
    }

    pub fn copy_name(&self, desk: &Desk, cx: &mut Cx<Msg>) {
        if let Some(row) = self.chosen(desk) {
            let whole = self.seen.names && !row.full_name.is_empty();
            cx.copy(if whole { row.full_name } else { row.name });
        }
    }

    pub fn copy_address(&self, desk: &Desk, cx: &mut Cx<Msg>) {
        if let Some(row) = self.chosen(desk).filter(|row| !row.address.is_empty()) {
            cx.copy(row.address);
        }
    }

    /// A terminal on the chosen device.
    pub fn ssh(&self, desk: &Desk, cx: &mut Cx<Msg>) {
        let row = self.chosen(desk).filter(|row| row.ssh);
        let Some(device) = row.and_then(|row| self.seen.device(&row.key?)) else {
            return;
        };
        let (app, words) = doma_platform::tailscale::ssh(&self.seen.reach(device));
        let answer = desk.service().open(app.into(), words);
        cx.ask(async move {
            match answer.await {
                Ok(()) => Msg::Opened,
                Err(_) => Msg::NotOpened(
                    "The terminal didn't open. If there is none, Software has some.".into(),
                ),
            }
        });
    }

    pub fn set_exit(&mut self, id: Option<String>, cx: &mut Cx<Msg>) {
        if self.exit() == id.as_deref() {
            return;
        }
        self.ask(Doing::Exit(id.clone()), cx, |network| async move {
            network.set_exit(id.as_deref()).await.map(|()| None)
        });
    }

    /// Uses the chosen device as an exit node, or none any more if it is the one.
    pub fn toggle_exit(&mut self, desk: &Desk, cx: &mut Cx<Msg>) {
        if let Some(row) = self.chosen(desk).filter(|row| row.offers || row.used) {
            self.set_exit(row.key.filter(|_| !row.used), cx);
        }
    }

    pub fn set_local_network(&mut self, on: bool, cx: &mut Cx<Msg>) {
        self.ask(Doing::Local(on), cx, move |network| async move {
            network.set_local_network(on).await.map(|()| None)
        });
    }

    pub fn set_offer(&mut self, on: bool, cx: &mut Cx<Msg>) {
        self.ask(Doing::Offer(on), cx, move |network| async move {
            network.set_offer(on).await.map(|()| None)
        });
    }

    fn ask<F>(&mut self, doing: Doing, cx: &mut Cx<Msg>, run: impl FnOnce(Network) -> F)
    where
        F: Future<Output = doma_platform::Result<Option<String>>> + Send + 'static,
    {
        let Some(network) = self.network.clone() else {
            return;
        };
        self.trouble = None;
        let id = self.asked.next();
        self.doing = Some((id, doing));
        let work = run(network);
        cx.ask(async move { Msg::Done(id, work.await.map_err(|error| error.to_string())) });
    }

    /// **Try again**, when nobody has answered.
    pub fn again(&mut self, cx: &mut Cx<Msg>) {
        self.network = None;
        self.follows = None;
        self.follow(cx);
        self.wait(cx);
    }

    fn wait(&mut self, cx: &mut Cx<Msg>) {
        self.late = false;
        cx.after(PATIENCE, Msg::Late(self.waits.next()));
    }

    fn follow(&mut self, cx: &mut Cx<Msg>) {
        let Some(network) = &self.network else {
            if !std::mem::replace(&mut self.starting, true) {
                let network = self.system.tailscale();
                cx.ask(async move { Msg::Ready(network.await) });
            }
            return;
        };
        let mut state = network.state();
        // What is known already is there with the first picture.
        let now = state.borrow_and_update().clone();
        self.follows = Some(cx.watch(|tell| async move {
            while state.changed().await.is_ok() {
                let now = state.borrow_and_update().clone();
                tell.send(Msg::Seen(Box::new(now)));
            }
        }));
        self.take(now);
    }

    fn take(&mut self, state: TailscaleState) {
        // What went wrong before was about another scene.
        if state.status != self.seen.status {
            self.trouble = None;
            self.server = None;
        }
        self.seen = state;
    }
}

fn row_id(name: &str) -> String {
    format!("settings.tailscale.device.{name}")
}

fn words_of(address: Option<std::net::IpAddr>) -> String {
    address
        .map(|address| address.to_string())
        .unwrap_or_default()
}

fn owner(device: &Device) -> String {
    match (&device.owner, device.mine) {
        (_, true) => "You".into(),
        (Some(owner), _) => owner.clone(),
        // Servers often belong to nobody in particular.
        (None, _) => "The network".into(),
    }
}

fn last_seen(device: &Device, desk: &Desk) -> String {
    if device.online {
        return "Online".into();
    }
    let seen = device.seen.map(|seen| seen.to_string());
    let seen = seen.and_then(|seen| words::when(&seen, &desk.now()));
    seen.map_or_else(|| "Offline".into(), |seen| words::large(&seen))
}

impl Page for Tailscale {
    type Msg = Msg;

    fn key(&self) -> &'static str {
        "tailscale"
    }

    fn show(&mut self, _: &Desk, cx: &mut Cx<Msg>) {
        self.visible = true;
        self.follow(cx);
        self.wait(cx);
    }

    fn hide(&mut self) {
        self.visible = false;
        self.follows = None;
        // Out of sight, nobody follows the network. What was asked for still goes on.
        self.network = None;
        self.asks = false;
        self.server = None;
        self.trouble = None;
        self.waits.forget();
        self.late = false;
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
                self.late = true;
                self.trouble = Some(fault.text);
            }
            Msg::Seen(state) => self.take(*state),
            Msg::Done(id, result) => {
                let doing = self.doing.take_if(|(doing, _)| *doing == id);
                // What it has done is in the state already.
                if let Some(network) = &self.network {
                    let now = network.state().borrow().clone();
                    self.take(now);
                }
                match (result, doing) {
                    (Ok(Some(page)), _) => {
                        self.server = None;
                        self.open_page(page, cx);
                    }
                    // The other button has taken its place, and the keyboard would be nowhere.
                    (Ok(None), Some((_, Doing::Connect(on)))) => {
                        cx.focus(if on { DISCONNECT } else { CONNECT });
                    }
                    (Ok(None), _) => {}
                    (Err(why), _) => self.trouble = Some(why),
                }
            }
            Msg::NotOpened(why) => self.trouble = Some(why),
            Msg::Opened => {}
            Msg::Late(id) => self.late |= self.waits.is(id),
        }
    }

    fn go_to(&mut self, place: &str, desk: &Desk, _: &mut Cx<Msg>) -> Option<String> {
        let scene = self.scene(desk);
        let whole = matches!(
            scene,
            Scene::Connected | Scene::Connecting | Scene::Disconnected
        );
        let id = match place {
            "devices" | "exit-node" | "offer" | "incoming" if whole => match place {
                "devices" | "exit-node" => DEVICES,
                "offer" => OFFER,
                _ => INCOMING,
            },
            // There is something to do before that shows.
            "devices" | "exit-node" | "offer" | "incoming" => match scene {
                Scene::TurnedOff => TURN_ON,
                Scene::SignedOut | Scene::Expired => SIGN_IN,
                _ => return None,
            },
            _ => return None,
        };
        Some(id.into())
    }

    fn view(&self, desk: &Desk, cx: &ViewCx) -> View {
        view::tailscale::view(self, desk, cx)
    }

    fn event(&mut self, event: &Event, desk: &Desk, cx: &mut Cx<Msg>) {
        view::tailscale::event(self, event, desk, cx)
    }

    fn menu(&self, _: &str, desk: &Desk) -> Vec<MenuItem> {
        view::tailscale::menu(self, desk)
    }

    fn windows(&self, _: &Desk) -> Vec<WindowSpec> {
        let question = WindowSpec::alert(QUESTION, "Sign out?", crate::page::WINDOW);
        Vec::from_iter(self.asks.then_some(question))
    }

    fn window_view(&self, _: &str, _: &Desk, _: &ViewCx) -> View {
        view::tailscale::question(self)
    }

    fn row_of(&self, list: &str, name: &str, desk: &Desk) -> Option<usize> {
        let mut rows = self.rows(desk).into_iter();
        rows.position(|row| list == DEVICES && row.name == name)
    }
}

#[cfg(test)]
mod tests;
