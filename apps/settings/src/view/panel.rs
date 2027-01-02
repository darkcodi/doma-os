//! What Control Panel looks like: its window, after Explorer's, and the window of a page, after the properties of a file. What
//! is in it is in [`crate::panel`].

use super::parts;
use crate::desk::Desk;
use crate::page::AnyPage;
use crate::panel::{self, GROUPS, ITEMS, Item, Opens, Shape, State, Where};
use doma_toolkit::{
    Align, Column, Columns, Control, Group, GroupBox, IconView, Icons, Kit, Len, List, Look, Menu,
    MenuItem, Part, Selection, Type, View, ViewCx, address_bar, button, column, icon_cell, label,
    link, menu_bar_with_logo, named, paragraph, row, scroll, side_pane, spacer, stack, status_bar,
    tabs, text, text_field, tool, tool_bar, tool_line,
};
use std::rc::Rc;

/// The icons.
pub const LIST: &str = "settings.pages";
pub const FOUND: &str = "settings.found";
pub const ADDRESS: &str = "settings.address";
pub const WORDS: &str = "settings.search.words";
/// The tabs of a page in a window of its own.
pub const SHEET: &str = "settings.sheet";

/// The window with the icons.
pub fn main(state: &State, desk: &Desk, cx: &ViewCx) -> View {
    // The field is in there. Otherwise, a narrow window has no room for it.
    let has_pane =
        state.at == Where::Search || cx.window_size().0 >= cx.look().size.panel.pane_least;
    let content = match &state.at {
        Where::Search => found(state, cx),
        Where::Home => icons(state, cx),
    };
    let [above, beside] = cx.look().size.settings.padding;
    let trouble = parts::trouble(desk).map(|line| line.paddings(above, beside, above, beside));
    let known = desk.uncommitted().is_some();
    let commit = parts::uncommitted(desk).unwrap_or_else(|| {
        let words = if known { "Everything is committed" } else { "" };
        label("settings.committed", words)
    });
    column(
        [
            menu_bar_with_logo(menus(state)),
            tools(state),
            address_bar(ADDRESS, "settings", state.address()),
            row(has_pane.then(|| pane(state, cx)))
                .child(content)
                .surface(Part::Sunk)
                .align(Align::Stretch)
                .min_height(0.0)
                .grow()
                .name(panel::HOME),
        ]
        .into_iter()
        .chain(trouble)
        .chain([status_bar([
            label("settings.status", status(state)),
            commit,
        ])]),
    )
}

fn status(state: &State) -> String {
    match &state.at {
        Where::Search if state.words.trim().is_empty() => String::new(),
        Where::Search => match state.hits().len() {
            1 => "1 result".into(),
            count => format!("{count} results"),
        },
        Where::Home => format!("{} items", ITEMS.len()),
    }
}

fn menus(state: &State) -> Vec<Menu> {
    let home = state.at == Where::Home;
    let file = [
        MenuItem::new("settings.open", "Open")
            .keys("Alt+O")
            .enabled(state.has_icons() && state.selected.is_some())
            .bold(),
        MenuItem::line(),
        MenuItem::new("settings.close", "Close").keys("Alt+W"),
    ];
    let mut view = views(state);
    view.extend([
        MenuItem::line(),
        MenuItem::submenu(
            "settings.go",
            "Go to",
            [
                MenuItem::new("settings.go.back", "Back")
                    .keys("Alt+Left")
                    .enabled(!state.back.is_empty()),
                MenuItem::new("settings.go.forward", "Forward")
                    .keys("Alt+Right")
                    .enabled(!state.forward.is_empty()),
                MenuItem::new("settings.go.up", "Up")
                    .keys("Alt+Up")
                    .enabled(!home),
            ],
        ),
    ]);
    let tools = [
        MenuItem::new("settings.go.search", "Search…").keys("Alt+F"),
        MenuItem::line(),
        MenuItem::new("settings.changes.menu", "Your changes…"),
    ];
    vec![
        Menu::new("settings.menu.file", "File", file),
        Menu::new("settings.menu.view", "View", view),
        Menu::new("settings.menu.tools", "Tools", tools),
        Menu::help("settings"),
    ]
}

/// The menu of a control in the window with the icons.
pub fn menu(state: &State, id: &str) -> Vec<MenuItem> {
    match id {
        "settings.views" => views(state),
        "settings.address.guess" => pages_that_fit(state),
        "settings.address.drop" => {
            let home = MenuItem::new("settings.go.home", panel::HOME).icon("settings");
            let items = ITEMS.iter();
            let items = items.map(|item| MenuItem::new(item.id(), item.name).icon(item.icon));
            [home].into_iter().chain(items).collect()
        }
        _ if state.selected.is_some() => vec![MenuItem::new("settings.open", "Open").bold()],
        _ => views(state),
    }
}

/// The ways to show the icons, also behind the last tool.
fn views(state: &State) -> Vec<MenuItem> {
    let one = |(shape, id, name): (Shape, &str, &str)| {
        MenuItem::new(format!("settings.view.{id}"), name)
            .chosen(state.shape == shape)
            .enabled(state.has_icons())
    };
    Shape::ALL.into_iter().map(one).collect()
}

fn tools(state: &State) -> View {
    tool_bar([
        tool("settings.back", "back")
            .words("Back")
            .disabled(state.back.is_empty()),
        tool("settings.forward", "forward")
            .tip("Forward")
            .disabled(state.forward.is_empty()),
        tool("settings.up", "up")
            .tip("Up")
            .disabled(state.at == Where::Home),
        tool_line(),
        tool("settings.search", "search")
            .words("Search")
            .on(state.at == Where::Search),
        tool_line(),
        tool("settings.views", "views")
            .tip("Views")
            .only_drop()
            .disabled(!state.has_icons()),
    ])
}

/// The words at the left: about the window, or the item that is selected.
fn pane(state: &State, cx: &ViewCx) -> View {
    if state.at == Where::Search {
        let words = "What are you looking for?";
        let about = [
            text(words),
            text_field(WORDS, state.words.as_str())
                .name(words)
                .first_focus()
                .margins(4.0, 8.0, 14.0, 0.0),
            paragraph("Any word will do, such as wallpaper, password or printer."),
        ];
        let also = [link("settings.search.close", "Close Search")];
        let pane = side_pane("settings.pane", "search", "Search", about, also);
        return scrolled("search", pane, cx);
    }
    let mut about = Vec::new();
    match state.chosen() {
        Some(item) => about.extend([
            // It says the same as the icon, so it is no second thing by that name.
            paragraph(item.name)
                .text(Type::Strong)
                .role(doma_toolkit::Role::None),
            paragraph(item.about),
        ]),
        None => about.push(paragraph("Select an item to see what it is for.")),
    }
    // In a low window, the words are worth more than the ways to other places.
    let others = cx.window_size().1 >= cx.look().size.panel.also_least;
    let also = [("updates", "Doma Update"), ("changes", "Your changes")];
    let also = also
        .into_iter()
        .map(|(app, name)| link(format!("settings.also.{app}"), name))
        .filter(|_| others);
    let pane = side_pane("settings.pane", "settings", panel::HOME, about, also);
    scrolled("home", pane, cx)
}

/// A side pane that fills the height of the window, and scrolls while its words don't fit.
fn scrolled(id: &str, pane: View, cx: &ViewCx) -> View {
    let whole = Len::Part(1.0);
    let pane = pane.width(whole).min_height(whole);
    let id = format!("settings.pane.scroll.{id}");
    column([scroll(id, pane).bar_when_needed()])
        .width(cx.look().size.pane.width)
        .rigid()
}

fn icons(state: &State, cx: &ViewCx) -> View {
    let items = state.items();
    let selection = Selection::maybe(state.row());
    let of = |view: View, item: &Item| {
        view.id(item.id())
            .role(Kit::ListItem)
            .name(item.name)
            .with_menu()
    };
    let view = match state.shape {
        Shape::Details => {
            let columns = Columns::new([
                Column::new("name", "Name", 130.0).unsorted(),
                Column::new("about", "What it is for", 400.0).unsorted(),
            ])
            .fit(cx, LIST);
            let list = List::new(LIST, items.len())
                .name(panel::HOME)
                .columns(&columns)
                .selection(&selection)
                .typing();
            list.show(cx, |at| {
                let item = &items[at];
                let cells = [named(item.icon, item.name, false), text(item.about)];
                of(columns.row(cx, cells), item)
            })
        }
        shape => {
            let view = match shape {
                Shape::Small => IconView::Small,
                Shape::List => IconView::List,
                _ => IconView::Large,
            };
            let icons = Icons::new(LIST, items.len())
                .name(panel::HOME)
                .view(view)
                .selection(&selection)
                .typing();
            let icons = if view == IconView::Large {
                icons.groups(
                    GROUPS
                        .iter()
                        .map(|(name, keys)| Group::titled(*name, keys.len())),
                )
            } else {
                icons
            };
            icons.show(cx, |at| {
                let item = &items[at];
                let cell = match view {
                    IconView::Large => icon_cell(item.icon, item.name, false, cx),
                    _ => named(item.icon, item.name, false),
                };
                of(cell, item)
            })
        }
    };
    view.with_menu().first_focus().bar_when_needed().grow()
}

fn found(state: &State, cx: &ViewCx) -> View {
    let hits = state.hits();
    let columns = Columns::new([
        Column::new("name", "Name", cx.look().size.panel.address).unsorted(),
        Column::new("on", "In", 130.0).unsorted(),
    ])
    .fit(cx, FOUND);
    let list = List::new(FOUND, hits.len())
        .name("Results")
        .columns(&columns)
        .selection(&Selection::maybe(state.hit.filter(|at| *at < hits.len())))
        .show(cx, |at| {
            let hit = hits[at];
            let cells = [named(hit.icon, hit.name, false), text(hit.on)];
            columns
                .row(cx, cells)
                .id(format!("{FOUND}.{at}"))
                .role(Kit::ListItem)
                .name(hit.name)
        })
        .bar_when_needed()
        .grow();
    let words = match (state.words.trim(), hits.is_empty()) {
        ("", _) | (_, false) => return list,
        (words, true) => format!("Nothing is called “{words}”"),
    };
    let note = column([label("settings.found.none", words).soft().wrapped()]).align(Align::Center);
    stack([list, note.pinned(24.0, 48.0, 24.0, Len::Auto)]).grow()
}

/// How large the window of a page is, without its frame.
pub fn sheet_size(page: &str, look: &Look) -> (f32, f32) {
    let all = &look.size.sheets;
    let [width, height] = match page {
        // The tray dialog is as wide as its panels. Its list sets its height.
        "tray-icons" => return (look.size.taskbar.panel_width, 0.0),
        "wifi" => all.wifi,
        "bluetooth" => all.bluetooth,
        "tailscale" => all.tailscale,
        "display" => all.display,
        "power" => all.power,
        "keyboard" => all.keyboard,
        "region" => all.region,
        "security" => all.security,
        "mouse" => all.mouse,
        "sound" => all.sound,
        "volume" => all.volume,
        "time" => all.time,
        "shortcuts" => all.shortcuts,
        "storage" => all.storage,
        "users" => all.users,
        "permissions" => all.permissions,
        "protected-files" => all.protected,
        "default-apps" => all.default_apps,
        _ => all.git,
    };
    let [across, down] = look.size.panel.sheet;
    (width + across, height + down)
}

/// Most pages take effect at once. A dialog with changes to accept has its own buttons.
pub fn sheet(tab: usize, page: &dyn AnyPage, desk: &Desk, cx: &ViewCx) -> View {
    if page.key() == "tray-icons" {
        return page.view_of(0, desk, cx);
    }
    let names = page.tabs(desk);
    let tab = tab.min(names.len().saturating_sub(1));
    let mut content = page.view_of(tab, desk, cx);
    content.children.extend(parts::trouble(desk));
    for part in content.children.iter_mut().skip(1) {
        // The title of a group stands in the gap above it.
        let is_group = |control: &Rc<dyn Control>| control.as_any().is::<GroupBox>();
        if part.control.as_ref().is_some_and(is_group) {
            part.lay.margin[0] = Some(0.0.into());
        }
    }
    let content = content.gap(cx.look().size.settings.gap).grow();
    // That everything is committed is normal, and needs no words here.
    let uncommitted = parts::uncommitted(desk).filter(|_| !page.stands_alone());
    let more = page.foot(desk);
    // A window with several buttons has the room of a dialog around it.
    let is_dialog = !more.is_empty();
    let foot = row(uncommitted
        .into_iter()
        .chain(more)
        .chain([spacer(), button("settings.sheet.close", "Close")]))
    .gap(cx.look().size.button.between)
    .align(Align::Center);
    let [above, beside] = match is_dialog {
        true => [12.0, 12.0],
        false => cx.look().size.sheet.around,
    };
    let content = match names {
        [] if page.stands_alone() => content,
        // As much room as on a tab, without the edge of one.
        [] => content.paddings(5.0, beside, 0.0, beside),
        names => tabs(SHEET, tab, names.iter().copied(), content),
    };
    column([content, foot.margins(above, 0.0, 0.0, 0.0).rigid()])
        .paddings(above, beside, above, beside)
        .min_height(sheet_size(page.key(), cx.look()).1)
}

/// Where a link or an icon leads.
pub fn leads_to(id: &str) -> Option<Opens> {
    let item = match id.strip_prefix("settings.also.") {
        Some(app) => panel::item_of(app),
        None if id == "settings.changes.menu" => panel::item_of("changes"),
        None => ITEMS.iter().find(|item| item.id() == id),
    };
    item.map(|item| item.opens)
}

/// The pages whose names begin with what stands in the address, while somebody types there.
fn pages_that_fit(state: &State) -> Vec<MenuItem> {
    let typed = state.typed.as_deref().unwrap_or_default();
    let typed = typed.rsplit('/').next().unwrap_or_default().trim_start();
    let typed = typed.to_lowercase();
    let begins = |item: &&panel::Item| item.name.to_lowercase().starts_with(&typed);
    let fitting = ITEMS
        .iter()
        .filter(|item| !typed.is_empty() && begins(item));
    fitting
        .map(|item| MenuItem::new(item.id(), item.name).icon(item.icon))
        .collect()
}
