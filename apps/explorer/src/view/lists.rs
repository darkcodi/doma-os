//! The windows **Trash** and **Cleared away**.

use super::folder::icon_of;
use crate::home::shown;
use crate::kinds::{Kind, kind_of};
use crate::model::{ClearedList, Explorer, TrashList};
use crate::words::{self, Now};
use doma_toolkit::*;
use std::collections::BTreeSet;

fn selection(rows: &BTreeSet<usize>) -> Selection {
    rows.iter().copied().collect()
}

/// A cell with the space that columns have between them.
fn cell(view: View, cx: &ViewCx) -> View {
    let pad = cx.look().size.list.padding;
    view.paddings(0.0, pad, 0.0, pad)
}

fn name_cell(kind: Kind, name: &str, temporary: bool, cx: &ViewCx) -> View {
    let icon = Icon {
        name: icon_of(kind).into(),
        size: cx.look().size.icon_small,
        temporary,
        dims: false,
    };
    cell(
        row([icon_as(icon).rigid(), text(name).cut_middle().grow()]).gap(6.0),
        cx,
    )
    .grow()
}

/// One line of words where the rows would be.
fn note(id: &str, words: &str) -> View {
    row([label(id, words).soft().wrapped().grow()]).padding(8.0)
}

pub fn trash(files: &Explorer, list: &TrashList, cx: &ViewCx) -> View {
    let head = header([
        cell(text("Name"), cx).grow(),
        cell(text("From"), cx).width(110.0).rigid(),
        cell(text("Size").text_right(), cx).width(80.0).rigid(),
    ]);
    let items = match &list.items {
        Some(Ok(items)) => items.as_slice(),
        _ => &[],
    };
    let rows = List::new("trash.list", items.len())
        .name("Trash")
        .selection(&selection(&list.selected))
        .many()
        .header(head)
        .show(cx, |at| {
            let item = &items[at];
            let name = shown(item.from.file_name().unwrap_or(&item.file));
            let from = item.from.parent().map(|folder| files.home().title(folder));
            let size = match item.items {
                Some(items) => words::items(items),
                None => words::size(item.size),
            };
            row([
                name_cell(item.kind, &name, false, cx),
                cell(text(from.unwrap_or_default()).soft(), cx)
                    .width(110.0)
                    .rigid(),
                cell(text(size).text(Type::Number).soft().text_right(), cx)
                    .width(80.0)
                    .rigid(),
            ])
            .id(format!("trash.item.{at}"))
            .role(if item.folder {
                Role::Folder
            } else {
                Role::File
            })
            .name(name)
        })
        .surface(Part::Kept);
    let words = match &list.items {
        None => Some(""),
        Some(Err(why)) => Some(why.as_str()),
        Some(Ok(items)) if items.is_empty() => Some("The Trash is empty"),
        Some(Ok(_)) => None,
    };
    let body = match words {
        Some(words) => stack([
            rows,
            note("trash.note", words).pinned(0.0, 19.0, 15.0, Len::Auto),
        ])
        .grow(),
        None => rows,
    };
    let count = list.count();
    let foot = row([
        label(
            "trash.count",
            if count > 0 {
                words::items(count as u64)
            } else {
                String::new()
            },
        )
        .soft()
        .grow(),
        button("trash.empty", "Empty the Trash").disabled(count == 0 || list.busy),
        button("trash.put-back", "Put back").disabled(list.selected.is_empty() || list.busy),
    ])
    .surface(Part::Section)
    .gap(cx.look().size.button.between)
    .paddings(9.0, 22.0, 9.0, 10.0)
    .rigid();
    column([body, foot])
}

pub fn cleared(files: &Explorer, list: &ClearedList, cx: &ViewCx) -> View {
    let widths = [70.0, 84.0, 84.0];
    let head = header([
        cell(text("Name"), cx).grow(),
        cell(text("Size").text_right(), cx).width(widths[0]).rigid(),
        cell(text("Cleared"), cx).width(widths[1]).rigid(),
        cell(text("Erased in"), cx).width(widths[2]).rigid(),
    ]);
    let items = match &list.items {
        Some(Ok(items)) => items.as_slice(),
        _ => &[],
    };
    let now = Now(cx.now().clone());
    let rows = List::new("cleared.list", items.len())
        .name("Cleared away")
        .selection(&selection(&list.selected))
        .many()
        .header(head)
        .show(cx, |at| {
            let item = &items[at];
            let path = item.path.strip_prefix("~/").unwrap_or(&item.path);
            let name = path.rsplit('/').next().unwrap_or(path);
            let kind = if item.folder {
                Kind::Folder
            } else {
                kind_of(name, false)
            };
            let time = |text: &str| text.parse::<jiff::Timestamp>().ok();
            row([
                name_cell(kind, path, true, cx),
                cell(
                    text(words::size(item.size))
                        .text(Type::Number)
                        .soft()
                        .text_right(),
                    cx,
                )
                .width(widths[0])
                .rigid(),
                cell(
                    text(time(&item.cleared).map_or(String::new(), |t| now.just_day(t))).soft(),
                    cx,
                )
                .width(widths[1])
                .rigid(),
                cell(
                    text(time(&item.until).map_or(String::new(), |t| now.until(t))).soft(),
                    cx,
                )
                .width(widths[2])
                .rigid(),
            ])
            .id(format!("cleared.item.{at}"))
            .role(if item.folder {
                Role::Folder
            } else {
                Role::File
            })
            .name(path)
        })
        .surface(Part::Temporary);
    let words = match &list.items {
        None => Some("Looking for them"),
        Some(Err(why)) => Some(why.as_str()),
        Some(Ok(items)) if items.is_empty() => Some("Nothing was cleared away"),
        Some(Ok(_)) => None,
    };
    let body = match words {
        Some(words) => stack([
            rows,
            note("cleared.note", words).pinned(0.0, 19.0, 15.0, Len::Auto),
        ])
        .grow(),
        None => rows,
    };
    let days = files.cleared_days();
    let about = format!(
        "Temporary files from earlier boots. They stay on the disk for {}.",
        words::counted(u64::from(days), "day", "days")
    );
    column([
        row([label("cleared.about", about).wrapped().grow()])
            .paddings(8.0, 10.0, 8.0, 10.0)
            .rigid(),
        row([column([body]).surface(Part::Sunk).grow()])
            .align(Align::Stretch)
            .paddings(0.0, 10.0, 0.0, 10.0)
            .grow(),
        row([
            spacer(),
            button("cleared.erase", "Erase now").disabled(list.selected.is_empty() || list.busy),
            button("cleared.restore", "Bring back").disabled(list.selected.is_empty() || list.busy),
        ])
        .gap(cx.look().size.button.between)
        .paddings(10.0, 22.0, 10.0, 10.0)
        .rigid(),
    ])
}
