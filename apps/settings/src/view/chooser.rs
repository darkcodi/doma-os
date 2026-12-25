use super::parts;
use crate::chooser::{Chooser, Wanted};
use crate::folders::Folders;
use doma_toolkit::{
    Event, Extent, Kind, List, Part, Role, Selection, View, ViewCx, What, WindowSpec, button,
    column, icon, icon_button, label, row, spacer, text,
};
use std::path::PathBuf;

const LIST: &str = "settings.chooser.list";

/// What a click in the chooser means for the page that has it.
pub enum Done {
    Close,
    Up,
    /// Opens a folder, or takes a file.
    Choose(PathBuf),
}

pub fn window(key: &str, title: &str, parent: &str) -> WindowSpec {
    WindowSpec {
        kind: Kind::Dialog {
            parent: parent.into(),
        },
        size: Extent::Fixed(420.0, 330.0),
        ..WindowSpec::new(key, title, 420.0, 330.0)
    }
}

/// `other` are more buttons, at the left of the usual ones.
pub fn view(chooser: &Chooser, folders: &Folders, other: Vec<View>, cx: &ViewCx) -> View {
    let look = cx.look();
    let file = match chooser.wanted {
        Wanted::Picture => "image",
        Wanted::Key => "key",
    };
    let at = chooser
        .selected()
        .and_then(|path| chooser.entries().iter().position(|e| e.path == path));
    let list = List::new(LIST, chooser.entries().len())
        .name("Files")
        .selection(&Selection::maybe(at))
        .show(cx, |at| {
            let entry = &chooser.entries()[at];
            let picture = if entry.folder { "folder" } else { file };
            row([
                icon(picture, look.size.icon_small),
                text(entry.name.as_str()).cut_middle().grow(),
            ])
            .gap(look.size.list.gap)
            .paddings(
                0.0,
                look.size.list.item_padding,
                0.0,
                look.size.list.item_padding,
            )
            .id(format!("settings.chooser.item.{}", entry.name))
            .role(if entry.folder {
                Role::Folder
            } else {
                Role::File
            })
            .name(entry.name.as_str())
        })
        .surface(Part::Sunk)
        .first_focus();
    let list = match chooser.note() {
        Some(note) if chooser.entries().is_empty() => {
            column([label("settings.chooser.note", note).wrapped().soft()])
                .padding(10.0)
                .surface(Part::Sunk)
                .grow()
        }
        _ => list,
    };
    let more = chooser
        .note()
        .filter(|_| !chooser.entries().is_empty())
        .map(|note| parts::words("settings.chooser.note", note).soft());
    column(
        [
            row([
                icon_button("settings.chooser.up", "folder-open", "Up")
                    .enabled(chooser.can_go_up())
                    .shortcut("Alt+Up"),
                label("settings.chooser.folder", folders.short(chooser.folder()))
                    .cut_middle()
                    .grow(),
            ])
            .gap(9.0)
            .rigid(),
            list,
        ]
        .into_iter()
        .chain(more)
        .chain([row(other.into_iter().chain([
            spacer(),
            button("settings.chooser.cancel", "Cancel").on_escape(),
            button("settings.chooser.choose", "Choose")
                .on_return()
                .enabled(at.is_some()),
        ]))
        .gap(look.size.button.between)
        .paddings(2.0, look.size.window.grip, 0.0, 0.0)
        .rigid()]),
    )
    .gap(9.0)
    .padding(11.0)
}

/// Follows a click in the chooser. What the page has to do itself comes back.
pub fn event(chooser: Option<&mut Chooser>, event: &Event) -> Option<Done> {
    let chooser = chooser?;
    let path = |at: usize| chooser.entries().get(at).map(|e| e.path.clone());
    match (event.id.as_str(), &event.what) {
        (LIST, What::Select(selection)) => {
            if let Some(path) = selection.single().and_then(path) {
                chooser.select(&path);
            }
            None
        }
        (LIST, What::Open(at)) => path(*at).map(Done::Choose),
        ("settings.chooser.choose", What::Activate) => {
            chooser.selected().map(|path| Done::Choose(path.to_owned()))
        }
        ("settings.chooser.up", What::Activate) => Some(Done::Up),
        ("settings.chooser.cancel", What::Activate) | ("", What::Close) => Some(Done::Close),
        _ => None,
    }
}
