use super::parts;
use crate::desk::Desk;
use crate::page::Cx;
use crate::pages::services::{Service, Services};
use doma_toolkit::{
    Align, Event, Part, Value, View, What, check_box_with, column, icon, label, link, row, text,
};

const TAILSCALE: &str = "settings.service.tailscale.page";

pub fn view(page: &Services, desk: &Desk) -> View {
    let switches = page.list(desk);
    // Few enough to fit into the smallest window.
    let list = column(switches.iter().map(line))
        .surface(Part::Sunk)
        .paddings(5.0, 8.0, 5.0, 8.0)
        .clip()
        .grow();
    let about = "What runs in the background. Switching one on or off needs a short build.";
    column(
        [parts::words("", about).rigid(), list]
            .into_iter()
            .chain(parts::scope("svc", &page.scope, desk)),
    )
}

fn line(service: &Service) -> View {
    let id = format!("settings.service.{}", service.id);
    // Where there isn't enough room, what it is about ends in dots.
    let words = column([text(service.name).strong(), text(service.about).soft()]).grow();
    let words = row([icon(service.icon, 32.0), words]).gap(8.0);
    let here = service
        .only_here
        .then_some((".only-here", parts::ONLY_HERE));
    let notes = [here, service.note.map(|note| (".note", note))];
    let notes = notes.into_iter().flatten().map(|(ending, words)| {
        let line = label(format!("{id}{ending}"), words);
        line.text_right()
    });
    // Its sign-in and its devices have a page of their own.
    let page = (service.id == "tailscale").then(|| link(TAILSCALE, "Tailscale settings"));
    let page = page.map(|link| link.align_self(Align::End));
    let notes = column(notes.chain(page)).rigid();
    let switch = check_box_with(id, service.name, words, service.on.unwrap_or(false))
        .disabled(service.on.is_none())
        .profile_key(service.key)
        .align(Align::Center)
        .grow();
    row([switch, notes]).gap(9.0).height(44.0).rigid()
}

pub fn event(page: &mut Services, event: &Event, desk: &Desk, cx: &mut Cx<()>) {
    let id = event.id.as_str();
    if let Some(reach) = parts::scope_choice(id, &event.what) {
        return page.choose(reach);
    }
    match &event.what {
        What::Change(Value::Bool(_)) => {
            if let Some(service) = id.strip_prefix("settings.service.") {
                page.toggle(service, desk, cx);
            }
        }
        What::Activate if id == TAILSCALE => {
            cx.open("settings", vec!["doma:settings/tailscale".into()]);
        }
        What::Activate if id == "settings.same-as-others" => page.scope.same_as_others(desk, cx),
        _ => {}
    }
}
