//! The devices as large icons in a white area, and the chosen one beside them, as in My Network Places.

use super::{
    Before, alone, incoming, incoming_more, local_network, main_button, no_devices, offer, problems,
};
use crate::desk::Desk;
use crate::pages::tailscale::{
    COPY_ADDRESS, COPY_NAME, DEVICES, NO_EXIT, Row, SIGN_OUT, SSH, Scene, Tailscale, USE_EXIT,
};
use crate::view::parts;
use doma_toolkit::{
    Align, Icon, Icons, Part, View, ViewCx, column, gap, icon, icon_as, label, link, paragraph,
    picture_cell, row, side_pane, stack,
};

/// How wide the pane with the chosen device is.
const PANE: f32 = 172.0;

pub fn view(page: &Tailscale, scene: &Scene, desk: &Desk, cx: &ViewCx) -> View {
    let right = match scene {
        Scene::Connected => icons(page, desk, cx),
        _ => column([no_devices(scene)]).padding(14.0).min_height(0.0),
    };
    let area = area(pane(page, desk), right);
    let local = page.exit().is_some().then(|| local_network(page));
    // Its icon is gone, and with it the link that stops using it.
    let lost = page.lost_exit().map(|name| {
        let stop = link(NO_EXIT, format!("Stop using {name} as exit node"));
        row([stop])
    });
    column(
        [head(page, scene)]
            .into_iter()
            .chain(problems(page, desk))
            .chain([area])
            .chain(alone(page))
            .chain(lost)
            .chain(local),
    )
}

/// What this is in the pane, and what to do next where the devices will be.
pub fn before(before: Before) -> View {
    let about = paragraph("A private network of your computers and phones, wherever they are.");
    let icon = "tailscale";
    let pane = side_pane("settings.tailscale.pane", icon, "Tailscale", [about], []);
    let words = before.words.into_iter();
    let words = words.map(|words| words.margins(6.0, 0.0, 0.0, 0.0));
    let buttons = row(before.buttons)
        .wrap()
        .gap(6.0)
        .line_gap(6.0)
        .margins(16.0, 0.0, 0.0, 0.0);
    let server = before
        .server
        .map(|server| server.margins(16.0, 0.0, 0.0, 0.0));
    let next = [before.title].into_iter().chain(words).chain([buttons]);
    let next = column(next.chain(server)).padding(14.0).min_height(0.0);
    area(pane, next)
}

/// The pane and what is beside it, in one white area.
fn area(pane: View, beside: View) -> View {
    row([pane.width(PANE).rigid(), beside.grow()])
        .align(Align::Stretch)
        .surface(Part::Sunk)
        .clip()
        .min_height(0.0)
        .grow()
}

/// One line about the connection.
fn head(page: &Tailscale, scene: &Scene) -> View {
    row([
        icon("tailscale", 16.0).disabled(*scene != Scene::Connected),
        label("settings.tailscale.status", page.status_words(scene)).cut_end(),
        link(SIGN_OUT, "Sign out…")
            .align_self(Align::Center)
            .rigid(),
        doma_toolkit::spacer(),
        main_button(page, scene),
    ])
    .align(Align::Center)
    .gap(6.0)
    .rigid()
}

fn icons(page: &Tailscale, desk: &Desk, cx: &ViewCx) -> View {
    let rows = page.rows(desk);
    Icons::new(DEVICES, rows.len())
        .name("Devices")
        .selection(&page.selection(desk))
        .typing()
        .show(cx, |at| {
            let device = &rows[at];
            picture_cell(picture(device, cx), &device.name, cx)
                .id(device.id.as_str())
                .role(doma_toolkit::Kit::ListItem)
                .name(device.name.as_str())
                .value(device.seen.as_str())
                .with_menu()
                .when(!device.online, View::soft)
        })
        .min_height(0.0)
        .bar_when_needed()
}

/// The device, with a sign on the one that everything goes through.
fn picture(device: &Row, cx: &ViewCx) -> View {
    let size = cx.look().size.icon;
    let picture = icon_as(Icon {
        name: device.icon.into(),
        size,
        temporary: false,
        dims: true,
    })
    .disabled(!device.online);
    // The same two as in the tray.
    let badge = match device.online {
        true => "badge-exit",
        false => "badge-problem",
    };
    match device.used {
        true => stack([picture]).children([icon(badge, size).at(0.0, 0.0)]),
        false => picture,
    }
}

/// The chosen device: what it is, and what can be done with it.
fn pane(page: &Tailscale, desk: &Desk) -> View {
    let Some(device) = page.chosen(desk) else {
        return side_pane("settings.tailscale.pane", "computer", "", [], []);
    };
    let line =
        |id: &str, words: String| paragraph(words).id(format!("settings.tailscale.pane.{id}"));
    let mut lines = Vec::new();
    let what = match (device.key.is_none(), device.system.is_empty()) {
        (true, _) => "This computer".to_owned(),
        (_, false) => device.system.clone(),
        (_, true) => String::new(),
    };
    let owner = page.state().shared() && device.key.is_some();
    let owner = owner.then(|| match device.owner.as_str() {
        "You" => "yours".to_owned(),
        "The network" => "part of the network".to_owned(),
        name => format!("belongs to {name}"),
    });
    let words = [Some(what).filter(|what| !what.is_empty()), owner];
    let words = words.into_iter().flatten().collect::<Vec<_>>().join(", ");
    lines.push(line("what", words));
    if device.key.is_some() {
        let seen = match device.online {
            true if device.used => "Online, used as exit node".to_owned(),
            true => "Online".to_owned(),
            false if device.seen == "Offline" => "Offline".to_owned(),
            false => format!("Last seen {}", crate::words::small(&device.seen)),
        };
        lines.push(line("seen", seen));
    } else if let Some(until) = page.until(desk) {
        lines.push(line("seen", format!("Signed in until {until}")));
    }
    if !device.address.is_empty() {
        lines.push(line("address", device.address.clone()));
    }
    lines.push(gap(9.0));
    let address = !device.address.is_empty();
    let copy = [
        Some(link(COPY_NAME, "Copy name")),
        address.then(|| link(COPY_ADDRESS, "Copy address")),
    ];
    let copy = row(copy.into_iter().flatten()).gap(10.0);
    let links = [
        device.ssh.then_some((SSH, "Open a terminal with SSH")),
        match (device.used, device.offers) {
            (true, _) => Some((USE_EXIT, "Stop using as exit node")),
            (_, true) => Some((USE_EXIT, "Use as exit node")),
            _ => None,
        },
    ];
    let links = links.into_iter().flatten().map(|(id, words)| {
        let about = "An exit node is the device through which everything goes to the internet";
        link(id, words).when(id == USE_EXIT, |link| link.tooltip(about))
    });
    let links = [copy].into_iter().chain(links);
    lines.push(column(links).align(Align::Start).gap(2.0));
    side_pane(
        "settings.tailscale.pane",
        device.icon,
        device.name,
        lines,
        [],
    )
}

/// What this computer is for the others.
pub fn this_computer(page: &Tailscale, desk: &Desk) -> View {
    let choices = [offer(page), incoming(page, desk), incoming_more()];
    let scope = parts::scope("tailscale", &page.scope, desk);
    column(
        [column(choices).gap(8.0)]
            .into_iter()
            .chain(problems(page, desk))
            .chain(scope),
    )
}
