//! Tailscale in the two looks that the owner chooses from. What both have is here.

mod list;
mod places;

use super::parts;
use crate::desk::Desk;
use crate::page::Cx;
use crate::pages::tailscale::{
    AGAIN, CHANGES, CONNECT, COPY_ADDRESS, COPY_NAME, COPY_PAGE, DEVICES, DISCONNECT, EXIT,
    INCOMING, INCOMING_KEY, LOCAL, Msg, OFFER, OPEN_PAGE, OWN_SERVER, QUESTION, SERVER, SIGN_IN,
    SIGN_OUT, SSH, Scene, TURN_ON, Tailscale, USE_EXIT,
};
use doma_bus::types::PendingState;
use doma_look::TailscaleLook;
use doma_toolkit::{
    Align, Event, Justify, MenuItem, Value, View, ViewCx, What, alert, button, check_box, column,
    label, link, note, paragraph, row, text, text_field,
};

pub fn view(page: &Tailscale, desk: &Desk, cx: &ViewCx) -> View {
    let scene = page.scene(desk);
    let main = match (before(page, &scene), page.look) {
        (Some(before), TailscaleLook::List) => list::before(before),
        (Some(before), TailscaleLook::Places) => places::before(before),
        (None, TailscaleLook::List) => return list::view(page, &scene, desk, cx),
        (None, TailscaleLook::Places) => return places::view(page, &scene, desk, cx),
    };
    column([main].into_iter().chain(problems(page, desk)))
}

/// What went wrong, each in a line of its own.
fn problems(page: &Tailscale, desk: &Desk) -> Vec<View> {
    let problems = page.problems(desk).into_iter().enumerate();
    problems
        .map(|(at, words)| {
            parts::warning(&format!("settings.tailscale.problem.{at}"), &words).rigid()
        })
        .collect()
}

/// Before the devices show: what this is, and the one thing to do next.
struct Before {
    title: View,
    words: Vec<View>,
    buttons: Vec<View>,
    /// For whoever runs a server of their own.
    server: Option<View>,
    /// Nothing is on yet.
    pale: bool,
}

/// `None` once there is a network to show.
fn before(page: &Tailscale, scene: &Scene) -> Option<Before> {
    let busy = page.is_busy();
    let next = |id: &str, words: &str| button(id, words).on_return().disabled(busy);
    let leave = || button(SIGN_OUT, "Sign out…").disabled(busy);
    let (title, more, buttons): (&str, String, Vec<View>) = match scene {
        Scene::Loading => ("Waiting for Tailscale", String::new(), vec![]),
        Scene::TurnedOff => (
            "Tailscale is off",
            "It connects your computers and phones to a private network, wherever they are. You reach them by name, and send files from one to another.\nTurning it on needs a short build.".into(),
            vec![next(TURN_ON, "Turn on")],
        ),
        Scene::NotActive(state) => {
            let (title, more) = not_active(*state);
            (title, more.into(), vec![next(CHANGES, "Your changes")])
        }
        Scene::Silent => (
            "Tailscale doesn't answer",
            "It is on, but the part of the system that does the work isn't running. If trying again doesn't help, restart the computer.".into(),
            vec![next(AGAIN, "Try again")],
        ),
        Scene::SignedOut => (
            "Nobody has signed in",
            "Sign in, and this computer joins your private network. Your first computer begins a new one.".into(),
            vec![next(SIGN_IN, "Sign in…")],
        ),
        Scene::SigningIn(_) => (
            "Waiting for your browser",
            "Sign in on the page that has opened. It goes on here by itself.\nYou can also open this address on your phone:".into(),
            vec![
                next(OPEN_PAGE, "Open the page again"),
                button(COPY_PAGE, "Copy the address"),
            ],
        ),
        Scene::Approval => {
            let network = page.state().network.as_deref();
            let network = network.map_or("the network".into(), |name| format!("“{name}”"));
            (
                "Waiting for approval",
                format!("An admin of {network} has to let this computer in. It goes on here by itself."),
                vec![leave()],
            )
        }
        Scene::Expired => (
            "Your sign-in has run out",
            "Until you sign in again, this computer and your other devices don't reach each other.".into(),
            vec![next(SIGN_IN, "Sign in again…"), leave()],
        ),
        Scene::Disconnected | Scene::Connecting | Scene::Connected => return None,
    };
    let words = more.split('\n').filter(|line| !line.is_empty());
    let mut words: Vec<View> = words.map(paragraph).collect();
    if let Scene::SigningIn(page) = scene {
        let address = label("settings.tailscale.page", page.as_str());
        words.push(address.value(page.as_str()).cut_end());
    }
    Some(Before {
        title: label("settings.tailscale.scene", title).strong().wrapped(),
        words,
        buttons,
        server: matches!(scene, Scene::SignedOut).then(|| server(page)),
        pale: matches!(scene, Scene::TurnedOff | Scene::Loading),
    })
}

/// For whoever runs a server of their own, such as Headscale.
fn server(page: &Tailscale) -> View {
    let Some(address) = page.server() else {
        return row([link(OWN_SERVER, "Use a server of your own")]);
    };
    let field = text_field(SERVER, address)
        .name("Address of the server")
        .width(196.0);
    let none = link(OWN_SERVER, "Use none").align_self(Align::Center);
    column([
        text("Address of the server"),
        row([field, none.rigid()]).gap(8.0),
    ])
    .gap(3.0)
}

fn not_active(state: PendingState) -> (&'static str, &'static str) {
    match state {
        PendingState::Waiting | PendingState::Built => (
            "Tailscale isn't active yet",
            "It is on in your profile. Activate it in Your changes, and sign in here after that.",
        ),
        PendingState::Building => (
            "Tailscale is being built",
            "This takes a few minutes. After that, activate it in Your changes.",
        ),
        PendingState::Failed => ("Tailscale couldn't be built", "Your changes says why."),
        PendingState::NeedsRestart => (
            "Tailscale is active after a restart",
            "Restart the computer, and sign in here after that.",
        ),
        PendingState::NeedsSignIn => (
            "Tailscale is active after you sign in again",
            "Sign out of this computer and in again. Tailscale is here after that.",
        ),
    }
}

/// The button that connects and disconnects.
fn main_button(page: &Tailscale, scene: &Scene) -> View {
    let (id, words) = match scene {
        Scene::Disconnected => (CONNECT, "Connect"),
        _ => (DISCONNECT, "Disconnect"),
    };
    button(id, words).disabled(page.is_busy()).rigid()
}

/// Words where the devices would be.
fn no_devices(scene: &Scene) -> View {
    let words = match scene {
        Scene::Connecting => "Connecting…",
        _ => "Your devices show here while this computer is connected.",
    };
    label("settings.tailscale.nothing", words).soft().wrapped()
}

/// What to do about an empty network.
fn alone(page: &Tailscale) -> Option<View> {
    let login = page
        .state()
        .person
        .as_ref()
        .map(|person| person.login.as_str());
    let account = login.map_or("the same account".into(), |login| login.to_owned());
    page.is_alone().then(|| {
        let words = format!(
            "There are no other devices yet. Install Tailscale on your phone or another computer, and sign in there as {account}."
        );
        parts::words("settings.tailscale.alone", words).rigid()
    })
}

fn local_network(page: &Tailscale) -> View {
    check_box(
        LOCAL,
        "Printers and others in the local network stay reachable",
        page.local_network(),
    )
    .disabled(page.exit().is_none())
}

fn offer(page: &Tailscale) -> View {
    let offer = check_box(
        OFFER,
        "Offer this computer as an exit node to my other devices",
        page.offers(),
    )
    // Both at once would go round in circles.
    .disabled(page.exit().is_some());
    with_note(offer, "settings.tailscale.offer.note", page.offer_note())
}

/// Whether others may connect, which is a setting of the profile.
fn incoming(page: &Tailscale, desk: &Desk) -> View {
    let on = page.incoming(desk);
    let words = "Let the other devices connect to this computer";
    let incoming = check_box(INCOMING, words, on.unwrap_or(false))
        .disabled(on.is_none())
        .profile_key(INCOMING_KEY);
    with_note(
        incoming,
        "settings.tailscale.incoming.note",
        page.incoming_note(desk),
    )
}

fn incoming_more() -> View {
    note("The firewall doesn't hold them back. This switch does.")
}

fn with_note(control: View, id: &str, note: Option<&str>) -> View {
    let note = note.map(|note| label(id, note).soft().rigid());
    row([control.grow()].into_iter().chain(note)).gap(8.0)
}

/// The ID of a line in the menu that does the same as a button on the page.
fn in_menu(id: &str) -> String {
    format!("{id}.menu")
}

/// What can be done with the chosen device, in the right-click menu.
pub fn menu(page: &Tailscale, desk: &Desk) -> Vec<MenuItem> {
    let Some(row) = page.chosen(desk) else {
        return Vec::new();
    };
    let mut items = vec![
        MenuItem::new(in_menu(COPY_NAME), "Copy name"),
        MenuItem::new(in_menu(COPY_ADDRESS), "Copy address").enabled(!row.address.is_empty()),
    ];
    if row.key.is_some() {
        items.extend([
            MenuItem::line(),
            MenuItem::new(in_menu(SSH), "Open a terminal with SSH").enabled(row.ssh),
        ]);
    }
    if row.offers || row.used {
        items.push(MenuItem::new(in_menu(USE_EXIT), "Use as exit node").checked(row.used));
    }
    items
}

pub fn question(page: &Tailscale) -> View {
    let network = page.state().network.as_deref();
    let network = network.map_or("your private network".into(), |name| format!("“{name}”"));
    alert(
        "settings.tailscale.question",
        "question",
        "Do you want to sign out of Tailscale?",
        format!(
            "This computer leaves {network}, and your other devices don't reach it any more. What you chose here is forgotten, such as the exit node. To only pause it, choose Disconnect."
        ),
        [
            button("settings.tailscale.question.yes", "Sign out"),
            button("settings.tailscale.question.no", "Cancel")
                .on_return()
                .on_escape()
                .first_focus(),
        ],
    )
}

pub fn event(page: &mut Tailscale, event: &Event, desk: &Desk, cx: &mut Cx<Msg>) {
    let id = event.id.as_str();
    let id = id.strip_suffix(".menu").unwrap_or(id);
    if event.window == QUESTION {
        match (&event.what, id) {
            (What::Activate, "settings.tailscale.question.yes") => page.sign_out(cx),
            (What::Activate, _) | (What::Close, _) => page.stay(),
            _ => {}
        }
        return;
    }
    if let Some(reach) = parts::scope_choice(id, &event.what) {
        return page.count_for(reach, desk, cx);
    }
    let address = match page.scene(desk) {
        Scene::SigningIn(address) => address,
        _ => String::new(),
    };
    match (id, &event.what) {
        (TURN_ON, What::Activate) => page.turn_on(desk, cx),
        (CHANGES, What::Activate) => cx.open("changes", Vec::new()),
        (AGAIN, What::Activate) => page.again(cx),
        (SIGN_IN, What::Activate) | (SERVER, What::Submit) => page.sign_in(cx),
        (OWN_SERVER, What::Activate) => page.toggle_server(cx),
        (SERVER, What::Change(Value::Text(text))) => page.type_server(text.clone()),
        (OPEN_PAGE, What::Activate) => page.open_page(address, cx),
        (COPY_PAGE, What::Activate) => cx.copy(address),
        (SIGN_OUT, What::Activate) => page.ask_to_sign_out(),
        (CONNECT, What::Activate) => page.connect(true, cx),
        (DISCONNECT, What::Activate) => page.connect(false, cx),
        (DEVICES, What::Select(selection)) => {
            if let Some(at) = selection.single() {
                page.choose(at, desk);
            }
        }
        (DEVICES, What::Open(at)) => {
            page.choose(*at, desk);
            page.ssh(desk, cx);
        }
        (COPY_NAME, What::Activate) => page.copy_name(desk, cx),
        (COPY_ADDRESS, What::Activate) => page.copy_address(desk, cx),
        (SSH, What::Activate) => page.ssh(desk, cx),
        (USE_EXIT, What::Activate) => page.toggle_exit(desk, cx),
        (EXIT, What::Change(Value::Choice(at))) => {
            if let Some(choice) = page.exits().into_iter().nth(*at) {
                page.set_exit(choice.key, cx);
            }
        }
        (LOCAL, What::Change(Value::Bool(on))) => page.set_local_network(*on, cx),
        (OFFER, What::Change(Value::Bool(on))) => page.set_offer(*on, cx),
        (INCOMING, What::Change(Value::Bool(on))) => page.set_incoming(*on, desk, cx),
        ("settings.same-as-others", What::Activate) => page.scope.same_as_others(desk, cx),
        _ => {}
    }
}

/// Buttons side by side, from the left.
fn beside(buttons: impl IntoIterator<Item = View>) -> View {
    row(buttons).gap(6.0).justify(Justify::Start).rigid()
}
