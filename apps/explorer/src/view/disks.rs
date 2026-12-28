//! My Computer: each disk with a bar that says how full it is, and the words about the one that is selected.
//!
//! What this window looks like is all in here.

use super::folder::LIST;
use super::lists::{Parts, item, or_note, selection};
use crate::disk::drives::Drive;
use crate::model::{COMPUTER, Explorer, Fullness};
use crate::words;
use doma_toolkit::*;
use std::collections::BTreeSet;

pub fn view(files: &Explorer, rows: &BTreeSet<usize>, cx: &ViewCx) -> Parts {
    let all: Vec<&Drive> = files.disks().collect();
    let list = match files.habits().disks_as_details {
        true => details(files, &all, rows, cx),
        false => tiles(files, &all, rows, cx),
    };
    let nothing = all.is_empty().then_some("There is no disk to show");
    let chosen = rows.first().and_then(|row| all.get(*row));
    let about = match chosen {
        _ if all.is_empty() => Vec::new(),
        None => vec![paragraph("Select a disk to see more about it.")],
        Some(drive) => about(files, drive),
    };
    let status = words::selected(rows.iter().filter(|row| **row < all.len()).map(|_| None));
    let status = status.unwrap_or_else(|| words::items(all.len() as u64));
    (about, or_note(list, "explorer.empty", nothing), status)
}

/// The icon of a disk. The one with Doma has the houses on it, and one that is locked a padlock.
pub fn picture(drive: &Drive, dims: bool, cx: &ViewCx) -> View {
    let sizes = &cx.look().size;
    let one = |name: &str, size| {
        icon_as(Icon {
            name: name.into(),
            size,
            temporary: false,
            dims,
        })
    };
    let sign = match drive.locked {
        true => Some("lock"),
        false => drive.is_local().then_some("doma"),
    };
    let at = sizes.icon - sizes.icon_small + 1.0;
    let sign = sign.map(|name| one(name, sizes.icon_small).at(at, at));
    stack([one(drive.icon, sizes.icon)])
        .children(sign)
        .size(sizes.icon, sizes.icon)
        .rigid()
}

fn bar(full: Fullness) -> View {
    fullness("", "How full it is", full.used(), full.all)
}

/// What stands where the bar would be, for a disk whose files nobody can see yet.
fn closed(drive: &Drive) -> &'static str {
    match (&drive.mounted, drive.locked) {
        (Some(_), _) => "",
        (None, true) => "Locked",
        (None, false) => "Not open",
    }
}

fn tiles(files: &Explorer, all: &[&Drive], rows: &BTreeSet<usize>, cx: &ViewCx) -> View {
    Icons::new(LIST, all.len())
        .name(COMPUTER)
        .view(IconView::Tiles)
        .selection(&selection(rows))
        .files()
        .show(cx, |at| {
            let drive = all[at];
            let name = drive.title();
            let full = files.fullness(drive);
            let words = match full {
                Some(full) => format!(
                    "{} used, {} free",
                    words::size(full.used()),
                    words::size(full.free)
                ),
                None if drive.locked => "Locked with a password".into(),
                None if drive.mounted.is_none() => {
                    format!("{}, not open yet", words::size(drive.size))
                }
                None => String::new(),
            };
            let below = full
                .map(|full| bar(full).margins(3.0, 0.0, 3.0, 0.0))
                .into_iter()
                .chain([text(words).soft()]);
            let view = tile(picture(drive, true, cx), &name, below, cx);
            item(view, format!("explorer.item.{name}"), true, &name)
        })
}

fn details(files: &Explorer, all: &[&Drive], rows: &BTreeSet<usize>, cx: &ViewCx) -> View {
    let columns = [
        Column::growing("name", "Name", 100.0),
        Column::new("type", "Type", 90.0),
        Column::new("full", "How full", 84.0),
        Column::new("used", "Used", 60.0).right(),
        Column::new("free", "Free", 60.0).right(),
        Column::new("size", "Size", 60.0).right(),
    ];
    let columns = Columns::new(columns.map(Column::unsorted))
        .restored(&files.habits().disk_columns)
        .fit(cx, LIST);
    List::new(LIST, all.len())
        .name(COMPUTER)
        .selection(&selection(rows))
        .files()
        .columns(&columns)
        .show(cx, |at| {
            let drive = all[at];
            let name = drive.title();
            let full = files.fullness(drive);
            let size = |bytes: Option<u64>| text(bytes.map(words::size).unwrap_or_default());
            let cells = [
                named(drive.icon, name.as_str(), false),
                text(drive.kind()),
                match full {
                    Some(full) => row([bar(full).grow()]).align(Align::Center),
                    None => text(closed(drive)),
                },
                size(full.map(Fullness::used)),
                size(full.map(|full| full.free)),
                size(whole(drive, full)),
            ];
            let view = columns.row(cx, cells);
            item(view, format!("explorer.item.{name}"), true, &name)
        })
}

/// How large it is. What there is room for counts, and until somebody knows that, the size of the disk.
fn whole(drive: &Drive, full: Option<Fullness>) -> Option<u64> {
    let size = full.map_or(drive.size, |full| full.all);
    Some(size).filter(|size| *size > 0)
}

/// What the pane says about a disk, and what can be done with it.
fn about(files: &Explorer, drive: &Drive) -> Vec<View> {
    let mut lines = vec![
        paragraph(drive.title()).text(Type::Strong).role(Role::None),
        paragraph(drive.kind()),
    ];
    let size = whole(drive, files.fullness(drive));
    lines.extend(size.map(|size| paragraph(format!("Size: {}", words::size(size)))));
    if !drive.maker.is_empty() {
        lines.push(paragraph(drive.maker.as_str()));
    }
    let words = match (&drive.mounted, drive.locked) {
        _ if drive.is_local() => "Doma, your apps and your files are on it.",
        (None, true) => "It is encrypted. Open it with its password.",
        (None, false) if drive.windows => "Open it to see its files.",
        (None, false) => "Open it to see what is on it.",
        (Some(_), _) if drive.is_built_in() => "",
        (Some(_), _) => "Eject it before you take it out.",
    };
    let windows = if drive.windows {
        "Windows is on it."
    } else {
        ""
    };
    let sharing = match files.sharing(drive) {
        others if others.is_empty() => String::new(),
        others => format!("It shares a disk with {}.", words::names(&others)),
    };
    let words = [windows, words, sharing.as_str()];
    let words: Vec<&str> = words.into_iter().filter(|part| !part.is_empty()).collect();
    if !words.is_empty() {
        let words = words.join(" ");
        lines.extend([gap(8.0), paragraph(words)]);
    }
    lines.push(gap(8.0));
    if !drive.is_built_in() && drive.mounted.is_some() {
        lines.push(link(format!("explorer.pane.eject.{}", drive.id), "Eject"));
    }
    lines.push(link("explorer.pane.properties", "Properties"));
    lines
}
