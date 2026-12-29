//! The window of Explorer: its bars, the pane or the tree at the left, and what is where it is.

use std::hash::{DefaultHasher, Hash, Hasher};

use super::disks;
use super::folder::{self, Drawing};
use super::lists;
use crate::model::{AppIcon, Explorer, Item, Node, Place, Show, Window};
use doma_taskbar::pictures::Pictures;
use doma_toolkit::*;

/// The ID of the address.
pub const ADDRESS: &str = "explorer.address";
/// The ID of the tree of folders.
pub const TREE: &str = "explorer.tree";
/// The ID of the line between the tree and the files.
pub const SPLIT: &str = "explorer.split";
/// How high a window is that has room for all of the pane.
const PANE_WHOLE: f32 = 340.0;
/// The field of the pane that searches.
pub const SEARCH: &str = "explorer.search.words";

/// What a window is drawn with besides the model.
pub struct Extra<'a> {
    pub selection: &'a Selection,
    pub small: &'a Thumbnails,
    /// The icons of apps that aren't part of Doma.
    pub pictures: &'a Pictures,
    pub logo: folder::ModelLogo<'a>,
    /// How wide the tree is, if somebody has pulled it.
    pub split: Option<f32>,
}

/// The icon of an app: one of the look, or its own once that has been read.
pub fn app_icon(name: &AppIcon, size: f32, pictures: &Pictures) -> View {
    match name {
        AppIcon::Look(name) => icon(name.as_str(), size),
        AppIcon::File(path) => match pictures.get(path) {
            Some(picture) => image(picture, Fit::Whole).size(size, size).rigid(),
            None => icon("app", size),
        },
    }
}

pub fn menu_item(item: Item, pictures: &Pictures) -> MenuItem {
    if item.is_line() {
        return MenuItem::line();
    }
    let mut new = match item.inside.is_empty() {
        true => MenuItem::new(item.id, item.text),
        false => {
            let inside = item.inside.into_iter();
            let inside = inside.map(|item| menu_item(item, pictures));
            MenuItem::submenu(item.id, item.text, inside)
        }
    };
    new = new.disabled(item.off);
    if !item.keys.is_empty() {
        new = new.keys(item.keys);
    }
    new = match (item.ticked, item.one_of) {
        (Some(chosen), true) => new.chosen(chosen),
        (Some(ticked), false) => new.checked(ticked),
        (None, _) => new,
    };
    if let Some(icon) = item.icon {
        new = new.icon(icon);
    }
    new = match &item.app {
        Some(AppIcon::Look(name)) => new.icon(name.as_str()),
        Some(AppIcon::File(path)) => match pictures.get(path) {
            Some(picture) => new.picture(picture),
            None => new.icon("app"),
        },
        None => new,
    };
    if item.bold { new.bold() } else { new }
}

pub fn window(files: &Explorer, shown: &Window, extra: &Extra, cx: &ViewCx) -> View {
    let key = shown.key.as_str();
    let Some(place) = shown.place() else {
        return View::new();
    };
    let frame = files.frame(key);
    let (about, content, status) = match &shown.what {
        Show::Folder(open) => {
            let drawing = Drawing {
                files,
                folder: open,
                selection: extra.selection,
                renaming: frame.renaming.as_ref(),
                small: extra.small,
                logo: extra.logo,
            };
            let about = folder::about(files, open, extra.small, cx);
            (about, drawing.view(cx), open.status())
        }
        Show::Computer(rows) => disks::view(files, rows, cx),
        Show::Trash(list) => lists::trash(files, list, extra.logo, cx),
        Show::Cleared(list) => lists::cleared(files, list, extra.logo, cx),
        _ => return View::new(),
    };
    let pane = if frame.search.is_some() {
        vec![scrolled(search(files, key, &place), "search", cx)]
    } else if frame.tree {
        let width = extra.split.unwrap_or(cx.look().size.pane.folders);
        vec![
            folder_pane("explorer.tree-pane", "Folders", tree(files, key, TREE, cx)).width(width),
            splitter(SPLIT, width, 100.0..=400.0),
        ]
    } else {
        // In a low window, the words are worth more than the ways to other places.
        let also = cx.window_size().1 >= PANE_WHOLE;
        let item = (extra.selection.single(), extra.selection.len());
        vec![scrolled(
            pane(files, &place, about, also),
            (&place, item),
            cx,
        )]
    };
    column([
        menu_bar_with_logo(
            files
                .menus(key)
                .into_iter()
                .map(|menu| {
                    let items = menu.items.into_iter();
                    let items = items.map(|item| menu_item(item, extra.pictures));
                    Menu::new(menu.id, menu.title, items)
                })
                .chain([Menu::help("explorer")]),
        ),
        tools(files, shown, &place, cx),
        address_bar(
            ADDRESS,
            files.icon_of_place(&place),
            match &frame.address {
                Some(typed) => typed.clone(),
                None => files.address_of(&place),
            },
        ),
        row(pane)
            .child(content.grow())
            .align(Align::Stretch)
            .surface(Part::Sunk)
            .grow(),
        status_bar([
            label("explorer.status", status),
            label(
                "explorer.free",
                files
                    .free_at(key)
                    .map(|bytes| format!("{} free", crate::words::size(bytes)))
                    .unwrap_or_default(),
            )
            .width(104.0),
            row([icon("computer", 16.0), text("This computer")])
                .gap(4.0)
                .width(136.0),
        ]),
    ])
}

fn tools(files: &Explorer, shown: &Window, place: &Place, cx: &ViewCx) -> View {
    let frame = files.frame(&shown.key);
    let (undo, can_undo) = files.undo_words();
    let none = match &shown.what {
        Show::Folder(folder) => folder.chosen().is_empty(),
        _ => true,
    };
    let searches = frame.search.is_some();
    // Keep every tool within reach at the smallest window size.
    let folders = tool("explorer.folders", "folders");
    let folders = if cx.window_size().0 < cx.look().size.tool.explorer_labels {
        folders.tip("Folders")
    } else {
        folders.words("Folders")
    };
    tool_bar([
        tool("explorer.back", "back")
            .words("Back")
            .with_drop()
            .disabled(frame.behind().next().is_none()),
        tool("explorer.forward", "forward")
            .tip("Forward")
            .disabled(frame.ahead().next().is_none()),
        tool("explorer.up", "up")
            .tip("Up")
            .disabled(files.above(place).is_none()),
        tool("explorer.home", "home").tip("Home"),
        tool_line(),
        tool("explorer.search", "search")
            .words("Search")
            .on(searches),
        folders.on(frame.tree && !searches),
        tool_line(),
        tool("explorer.copy-to", "copy")
            .tip("Copy to")
            .disabled(none),
        tool("explorer.move-to", "move")
            .tip("Move to")
            .disabled(none),
        tool("explorer.delete", "delete")
            .tip("Move to Trash")
            .disabled(none),
        tool("explorer.undo", "undo").tip(undo).disabled(!can_undo),
        tool_line(),
        tool("explorer.views", "views")
            .tip("Views")
            .only_drop()
            .disabled(!matches!(shown.what, Show::Folder(_) | Show::Computer(_))),
    ])
}

fn pane(files: &Explorer, place: &Place, about: Vec<View>, others: bool) -> View {
    let downloads = files.home().path().join("Downloads");
    let projects = files.home().path().join("Projects");
    let also = |id: &str, to: Place| {
        let name = files.name_of_place(&to);
        // Nobody needs a way to where they are.
        (others && to != *place).then(|| link(id, name))
    };
    let last = match place {
        Place::Computer => others.then(|| link("explorer.control-panel", "Control Panel")),
        _ => also("explorer.to.:trash", Place::Trash),
    };
    side_pane(
        "explorer.pane",
        files.icon_of_place(place),
        files.name_of_place(place),
        about,
        [
            also("explorer.to.~/Downloads", Place::Folder(downloads)),
            also("explorer.to.~/Projects", Place::Folder(projects)),
            last,
        ]
        .into_iter()
        .flatten(),
    )
}

/// A side pane that fills the height of the window, and scrolls while its words don't fit. `about` is whatever it speaks of:
/// something else begins at its top.
fn scrolled(pane: View, about: impl Hash, cx: &ViewCx) -> View {
    let mut hasher = DefaultHasher::new();
    about.hash(&mut hasher);
    let id = format!("explorer.pane.scroll.{:x}", hasher.finish());
    let whole = Len::Part(1.0);
    let pane = pane.width(whole).min_height(whole);
    column([scroll(id, pane).bar_when_needed()])
        .width(cx.look().size.pane.width)
        .rigid()
}

/// The pane that asks for a name, and the way back out of it.
fn search(files: &Explorer, key: &str, place: &Place) -> View {
    let words = files.frame(key).search.as_ref();
    let words = words.map(|search| search.words.clone()).unwrap_or_default();
    let empty = words.trim().is_empty();
    side_pane(
        "explorer.pane",
        "search",
        "Search",
        [
            text("Part of the name:"),
            text_field(SEARCH, words)
                .name("Part of the name")
                .first_focus()
                .margins(4.0, 8.0, 8.0, 0.0),
            row([button("explorer.search.start", "Search now").disabled(empty)]),
            gap(16.0),
            paragraph(format!(
                "Looks in {} and in all folders below it.",
                files.name_of_place(place)
            )),
        ],
        [link("explorer.search.close", "Close Search")],
    )
}

/// The rows of the tree in a window.
pub fn tree_nodes(files: &Explorer, key: &str) -> (Vec<Node>, Branches) {
    tree_rows(
        files.tree_tops(),
        |node| files.in_node(node),
        |node| files.is_open_node(key, node),
    )
}

/// The tree of folders. What is in it can be opened, and things can be dropped into it.
pub fn tree(files: &Explorer, key: &str, id: &str, cx: &ViewCx) -> View {
    let (rows, branches) = tree_nodes(files, key);
    let at = match files.window(key).map(|window| &window.what) {
        Some(Show::Choose(choose)) => Some(choose.at.clone()),
        _ => files.place(key),
    };
    let here = rows
        .iter()
        .position(|node| matches!(node, Node::Place(place) if Some(place) == at.as_ref()));
    let selection = here.map_or_else(Selection::none, Selection::one);
    List::new(id, rows.len())
        .name("Folders")
        .selection(&selection)
        .tree(&branches)
        .accepts(&[FILES])
        .show(cx, |row| {
            let node = &rows[row];
            let name = match node {
                Node::Place(place) => files.key_of_place(place),
                Node::Drive(drive) => drive.clone(),
            };
            let takes = matches!(node, Node::Place(Place::Folder(_) | Place::Trash));
            named(
                files.icon_of_node(node),
                files.name_of_node(node),
                files.is_temporary_node(node),
            )
            .id(format!("{id}.{name}"))
            .name(files.name_of_node(node))
            .with_menu()
            .when(takes, View::takes_drops)
        })
        .bar_when_needed()
}

/// The small window that asks where something goes.
pub fn choose(files: &Explorer, shown: &Window, cx: &ViewCx) -> View {
    let Show::Choose(choose) = &shown.what else {
        return View::new();
    };
    let names: Vec<String> = choose
        .paths
        .iter()
        .map(|path| crate::home::name_of(path))
        .collect();
    let does = choose.bring.words();
    let words = format!("{does} {} to this folder:", crate::words::those(&names));
    column([
        label("choose.text", words).wrapped(),
        row([tree(files, &shown.key, "choose.tree", cx).first_focus()])
            .align(Align::Stretch)
            .surface(Part::Sunk)
            .height(228.0)
            .margins(8.0, 0.0, 12.0, 0.0),
        buttons([
            button("choose.go", does)
                .on_return()
                .disabled(!choose.can_go()),
            button("choose.cancel", "Cancel").on_escape(),
        ]),
    ])
    .padding(12.0)
}
