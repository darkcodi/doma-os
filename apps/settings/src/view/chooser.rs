use super::parts;
use crate::chooser::{Chooser, Wanted};
use crate::folders::Folders;
use doma_toolkit::{
    Align, Event, Extent, Kind, List, Part, Role, Selection, View, ViewCx, What, WindowSpec,
    button, column, icon, label, named, row, spacer, text, tool,
};
use std::path::PathBuf;

const LIST: &str = "settings.chooser.list";
const WIDE: f32 = 420.0;
const HIGH: f32 = 290.0;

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
        size: Extent::Fixed(WIDE, HIGH),
        ..WindowSpec::new(key, title, WIDE, HIGH)
    }
}

/// `other` are more buttons, at the left of the usual ones.
pub fn view(chooser: &Chooser, folders: &Folders, other: Vec<View>, cx: &ViewCx) -> View {
    view_beside(chooser, folders, other, None, cx)
}

/// The same with something at the right of the list, such as what the selected file looks like.
pub fn view_beside(
    chooser: &Chooser,
    folders: &Folders,
    other: Vec<View>,
    beside: Option<View>,
    cx: &ViewCx,
) -> View {
    let look = cx.look();
    let file = match chooser.wanted {
        Wanted::Picture => "image",
        Wanted::Sound => "music",
        Wanted::Key => "key",
        Wanted::File | Wanted::Folder => "file",
    };
    let at = chooser
        .selected()
        .and_then(|path| chooser.entries().iter().position(|e| e.path == path));
    let list = List::new(LIST, chooser.entries().len())
        .name(match chooser.wanted {
            Wanted::Folder => "Folders",
            _ => "Files",
        })
        .selection(&Selection::maybe(at))
        .show(cx, |at| {
            let entry = &chooser.entries()[at];
            let picture = match chooser.wanted {
                _ if entry.folder => "folder",
                Wanted::File => doma_permission_windows::words::place_icon(&entry.name, false),
                _ => file,
            };
            named(picture, entry.name.as_str(), false)
                .id(format!("settings.chooser.item.{}", entry.name))
                .role(if entry.folder {
                    Role::Folder
                } else {
                    Role::File
                })
                .name(entry.name.as_str())
        })
        .surface(Part::Sunk)
        .bar_when_needed()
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
    let list = match beside {
        Some(beside) => row([list, beside]).gap(10.0).align(Align::Stretch).grow(),
        None => list,
    };
    let more = chooser
        .note()
        .filter(|_| !chooser.entries().is_empty())
        .map(|note| parts::words("settings.chooser.note", note).soft());
    column(
        [
            row([
                // As high as the field, so that the words of both stand on one line.
                text("Look in").height(look.size.field.height),
                row([
                    icon("folder-open", 16.0),
                    label("settings.chooser.folder", folders.short(chooser.folder()))
                        .cut_middle()
                        .grow(),
                ])
                .gap(4.0)
                .surface(Part::Field)
                .height(look.size.field.height)
                .paddings(0.0, 5.0, 0.0, 4.0)
                .grow(),
                tool("settings.chooser.up", "up")
                    .tip("Up")
                    .enabled(chooser.can_go_up())
                    .shortcut("Alt+Up"),
            ])
            .gap(8.0)
            .rigid(),
            list,
        ]
        .into_iter()
        .chain(more)
        .chain([row(other.into_iter().chain([
            spacer(),
            button("settings.chooser.choose", "Choose")
                .on_return()
                .enabled(chooser.taken().is_some()),
            button("settings.chooser.cancel", "Cancel").on_escape(),
        ]))
        .gap(look.size.button.between)
        .rigid()]),
    )
    .gap(8.0)
    .padding(10.0)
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
        ("settings.chooser.choose", What::Activate) => chooser.take().map(Done::Choose),
        ("settings.chooser.up", What::Activate) => Some(Done::Up),
        ("settings.chooser.cancel", What::Activate) | ("", What::Close) => Some(Done::Close),
        _ => None,
    }
}
