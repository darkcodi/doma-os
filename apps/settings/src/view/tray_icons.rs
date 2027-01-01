//! The heading and buttons stay put while the list of signs scrolls.

use super::parts;
use crate::desk::Desk;
use crate::page::Cx;
use crate::pages::tray_icons::{Msg, TrayIcons};
use doma_taskbar::model::{apps::Icon, tray::Picture};
use doma_taskbar::tray_icons::{Place, Row};
use doma_toolkit::{
    Event, Fit, Part, Type, Value, View, ViewCx, What, button, column, drop_down, icon, image, row,
    scroll, spacer, text,
};

const DEFAULTS: &str = "settings.tray-icons.defaults";
const OK: &str = "settings.tray-icons.ok";
const CHOICE: &str = "settings.tray-icons.choice.";
const PLACES: [(Place, &str); 3] = [
    (Place::Tray, "In the tray"),
    (Place::Arrow, "Behind the arrow"),
    (Place::Hidden, "Hidden"),
];

pub fn view(page: &TrayIcons, desk: &Desk, cx: &ViewCx) -> View {
    let s = &cx.look().size;
    let ready = page.ready(desk);
    let side = s.list.padding;
    let field = s.settings.label * 2.0 - side * 2.0;
    let head = |words: &str| {
        row([text(words).text(Type::Control)])
            .height(s.list.header)
            .paddings(0.0, side, 0.0, side)
            .surface(Part::HeaderCell)
    };
    let headings = row([
        head("Icon").grow(),
        head("Where to show it")
            .width(field + 2.0 * side + s.scroll.width)
            .rigid(),
    ])
    .surface(Part::Header)
    .rigid();
    let line = |item: Row| {
        let small = s.icon_small;
        let picture = match item.picture {
            Picture::Icon(Icon::Look(name)) => icon(name, small),
            _ => match page.pictures.get(&item.key) {
                Some(picture) => image(picture.clone(), Fit::Whole).size(small, small),
                None => icon("app", small),
            },
        };
        let selected = PLACES.iter().position(|&(place, _)| place == item.place);
        let choose = drop_down(
            format!("{CHOICE}{}", item.key),
            selected,
            PLACES.map(|(_, words)| words),
        )
        .name(&item.name)
        .width(field)
        .enabled(ready)
        .rigid();
        row([
            picture.rigid(),
            text(&item.name)
                .text(Type::Control)
                .tooltip(item.name)
                .min_width(0.0)
                .grow(),
            choose,
        ])
        .height(s.field.height)
        .gap(s.settings.label_gap[1])
        .rigid()
    };
    let rows = column(page.rows(desk).into_iter().map(line))
        .gap(s.field.padding)
        .paddings(side, side, side, s.settings.padding[1]);
    // Eight rows fit at once, even with a long list of apps.
    let height = 8.0 * (s.field.height + s.field.padding) + side;
    let list = column([
        headings,
        scroll("settings.tray-icons.list", rows)
            .height(height)
            .rigid(),
    ])
    .surface(Part::Sunk)
    .padding(s.list.gap)
    .rigid();
    let actions = row([
        button(DEFAULTS, "Restore Defaults").enabled(ready),
        spacer(),
        button(OK, "OK").on_return().enabled(ready),
        button("settings.sheet.close", "Cancel")
            .on_escape()
            .disabled(page.saving),
    ])
    .gap(s.button.between)
    .rigid();
    let intro = text("Choose where each icon appears.")
        .text(Type::Control)
        .rigid();
    column(
        [intro, list]
            .into_iter()
            .chain(parts::trouble(desk))
            .chain([actions]),
    )
    .padding(s.sheet.page)
    .gap(s.button.padding)
}

pub fn event(page: &mut TrayIcons, event: &Event, desk: &Desk, cx: &mut Cx<Msg>) {
    match (event.id.as_str(), &event.what) {
        (DEFAULTS, What::Activate) => page.defaults(desk),
        (OK, What::Activate) => page.accept(desk, cx),
        (id, What::Change(Value::Choice(at))) => {
            if let Some(key) = id.strip_prefix(CHOICE)
                && let Some(&(place, _)) = PLACES.get(*at)
            {
                page.choose(key, place);
            }
        }
        _ => {}
    }
}
