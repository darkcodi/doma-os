//! The look "list": this computer at the top, and the devices with columns below it.

use super::{
    Before, alone, beside, incoming, incoming_more, local_network, main_button, no_devices, offer,
    problems,
};
use crate::desk::Desk;
use crate::pages::tailscale::{
    COPY_ADDRESS, COPY_NAME, DEVICES, EXIT, Row, SIGN_OUT, SSH, Scene, Tailscale,
};
use crate::view::parts;
use doma_toolkit::{
    Align, Choice, Column, Columns, Icon, List, Part, View, ViewCx, button, column, drop_down,
    group, icon, icon_as, label, link, named_with, note, row, spacer, text,
};

/// How wide words in the middle of the page get before they go on in the next line.
const WORDS: f32 = 350.0;

pub fn view(page: &Tailscale, scene: &Scene, desk: &Desk, cx: &ViewCx) -> View {
    let devices = match scene {
        Scene::Connected => devices(page, desk, cx),
        _ => column([no_devices(scene)])
            .paddings(3.0, 6.0, 3.0, 6.0)
            .surface(Part::Sunk)
            .min_height(0.0)
            .grow(),
    };
    let actions = matches!(scene, Scene::Connected).then(|| actions(page, desk));
    let below = alone(page);
    let devices = column([devices].into_iter().chain(below).chain(actions))
        .gap(6.0)
        .min_height(0.0)
        .grow();
    column(
        [head(page, scene, desk)]
            .into_iter()
            .chain(problems(page, desk))
            .chain([devices, exit_node(page, scene), access(page, desk)]),
    )
}

/// In the middle of the page, a little above it.
pub fn before(before: Before) -> View {
    let words = before.words.into_iter().map(|words| {
        words
            .text_center()
            .max_width(WORDS)
            .margins(6.0, 0.0, 0.0, 0.0)
    });
    let content = [
        spacer().share(2.0),
        icon("tailscale", 32.0).disabled(before.pale),
        before.title.margins(9.0, 0.0, 0.0, 0.0),
    ];
    let buttons = row(before.buttons).gap(6.0).margins(16.0, 0.0, 0.0, 0.0);
    let server = before
        .server
        .map(|server| server.margins(16.0, 0.0, 0.0, 0.0));
    let content = content
        .into_iter()
        .chain(words)
        .chain([buttons])
        .chain(server)
        .chain([spacer().share(3.0)]);
    column(content)
        .align(Align::Center)
        .padding(12.0)
        .surface(Part::Sunk)
        .min_height(0.0)
        .grow()
}

/// This computer: its name in the network, how it is, and the button for the other way round.
fn head(page: &Tailscale, scene: &Scene, desk: &Desk) -> View {
    let state = page.state();
    let name = state
        .computer
        .as_ref()
        .map_or("", |computer| &computer.name);
    let mut words = page.status_words(scene);
    if let Some(until) = page.until(desk).filter(|_| *scene == Scene::Connected) {
        words = format!("{words}, until {until}");
    }
    let lines = column([
        label("settings.tailscale.name", name).strong(),
        row([
            label("settings.tailscale.status", words).cut_end(),
            link(SIGN_OUT, "Sign out…").rigid(),
        ])
        .gap(8.0)
        .margins(2.0, 0.0, 0.0, 0.0),
    ])
    .grow();
    row([
        icon("tailscale", 32.0).disabled(*scene != Scene::Connected),
        lines,
        main_button(page, scene),
    ])
    .align(Align::Center)
    .gap(9.0)
    .rigid()
}

fn devices(page: &Tailscale, desk: &Desk, cx: &ViewCx) -> View {
    let rows = page.rows(desk);
    let shared = page.state().shared();
    let owner = shared.then(|| Column::new("owner", "Belongs to", 84.0).unsorted());
    let columns = [Column::growing("name", "Name", 110.0).unsorted()]
        .into_iter()
        .chain(owner)
        .chain([
            Column::new("address", "Address", 100.0).unsorted(),
            Column::new("seen", "Last seen", 106.0).unsorted(),
        ]);
    let columns = Columns::new(columns).fit(cx, DEVICES);
    List::new(DEVICES, rows.len())
        .name("Devices")
        .selection(&page.selection(desk))
        .columns(&columns)
        .typing()
        .menu_on_rows()
        .show(cx, |at| {
            let device = &rows[at];
            let owner = shared.then(|| text(device.owner.as_str()));
            let cells = [named_with(picture(device, cx), device.name.as_str()).cut_end()]
                .into_iter()
                .chain(owner)
                .chain([text(device.address.as_str()), text(device.seen.as_str())]);
            columns
                .row(cx, cells)
                .id(device.id.as_str())
                .name(device.name.as_str())
                .value(device.seen.as_str())
                .with_menu()
                .when(!device.online, View::soft)
        })
        .surface(Part::Sunk)
        .min_height(0.0)
        .bar_when_needed()
}

fn picture(device: &Row, cx: &ViewCx) -> View {
    icon_as(Icon {
        name: device.icon.into(),
        size: cx.look().size.icon_small,
        temporary: false,
        dims: true,
    })
    .disabled(!device.online)
}

fn actions(page: &Tailscale, desk: &Desk) -> View {
    let row = page.chosen(desk);
    let address = row.as_ref().is_some_and(|row| !row.address.is_empty());
    let ssh = row.as_ref().is_some_and(|row| row.ssh);
    beside([
        button(COPY_NAME, "Copy name").enabled(row.is_some()),
        button(COPY_ADDRESS, "Copy address").enabled(address),
        button(SSH, "Open a terminal with SSH").enabled(ssh),
    ])
}

fn exit_node(page: &Tailscale, scene: &Scene) -> View {
    let choices = page.exits();
    let chosen = choices
        .iter()
        .position(|one| one.key.as_deref() == page.exit());
    let nobody = choices.len() == 1;
    let choices = choices.iter().enumerate().map(|(at, one)| {
        Choice::new(one.words.as_str()).id(format!(
            "{EXIT}.{}",
            if at == 0 { "none" } else { &one.words }
        ))
    });
    let about = match nobody {
        true if *scene != Scene::Connected => "Connect to choose one",
        true => "None of your devices offers itself as one",
        false => "Everything goes to the internet through it",
    };
    group(
        "settings.tailscale.exit",
        "Exit node",
        [
            row([
                drop_down(EXIT, chosen, choices)
                    .name("Exit node")
                    .disabled(nobody)
                    .width(150.0),
                note(about).align_self(Align::Center).grow(),
            ])
            .gap(8.0),
            local_network(page),
            offer(page),
        ],
    )
    .gap(6.0)
}

fn access(page: &Tailscale, desk: &Desk) -> View {
    let scope = parts::scope("tailscale", &page.scope, desk);
    let inside = [incoming(page, desk), incoming_more()]
        .into_iter()
        .chain(scope);
    group("settings.tailscale.access", "This computer", inside).gap(6.0)
}
