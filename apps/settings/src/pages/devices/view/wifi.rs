//! The page Wi-Fi as it looks.

use doma_toolkit::{
    Column, Columns, Event, Kit, List, Paint, Part, Selection, Type, Value, View, ViewCx, What,
    button, check_box, column, form, group, label, line, named, named_with, note, paragraph,
    password_field, row, switch, text, text_field,
};

use super::{foot, inner_gap, instead};
use crate::page::Cx;
use crate::pages::devices::wifi::{self, Details, Row, Wifi};
use crate::pages::devices::wifi_page::{Msg, WifiPage};
use crate::pages::devices::{Body, Password};
use crate::view::parts::warning;

/// How wide the field for the password is.
const PASSWORD: f32 = 200.0;

pub(crate) fn view(page: &WifiPage, cx: &ViewCx) -> View {
    let model = &page.model;
    let on = model.switched();
    let networks = match model.body() {
        Body::Rows(rows) => networks(&rows, model.is_dimmed(), cx),
        Body::Words { text, again } => instead(
            "settings.wifi.state",
            text,
            again.then_some(wifi::AGAIN),
            cx,
        ),
    };
    let trouble = model.trouble();
    let content = [
        Some(switch(wifi::ON, "Wi-Fi", on.on).enabled(on.enabled)),
        Some(networks),
        model
            .offers_hidden()
            .then(|| row([button(wifi::HIDDEN, "Hidden network…")])),
        trouble.map(|text| warning(wifi::TROUBLE, text)),
        model.details().map(|details| box_of(details, model, cx)),
    ];
    column(content.into_iter().flatten())
}

fn box_of(details: Details, model: &Wifi, cx: &ViewCx) -> View {
    let facts = (!details.facts.is_empty()).then(|| {
        form(details.facts.into_iter().map(|(name, value)| {
            let id = format!("settings.wifi.{}", name.to_lowercase());
            line(text(name), label(id, value).text(Type::Number))
        }))
    });
    let words = details
        .text
        .map(|words| paragraph(words).id("settings.wifi.about").role(Kit::Label));
    let password = details.password.then(|| {
        let field = |id, value: &str| text_field(id, value).width(PASSWORD);
        let password = password_field(wifi::PASSWORD, model.password().reveal());
        let lines = [
            details
                .name
                .map(|name| line("Name", field(wifi::NAME, &name))),
            details
                .user
                .map(|user| line("User name", field(wifi::USER, &user))),
            Some(line("Password", password.width(PASSWORD))),
        ];
        form(lines.into_iter().flatten())
    });
    let include = details.include.map(|include| {
        let words = "Include the password in my repository, always encrypted";
        let sizes = &cx.look().size.check;
        let below = note("Your other computers then connect by themselves.");
        column([
            check_box(wifi::INCLUDE, words, include.on)
                .enabled(include.enabled)
                .profile_key(format!("wifi.{}", details.title)),
            below.paddings(0.0, 0.0, 0.0, sizes.size + sizes.gap),
        ])
    });
    let mend = details.mend;
    let trouble = details.trouble.map(|text| {
        let mend = mend.map(|own| button(own.id, own.text));
        row([warning(wifi::TROUBLE, &text).grow()]
            .into_iter()
            .chain(mend))
        .gap(inner_gap(cx))
    });
    let foot = foot(details.buttons);
    let content = [facts, words, password, include, trouble, Some(foot)];
    group(
        "settings.wifi.network",
        details.title,
        content.into_iter().flatten(),
    )
    .gap(inner_gap(cx))
}

/// Does what a click or a key asks for.
pub(crate) fn event(page: &mut WifiPage, event: &Event, cx: &mut Cx<Msg>) {
    match (event.id.as_str(), &event.what) {
        (wifi::ON, What::Change(Value::Bool(on))) => page.act(cx, |wifi| wifi.switch(*on)),
        (wifi::NETWORKS, What::Select(selection)) => {
            if let Some(row) = selection.single() {
                page.model.select(row);
            }
        }
        (wifi::NETWORKS, What::Open(row)) => {
            page.model.select(*row);
            let wants_password = page.model.details().is_some_and(|details| details.password);
            if wants_password && page.model.password().is_empty() {
                let user = page
                    .model
                    .details()
                    .is_some_and(|details| details.user.is_some());
                cx.focus(if user { wifi::USER } else { wifi::PASSWORD });
            } else {
                page.act(cx, Wifi::connect);
            }
        }
        (wifi::PASSWORD, What::Change(Value::Text(text))) => {
            page.model.type_password(Password::new(text.as_str()));
        }
        (wifi::NAME, What::Change(Value::Text(name))) => page.model.type_name(name),
        (wifi::USER, What::Change(Value::Text(user))) => page.model.type_user(user),
        (wifi::HIDDEN, What::Activate) => {
            page.model.toggle_hidden();
            if !page.model.offers_hidden() {
                cx.focus(wifi::NAME);
            }
        }
        (wifi::PASSWORD | wifi::NAME | wifi::USER, What::Submit)
        | (wifi::CONNECT, What::Activate) => {
            page.act(cx, Wifi::connect);
        }
        (wifi::INCLUDE, What::Change(Value::Bool(on))) => page.act(cx, |wifi| wifi.include(*on)),
        (wifi::DISCONNECT, What::Activate) => page.act(cx, Wifi::disconnect),
        (wifi::FORGET, What::Activate) => page.act(cx, Wifi::forget),
        (wifi::RECOVERY_KEY, What::Activate) => page.act(cx, Wifi::make_recovery_key),
        (wifi::AGAIN, What::Activate) => page.again(cx),
        _ => {}
    }
}

fn networks(rows: &[Row], dimmed: bool, cx: &ViewCx) -> View {
    let selected = rows.iter().position(|row| row.selected);
    let columns = Columns::new([
        Column::growing("name", "Network", 160.0).unsorted(),
        Column::new("status", "Status", 150.0).unsorted(),
    ])
    .fit(cx, wifi::NETWORKS);
    List::new(wifi::NETWORKS, rows.len())
        .name("Networks")
        .selection(&Selection::maybe(selected))
        .columns(&columns)
        .show(cx, |at| {
            let network = &rows[at];
            // The same sign as in the tray. Its place is there without a signal, too, so that the names are below each other.
            let name = match network.waves {
                Some(waves) => named(format!("tray-wifi-{waves}"), network.name.as_str(), false),
                None => named_with(View::new().width(16.0), network.name.as_str()),
            };
            let cells = [name.cut_end(), text(network.status)];
            columns
                .row(cx, cells)
                .id(network.id.as_str())
                .name(network.name.as_str())
                .value(network.status)
                .when(dimmed && !network.selected, |view| view.ink(Paint::InkOff))
        })
        .surface(Part::Sunk)
        .bar_when_needed()
}
