//! What Control Panel looks like: its window, after Explorer's, and the window of a page, after the properties of a file. What
//! is in it is in [`crate::panel`].

use super::parts;
use crate::desk::Desk;
use crate::page::AnyPage;
use crate::panel::{self, CATEGORIES, Category, ITEMS, Item, Opens, Shape, State, Where};
use doma_toolkit::{
    Align, Column, Columns, Control, Cursor, GroupBox, IconView, Icons, Input, InputCx, Kit, Len,
    List, Look, Menu, MenuItem, Part, Selection, Track, Type, View, ViewCx, What, address_bar,
    button, click, column, gap, grid, icon, icon_cell, label, link, menu_bar_with_logo, named,
    paragraph, row, scroll, side_pane, spacer, stack, status_bar, tabs, text, text_field, tool,
    tool_bar, tool_line,
};
use std::rc::Rc;

/// The icons.
pub const LIST: &str = "settings.pages";
pub const FOUND: &str = "settings.found";
pub const ADDRESS: &str = "settings.address";
pub const WORDS: &str = "settings.search.words";
/// The tabs of a page in a window of its own.
pub const SHEET: &str = "settings.sheet";

/// A picture that does what the words beside it do. The keyboard only stops at the words.
#[derive(Debug, PartialEq)]
struct Beside;

impl Control for Beside {
    fn input(&self, input: &Input, cx: &mut InputCx) -> bool {
        click(input, cx, |cx| cx.tell(What::Activate))
    }

    fn cursor(&self) -> Cursor {
        Cursor::Pointer
    }
}

/// The end of the ID of such a picture. The rest is that of the words.
const PICTURE: &str = ".icon";

/// The ID of a picture without that.
fn of_words(id: &str) -> &str {
    id.strip_suffix(PICTURE).unwrap_or(id)
}

fn picture(id: &str, icon_: &str, size: f32, name: &str) -> View {
    let mut picture = row([icon(icon_, size)]).rigid();
    picture.control = Some(Rc::new(Beside));
    picture
        .id(format!("{id}{PICTURE}"))
        .role(Kit::Image)
        .name(name)
}

/// An icon with a link beside it, and maybe a line below that. All of it leads to the same.
fn leads(id: String, icon: &str, size: f32, name: &str, about: &str, cx: &ViewCx) -> View {
    let picture = picture(&id, icon, size, name);
    let below = (!about.is_empty()).then(|| text(about).soft());
    row([
        picture,
        column([link(id, name)].into_iter().chain(below)).min_width(0.0),
    ])
    .align(Align::Center)
    .gap(cx.look().size.panel.icon_gap)
    .min_width(0.0)
}

/// The window with the categories or the icons.
pub fn main(state: &State, desk: &Desk, cx: &ViewCx) -> View {
    let (name, picture) = state.title();
    // The field is in there. Otherwise, a narrow window has no room for it.
    let has_pane =
        state.at == Where::Search || cx.window_size().0 >= cx.look().size.panel.pane_least;
    let content = match &state.at {
        Where::Search => found(state, cx),
        Where::Category(key) => match panel::category_of(key) {
            Some(category) => self::category(category, cx),
            None => View::new(),
        },
        Where::Home if state.classic => icons(state, cx),
        Where::Home => categories(cx),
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
            address_bar(ADDRESS, picture, state.address()),
            row(has_pane.then(|| pane(state, cx)))
                .child(content)
                .surface(Part::Sunk)
                .align(Align::Stretch)
                .min_height(0.0)
                .grow()
                .name(name),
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
        Where::Category(_) => "Pick a task or an icon".into(),
        Where::Home if state.classic => format!("{} items", ITEMS.len()),
        Where::Home => format!("{} categories", CATEGORIES.len()),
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
        MenuItem::new("settings.view.category", "Category View").chosen(!state.classic),
        MenuItem::new("settings.view.classic", "Classic View").chosen(state.classic),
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

/// The menu of a control in the window with the categories or the icons.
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
    let (id, words) = match state.classic {
        true => ("settings.view.category", "Switch to Category View"),
        false => ("settings.view.classic", "Switch to Classic View"),
    };
    let change = row([icon("settings", 16.0), link(id, words)])
        .align(Align::Center)
        .gap(5.0);
    let mut about = vec![change, gap(14.0)];
    if state.by_category() {
        about.push(paragraph(
            "What this computer does, and how it looks. Pick a category at the right.",
        ));
    } else if state.has_icons() {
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

/// All of them in two columns.
fn categories(cx: &ViewCx) -> View {
    let sizes = &cx.look().size.panel;
    let cells = CATEGORIES.iter().map(|category| {
        let id = format!("settings.category.{}", category.key);
        leads(
            id,
            category.icon,
            sizes.category,
            category.name,
            category.about,
            cx,
        )
    });
    let two = cx.window_size().0 >= sizes.pane_least;
    let columns = vec![Track::Share(1.0, 0.0.into()); if two { 2 } else { 1 }];
    body(
        "settings.categories",
        [
            text("Pick a category")
                .text(Type::Heading)
                .role(Kit::Heading),
            grid(columns, cells)
                .gap(sizes.cells[0])
                .line_gap(sizes.cells[1])
                .margins(sizes.below_heading, 0.0, 0.0, 0.0),
        ],
        cx,
    )
}

/// One of them: links for what one may want to do, and the icons.
fn category(category: &Category, cx: &ViewCx) -> View {
    let sizes = &cx.look().size.panel;
    let title = row([
        icon(category.icon, 32.0),
        text(category.name)
            .text(Type::Heading)
            .role(Kit::Heading)
            .min_width(0.0),
    ])
    .align(Align::Center)
    .gap(sizes.icon_gap);
    let tasks = category.tasks.iter().enumerate().map(|(at, (words, _))| {
        let id = format!("settings.task.{at}");
        row([picture(&id, "go", 16.0, words), link(id, *words)])
            .align(Align::Center)
            .gap(7.0)
    });
    let items = category
        .items
        .iter()
        .filter_map(|key| panel::item_of(key))
        .map(|item| leads(item.id(), item.icon, 32.0, item.name, "", cx).width(sizes.item));
    let heading = |words: &str| text(words).text(Type::Title).role(Kit::Heading);
    body(
        "settings.category",
        [
            title,
            heading("Pick a task").margins(sizes.below_heading, 0.0, 8.0, 0.0),
            column(tasks).gap(sizes.task),
            heading("or pick an icon").margins(22.0, 0.0, 10.0, 0.0),
            row(items).wrap().line_gap(8.0),
        ],
        cx,
    )
}

fn body(id: &str, parts: impl IntoIterator<Item = View>, cx: &ViewCx) -> View {
    let [top, right, bottom, left] = cx.look().size.panel.body;
    let whole = column(parts).paddings(top, right, bottom, left);
    scroll(id, whole).bar_when_needed().grow()
}

fn icons(state: &State, cx: &ViewCx) -> View {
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
            let list = List::new(LIST, ITEMS.len())
                .name(panel::HOME)
                .columns(&columns)
                .selection(&selection)
                .typing();
            list.show(cx, |at| {
                let item = &ITEMS[at];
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
            let icons = Icons::new(LIST, ITEMS.len())
                .name(panel::HOME)
                .view(view)
                .selection(&selection)
                .typing();
            icons.show(cx, |at| {
                let item = &ITEMS[at];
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
        "wifi" => all.wifi,
        "bluetooth" => all.bluetooth,
        "tailscale" => all.tailscale,
        "display" => all.display,
        "power" => all.power,
        "keyboard" => all.keyboard,
        "region" => all.region,
        "mouse" => all.mouse,
        "sound" => all.sound,
        "volume" => all.volume,
        "time" => all.time,
        "shortcuts" => all.shortcuts,
        "services" => all.services,
        "storage" => all.storage,
        "computers" => all.computers,
        "users" => all.users,
        _ => all.git,
    };
    let [across, down] = look.size.panel.sheet;
    (width + across, height + down)
}

/// The window of a page, like the properties of a file. What is changed counts at once, so there is only one button.
pub fn sheet(tab: usize, page: &dyn AnyPage, desk: &Desk, cx: &ViewCx) -> View {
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
    let foot = row(uncommitted
        .into_iter()
        .chain([spacer(), button("settings.sheet.close", "Close")]))
    .align(Align::Center);
    let [above, beside] = cx.look().size.sheet.around;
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
pub fn leads_to(state: &State, id: &str) -> Option<Opens> {
    let id = of_words(id);
    if let Some(at) = id.strip_prefix("settings.task.") {
        let Where::Category(key) = &state.at else {
            return None;
        };
        let task = panel::category_of(key)?
            .tasks
            .get(at.parse::<usize>().ok()?)?;
        return Some(task.1);
    }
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

/// The category that a link or its picture stands for.
pub fn category_named(id: &str) -> Option<&'static Category> {
    panel::category_of(of_words(id).strip_prefix("settings.category.")?)
}
