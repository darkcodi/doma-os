//! What is in the computer, in the Trash, and in what was cleared away.

use super::folder::{LIST, icon_of, picture};
use crate::disk::trash::Trashed;
use crate::home::shown;
use crate::kinds::{Kind, kind_of};
use crate::model::{COMPUTER, ClearedList, Explorer, Node, Place, TrashList};
use crate::words::{self, Now};
use doma_toolkit::*;
use std::collections::BTreeSet;

/// What the pane says, what is there, and the left end of the status bar.
type Parts = (Vec<View>, View, String);

fn selection(rows: &BTreeSet<usize>) -> Selection {
    rows.iter().copied().collect()
}

fn item(view: View, id: String, folder: bool, name: &str) -> View {
    view.id(id)
        .role(if folder { Role::Folder } else { Role::File })
        .name(name)
        .with_menu()
}

/// The list, or words where it would be.
fn or_note(list: View, id: &str, words: Option<&str>) -> View {
    let list = list.with_menu().first_focus().bar_when_needed();
    let Some(words) = words else { return list };
    let note = column([label(id, words).soft().wrapped()]).align(Align::Center);
    stack([list, note.pinned(24.0, 48.0, 24.0, Len::Auto)]).grow()
}

pub fn computer(files: &Explorer, rows: &BTreeSet<usize>, cx: &ViewCx) -> Parts {
    let all = files.in_computer();
    let list = Icons::new(LIST, all.len())
        .name(COMPUTER)
        .selection(&selection(rows))
        .files()
        .show(cx, |at| {
            let node = &all[at];
            let name = files.name_of_node(node);
            let cell = icon_cell(files.icon_of_node(node), &name, false, cx);
            item(cell, format!("explorer.item.{name}"), true, &name)
        });
    let chosen = rows.iter().find_map(|row| all.get(*row));
    let about = match chosen {
        None => vec![paragraph("Select an item to see more about it.")],
        Some(node) => {
            let name = paragraph(files.name_of_node(node))
                .text(Type::Strong)
                .role(Role::None);
            let what = match node {
                Node::Place(Place::Trash) => "What you have deleted. It can be put back.",
                Node::Place(Place::Folder(folder)) if files.home().is_home(folder) => {
                    "Your own files and folders."
                }
                Node::Drive(_) => "A drive. Open it to see what is on it.",
                Node::Place(_) => "A drive. Eject it before you take it out.",
            };
            vec![name, paragraph(what)]
        }
    };
    let status = words::selected(rows.iter().filter(|row| **row < all.len()).map(|_| None));
    let status = status.unwrap_or_else(|| words::items(all.len() as u64));
    (about, or_note(list, "", None), status)
}

pub fn trash(files: &Explorer, list: &TrashList, cx: &ViewCx) -> Parts {
    let columns = [
        Column::new("name", "Name", 176.0),
        Column::new("from", "From", 120.0),
        Column::new("size", "Size", 64.0).right(),
        Column::new("type", "Type", 72.0),
        Column::new("deleted", "Deleted", 120.0),
    ];
    let columns = Columns::new(columns.map(Column::unsorted)).fit(cx, "trash.list");
    let items = match &list.items {
        Some(Ok(items)) => items.as_slice(),
        _ => &[],
    };
    let now = Now(cx.now().clone());
    let rows = List::new("trash.list", items.len())
        .name("Trash")
        .selection(&selection(&list.selected))
        .many()
        .columns(&columns)
        .show(cx, |at| {
            let one = &items[at];
            let name = shown(one.from.file_name().unwrap_or(&one.file));
            let from = one.from.parent().map(|folder| files.home().title(folder));
            let size = match one.folder {
                true => String::new(),
                false => words::size(one.size),
            };
            let deleted = one.deleted.parse::<jiff::civil::DateTime>().ok();
            let deleted =
                deleted.and_then(|time| cx.now().time_zone().to_zoned_datetime(time).ok());
            let deleted = deleted.map(|time| now.moment(time.timestamp().as_second()));
            let icon = Icon {
                name: icon_of(one.kind).into(),
                size: cx.look().size.icon_small,
                temporary: false,
                dims: true,
            };
            let row = columns.row(
                cx,
                [
                    named_with(picture(icon, one.link), name.as_str()),
                    text(from.unwrap_or_default()),
                    text(size),
                    text(one.kind.words()),
                    text(deleted.unwrap_or_default()),
                ],
            );
            item(row, format!("trash.item.{at}"), one.folder, &name)
        });
    let note = match &list.items {
        None => None,
        Some(Err(why)) => Some(why.as_str()),
        Some(Ok(items)) if items.is_empty() => Some("The Trash is empty"),
        Some(Ok(_)) => None,
    };
    let mut about = vec![paragraph(match list.count() {
        0 => "What you delete comes here, and can be put back.",
        _ => "What you have deleted. Select something to put it back where it was.",
    })];
    if !list.busy && list.count() > 0 {
        about.push(gap(16.0));
        if !list.selected.is_empty() {
            about.push(link("trash.put-back", "Put back"));
        }
        about.push(link("trash.empty", "Empty the Trash"));
    }
    let size = |one: &Trashed| (!one.folder).then_some(one.size);
    let chosen = list.selected.iter().filter_map(|at| items.get(*at));
    let status = words::selected(chosen.map(size));
    let status = status.unwrap_or_else(|| label_count(list.count(), &list.items));
    (about, or_note(rows, "trash.note", note), status)
}

fn label_count<T>(count: usize, items: &Option<Result<T, String>>) -> String {
    match items {
        Some(Ok(_)) => words::items(count as u64),
        _ => String::new(),
    }
}

pub fn cleared(files: &Explorer, list: &ClearedList, cx: &ViewCx) -> Parts {
    let columns = [
        Column::new("name", "Name", 220.0),
        Column::new("size", "Size", 64.0).right(),
        Column::new("cleared", "Cleared away", 100.0),
        Column::new("until", "Erased in", 100.0),
    ];
    let columns = Columns::new(columns.map(Column::unsorted)).fit(cx, "cleared.list");
    let items = match &list.items {
        Some(Ok(items)) => items.as_slice(),
        _ => &[],
    };
    let now = Now(cx.now().clone());
    let rows = List::new("cleared.list", items.len())
        .name("Cleared away")
        .selection(&selection(&list.selected))
        .many()
        .columns(&columns)
        .show(cx, |at| {
            let one = &items[at];
            let path = one.path.strip_prefix("~/").unwrap_or(&one.path);
            let name = path.rsplit('/').next().unwrap_or(path);
            let kind = if one.folder {
                Kind::Folder
            } else {
                kind_of(name, false)
            };
            let time = |text: &str| text.parse::<jiff::Timestamp>().ok();
            let row = columns.row(
                cx,
                [
                    named(icon_of(kind), path, true),
                    text(words::size(one.size)),
                    text(time(&one.cleared).map_or(String::new(), |t| now.just_day(t))),
                    text(time(&one.until).map_or(String::new(), |t| now.until(t))),
                ],
            );
            item(row, format!("cleared.item.{at}"), one.folder, path)
        });
    let note = match &list.items {
        None => Some("Looking for them"),
        Some(Err(why)) => Some(why.as_str()),
        Some(Ok(items)) if items.is_empty() => Some("Nothing was cleared away"),
        Some(Ok(_)) => None,
    };
    let days = words::counted(u64::from(files.cleared_days()), "day", "days");
    let mut about = vec![
        paragraph(format!(
            "Temporary files from before the last restarts. They stay on the disk for {days}, and then they are erased."
        ))
        .id("cleared.about"),
        gap(16.0),
    ];
    if !list.busy && !list.selected.is_empty() {
        about.push(link("cleared.restore", "Bring back"));
        about.push(link("cleared.erase", "Erase now"));
    }
    about.push(link("cleared.settings", "How long they stay…"));
    let count = list.items.as_ref().and_then(|items| items.as_ref().ok());
    let chosen = list.selected.iter().filter_map(|at| items.get(*at));
    let status = words::selected(chosen.map(|one| Some(one.size)));
    let status = status.unwrap_or_else(|| label_count(count.map_or(0, Vec::len), &list.items));
    (about, or_note(rows, "cleared.note", note), status)
}
