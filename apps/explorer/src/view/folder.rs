//! A folder's window: menus, the files on their ground, and the status line.

use super::field::{Field, own_form};
use super::places::{CellSizes, Group, Places, RowSizes, Zone};
use crate::disk::read::Entry;
use crate::kinds::Kind;
use crate::model::{Explorer, Folder, Ground, Item, Reading, Row, Sort};
use crate::words::Now;
use doma_toolkit::*;

/// The ID of the files in a folder's window.
pub const LIST: &str = "explorer.list";

/// The name of the icon for a kind of file.
pub fn icon_of(kind: Kind) -> &'static str {
    match kind {
        Kind::Folder => "folder",
        Kind::Text => "text",
        Kind::Settings => "toml",
        Kind::Image => "image",
        Kind::Video => "video",
        Kind::Audio => "audio",
        Kind::Table => "table",
        Kind::Pdf => "pdf",
        Kind::Document => "document",
        Kind::Slides => "slides",
        Kind::Model => "model",
        Kind::Archive => "archive",
        Kind::Key => "key-file",
        Kind::Font => "font",
        Kind::Program => "program",
        Kind::Disk => "disk-image",
        Kind::Other => "file",
    }
}

/// Which columns there is room for, and how wide they are.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Columns {
    kept: Option<f32>,
    repository: Option<f32>,
    size: Option<f32>,
    changed: Option<f32>,
}

impl Columns {
    /// The name never gets less than its share. In a narrow window, the columns go from the right. Where there is room for
    /// it, `Kept with Documents` shows to its end: which folder it is, is what the column is for.
    fn for_width(width: f32, kept_with: &str, look: &Look) -> Columns {
        let sizes = &look.size.files;
        let mut left = width - sizes.name_min;
        let mut take = |wide: f32| {
            left -= wide;
            (left >= 0.0).then_some(wide)
        };
        let kept = take(sizes.kept);
        let repository = kept.and_then(|_| take(sizes.repository));
        let size = repository.and_then(|_| take(sizes.size));
        let changed = size.and_then(|_| take(sizes.changed));
        let longer = letters(kept_with) - letters("Kept with Projects");
        let kept = kept.map(|kept| kept + longer.clamp(0.0, left.max(0.0)));
        Columns {
            kept,
            repository,
            size,
            changed,
        }
    }
}

/// About how wide a text is, in the font of the interface. The design made room for the words `Kept with Projects`, so only
/// the difference to them counts.
fn letters(text: &str) -> f32 {
    let wide = |letter: char| match letter {
        'i' | 'j' | 'l' | 'f' | '.' | ',' | ':' | '\'' | '(' | ')' | ' ' => 4.0,
        't' | 'r' | '-' => 5.0,
        'm' | 'M' | 'W' | '@' => 12.0,
        'w' => 10.0,
        'P' => 8.0,
        'A'..='Z' => 9.0,
        // Chinese, Japanese and Korean signs are square.
        '\u{2e80}'..='\u{ffef}' => 13.0,
        's' | 'c' | 'e' | 'k' | 'a' | 'v' | 'y' | 'z' | 'x' => 7.0,
        _ => 8.0,
    };
    text.chars().map(wide).sum()
}

/// Everything in a folder's window.
pub fn window(files: &Explorer, folder: &Folder, selection: &Selection, cx: &ViewCx) -> View {
    let menus = files
        .menus(folder)
        .into_iter()
        .map(|menu| Menu::new(menu.id, menu.title, menu.items.into_iter().map(menu_item)));
    column([
        menu_bar(menus.chain([Menu::window("explorer")])),
        content(files, folder, selection, cx),
        status(files, folder, cx),
    ])
}

pub fn menu_item(item: Item) -> MenuItem {
    if item.is_line() {
        return MenuItem::line();
    }
    let mut new = MenuItem::new(item.id, item.text).disabled(item.off);
    if !item.keys.is_empty() {
        new = new.keys(item.keys);
    }
    if let Some(ticked) = item.ticked {
        new = new.checked(ticked);
    }
    new
}

fn content(files: &Explorer, folder: &Folder, selection: &Selection, cx: &ViewCx) -> View {
    let say = |id: &str, words: &str| {
        // Nothing to select, but the ground still opens its menu.
        stack([
            View::new().surface(Part::Kept).grow(),
            row([label(id, words).soft().wrapped()])
                .justify(Justify::Center)
                .padding(24.0),
        ])
        .grow()
    };
    match &folder.reading {
        Reading::Failed(why) => {
            return stack([column([
                label("explorer.problem", why.as_str()).wrapped(),
                button("explorer.try-again", "Try again"),
            ])
            .align(Align::Center)
            .justify(Justify::Center)
            .gap(12.0)
            .padding(24.0)])
            .surface(Part::Kept)
            .grow();
        }
        Reading::Slow if folder.entries.is_empty() => {
            return say("explorer.reading", "Still reading this folder");
        }
        _ => {}
    }
    let now = Now(cx.now().clone());
    if folder.look.icons {
        icons(files, folder, selection, &now, cx)
    } else {
        list(files, folder, selection, &now, cx)
    }
}

fn groups(folder: &Folder) -> Vec<Group> {
    let zones = folder.zones.iter();
    zones
        .map(|zone| (zone.ground, zone.ledge.is_some(), zone.items.len()))
        .collect()
}

/// The item with this number, counted through all zones.
fn entry_at(folder: &Folder, mut item: usize) -> Option<&Entry> {
    for zone in &folder.zones {
        if let Some(at) = zone.items.get(item) {
            return folder.entries.get(*at);
        }
        item -= zone.items.len();
    }
    None
}

fn field(folder: &Folder, selection: &Selection, places: Places) -> Field {
    Field {
        folders: folder.shown().map(|entry| entry.folder).collect(),
        free: matches!(places, Places::Cells { .. }),
        still: false,
        selection: selection.clone(),
        places,
        own: own_form(LIST, &folder.path),
    }
}

/// Puts the field around its ground, so that it scrolls.
fn scrolling(field: Field, name: String, header: Option<View>, zones: Vec<View>) -> View {
    let count = field.places.count();
    let empty = (count == 0).then(|| {
        row([label("explorer.empty", "This folder is empty").soft()])
            .justify(Justify::Center)
            .pinned(0.0, 48.0, 0.0, Len::Auto)
    });
    // At least as high as what shows, so that the last ground reaches the bottom.
    let mut ground = column(zones).share(1.0).children(empty);
    ground.lay.shrink = Some(0.0);
    let mut view = View::of(LIST, Kit::List, field)
        .name(name)
        .children(header.map(View::sticky))
        .child(ground)
        .with_menu()
        .first_focus()
        .grow();
    view.scroll = Some(Scroll {
        down: true,
        grip: true,
        ..Scroll::default()
    });
    view
}

fn ground_name(ground: Ground) -> &'static str {
    match ground {
        Ground::Kept => "kept",
        Ground::Temporary => "temporary",
        Ground::Plain => "plain",
    }
}

/// The ground of a zone, with its ledge.
fn ground(
    zone: &Zone,
    words: Option<&(&'static str, String)>,
    whole: bool,
    last: bool,
    cx: &ViewCx,
) -> View {
    let sizes = &cx.look().size.files;
    let part = match zone.ground {
        Ground::Kept => Part::Kept,
        Ground::Temporary => Part::Temporary,
        Ground::Plain => Part::Kept,
    };
    let ledge = words.map(|(title, meaning)| {
        let words = |text: View| text.surface(Part::LedgeLabel).paddings(0.0, 4.0, 0.0, 4.0);
        let line = if whole { 0.0 } else { sizes.kept_line };
        let height = if whole {
            sizes.ledge_whole
        } else {
            sizes.kept_line + sizes.ledge
        };
        View::of("", Role::None, Ledge { whole })
            .children([
                words(text(*title).text(Type::SmallStrong)).rigid(),
                spacer(),
                words(text(meaning.as_str()).text(Type::Small)),
            ])
            .paddings(line, 4.0, 0.0, 7.0)
            .height(height)
            .rigid()
    });
    let zone_id = format!("explorer.zone.{}", ground_name(zone.ground));
    let view = column(ledge)
        .surface(part)
        .id(zone_id)
        .role(Kit::Group)
        .name(match zone.ground {
            Ground::Kept => "Kept",
            Ground::Temporary => "Temporary",
            Ground::Plain => "Files",
        });
    let mut view = if last { view.share(1.0) } else { view };
    view.lay.min_height = Some(logical(zone.bottom - zone.top, cx));
    view.lay.shrink = Some(0.0);
    view
}

/// Lengths that were worked out in whole pixels, for the layout.
fn logical(px: i32, cx: &ViewCx) -> Len {
    Len::Px(px as f32 / cx.scale())
}

// As a list.

fn row_sizes(cx: &ViewCx) -> RowSizes {
    let sizes = &cx.look().size.files;
    RowSizes {
        row: cx.px(cx.look().size.row),
        ledge: cx.px(sizes.kept_line) + cx.px(sizes.ledge),
        ledge_whole: cx.px(sizes.ledge_whole),
        below_kept: cx.px(sizes.kept_below),
        below_temporary: cx.px(sizes.temporary_below),
    }
}

fn list(files: &Explorer, folder: &Folder, selection: &Selection, now: &Now, cx: &ViewCx) -> View {
    let places = Places::rows(&groups(folder), &row_sizes(cx));
    let width = cx.window_size().0 - cx.look().size.scroll.width;
    let columns = Columns::for_width(width, &folder.most().words(), cx.look());
    let visible = cx.visible(LIST);
    let height = cx.px(cx.look().size.row).max(1);
    let zones = places.zones().to_vec();
    let mut views = Vec::new();
    for (at, zone) in zones.iter().enumerate() {
        // Only rows that show exist. The others are one empty box above and one below.
        let from = ((visible.start - zone.inside) / height).clamp(0, zone.count as i32) as usize;
        let to = ((visible.end - zone.inside).max(0) as usize)
            .div_ceil(height as usize)
            .clamp(from, zone.count);
        let rows = (from..to).filter_map(|n| {
            let entry = entry_at(folder, zone.first + n)?;
            let row = files.row(folder, entry, now);
            Some(list_row(
                &row,
                &columns,
                selection.contains(zone.first + n),
                cx,
            ))
        });
        let above = View::new()
            .height(logical(from as i32 * height, cx))
            .rigid();
        views.push(
            ground(
                zone,
                folder.zones[at].ledge.as_ref(),
                zones.len() == 1,
                at + 1 == zones.len(),
                cx,
            )
            .child(above)
            .children(rows),
        );
    }
    let head = header_row(folder, &columns, cx);
    scrolling(
        field(folder, selection, places),
        files.home().title(&folder.path),
        Some(head),
        views,
    )
}

fn header_row(folder: &Folder, columns: &Columns, cx: &ViewCx) -> View {
    let pad = cx.look().size.list.padding;
    let cell = |sort: Sort, id: &str, words: &str, right: bool| {
        // The usual order needs no mark.
        let marked = folder.look.sort == sort && (sort != Sort::Name || folder.look.backwards);
        let mark = marked.then(|| glyph(if folder.look.backwards { "up" } else { "down" }).rigid());
        let mut parts = vec![text(words)];
        parts.extend(mark);
        if right {
            parts.insert(0, spacer());
        }
        row(parts)
            .gap(5.0)
            .paddings(0.0, pad, 0.0, pad)
            .id(format!("explorer.sort.{id}"))
            .role(Kit::ColumnHeader)
            .name(words)
            .clickable()
    };
    let mut cells = vec![cell(Sort::Name, "name", "Name", false).grow()];
    let mut add = |width: Option<f32>, sort, id, words, right| {
        if let Some(width) = width {
            cells.push(cell(sort, id, words, right).width(width).rigid());
        }
    };
    add(
        columns.kept,
        Sort::AfterRestart,
        "after-restart",
        "After restart",
        false,
    );
    add(
        columns.repository,
        Sort::Repository,
        "repository",
        "Repository",
        false,
    );
    add(columns.size, Sort::Size, "size", "Size", true);
    add(columns.changed, Sort::Changed, "changed", "Changed", false);
    header(cells)
}

/// The small square that says at a glance whether something stays.
pub fn peg(value: &str, selected: bool, cx: &ViewCx) -> Option<View> {
    let part = match value {
        "persistent" => Part::PegKept,
        "inherited" => Part::PegKeptWith,
        "temporary" => Part::PegTemporary,
        _ => return None,
    };
    let size = cx.look().size.files.peg;
    Some(
        View::new()
            .surface(part)
            .selected(selected)
            .size(size, size)
            .rigid(),
    )
}

fn list_row(row_: &Row, columns: &Columns, selected: bool, cx: &ViewCx) -> View {
    let sizes = &cx.look().size.files;
    let pad = cx.look().size.list.padding;
    let name = row([
        icon_as(Icon {
            name: icon_of(row_.kind).into(),
            size: cx.look().size.icon_small,
            temporary: row_.temporary,
            dims: false,
        })
        .rigid(),
        text(row_.name.as_str())
            .cut_middle()
            .grow()
            .when(row_.cut || row_.broken, View::soft),
    ])
    .gap(sizes.icon_gap)
    .paddings(0.0, pad, 0.0, cx.look().size.list.item_padding)
    .grow();
    let mut cells = vec![name];
    if let Some(width) = columns.kept {
        let cell = match row_.percent {
            Some(percent) => row([progress("", "Copying", f64::from(percent) / 100.0).grow()])
                .paddings(0.0, pad + 12.0, 0.0, pad),
            None => row(peg(row_.value, selected, cx))
                .child(
                    text(row_.lasting.as_str())
                        .grow()
                        .when(row_.inherited, View::soft),
                )
                .gap(sizes.peg_gap)
                .paddings(0.0, pad, 0.0, pad),
        };
        cells.push(cell.width(width).rigid());
    }
    let mut add = |width: Option<f32>, cell: View| {
        if let Some(width) = width {
            cells.push(cell.paddings(0.0, pad, 0.0, pad).width(width).rigid());
        }
    };
    add(
        columns.repository,
        text(row_.repo).when(!row_.repo_own, View::soft),
    );
    add(
        columns.size,
        text(row_.size.as_str())
            .text(Type::Number)
            .soft()
            .text_right(),
    );
    add(
        columns.changed,
        text(row_.changed.as_str()).text(Type::Number).soft(),
    );
    item(row(cells).align(Align::Center), row_, selected)
        .surface(Part::Row)
        .height(cx.look().size.row)
        .rigid()
}

/// What a file is for tests, screen readers and menus, however it looks.
fn item(view: View, row: &Row, selected: bool) -> View {
    view.id(row.id.as_str())
        .role(if row.folder { Role::Folder } else { Role::File })
        .name(row.name.as_str())
        .value(row.value)
        .selected(selected)
        .busy(row.percent.is_some())
        .with_menu()
}

// As icons.

fn icons(files: &Explorer, folder: &Folder, selection: &Selection, now: &Now, cx: &ViewCx) -> View {
    let sizes = &cx.look().size.files;
    let rows = row_sizes(cx);
    let measures = CellSizes {
        cell: (cx.px(sizes.cell[0]), cx.px(sizes.cell[1])),
        gap: (cx.px(sizes.cells_gap[0]), cx.px(sizes.cells_gap[1])),
        padding: (cx.px(sizes.cells_padding[0]), cx.px(sizes.cells_padding[1])),
        ledge: rows.ledge,
        ledge_whole: rows.ledge_whole,
        width: cx.px(cx.window_size().0) - cx.px(cx.look().size.scroll.width),
    };
    let scale = cx.scale();
    let places = Places::cells(&groups(folder), &measures, |item| {
        let entry = entry_at(folder, item)?;
        let (x, y) = folder.look.places.get(entry.text()?)?;
        Some((
            (*x as f32 * scale).round() as i32,
            (*y as f32 * scale).round() as i32,
        ))
    });
    let visible = cx.visible(LIST);
    let zones = places.zones().to_vec();
    let mut views = Vec::new();
    for (at, zone) in zones.iter().enumerate() {
        let cells = (zone.first..zone.first + zone.count).filter_map(|n| {
            let place = places
                .of(n)
                .filter(|p| p.bottom() > visible.start && p.y < visible.end)?;
            let row = files.row(folder, entry_at(folder, n)?, now);
            let [left, top] = [place.x, place.y - zone.top].map(|px| logical(px, cx));
            Some(cell(&row, selection.contains(n), cx).at(left, top))
        });
        views.push(
            ground(
                zone,
                folder.zones[at].ledge.as_ref(),
                zones.len() == 1,
                at + 1 == zones.len(),
                cx,
            )
            .children(cells),
        );
    }
    scrolling(
        field(folder, selection, places),
        files.home().title(&folder.path),
        None,
        views,
    )
}

fn cell(row_: &Row, selected: bool, cx: &ViewCx) -> View {
    let sizes = &cx.look().size.files;
    let label_part = if row_.temporary {
        Part::IconLabelTemporary
    } else {
        Part::IconLabel
    };
    let picture = icon_as(Icon {
        name: icon_of(row_.kind).into(),
        size: cx.look().size.icon,
        temporary: row_.temporary,
        dims: true,
    })
    .selected(selected);
    let name = match row_.percent {
        Some(percent) => {
            progress("", "Copying", f64::from(percent) / 100.0).width(sizes.cell[0] - 16.0)
        }
        None => text(row_.name.as_str())
            .cut_middle()
            .surface(label_part)
            .selected(selected)
            .paddings(0.0, sizes.label_padding, 0.0, sizes.label_padding)
            .max_width(sizes.cell[0]),
    };
    let mut words = row_.lasting.clone();
    if !row_.repo.is_empty() {
        words = format!("{words}, {}", row_.repo.to_lowercase());
    }
    let view = column([picture, name])
        .align(Align::Center)
        .gap(sizes.cell_gap)
        .paddings(sizes.cell_top, 0.0, 0.0, 0.0)
        .size(sizes.cell[0], sizes.cell[1]);
    let view = item(view, row_, selected);
    if words.is_empty() {
        view
    } else {
        view.tooltip(words)
    }
}

// The status line.

fn status(files: &Explorer, folder: &Folder, cx: &ViewCx) -> View {
    let (words, value) = files.persistence(folder);
    let (repo, amount) = files.amount(folder);
    let about = row(peg(value, false, cx))
        .child(
            label("explorer.persistence", words)
                .value(value)
                .profile_key("keep.folders")
                .grow(),
        )
        .gap(cx.look().size.files.peg_gap)
        .grow();
    status_bar([
        about,
        label("explorer.repository", repo).rigid(),
        label("explorer.amount", amount).rigid(),
    ])
}

/// The edge between what stays and what goes: a yellow line, and a hatched ledge below it.
#[derive(Debug, Clone, PartialEq)]
struct Ledge {
    /// It is at the top of a folder in which nothing stays, so there is no edge.
    whole: bool,
}

impl Control for Ledge {
    fn lay(&self, _: &View, _: &Look) -> Lay {
        Lay {
            flow: Some(Flow::Row),
            align: Some(Align::Center),
            ..Lay::default()
        }
    }

    fn draw(&self, cx: &mut DrawCx) {
        let (whole, line) = (cx.rect(), cx.px(1.0));
        if self.whole {
            // Without the line that its surface has at the top.
            cx.clip(whole);
            cx.surface_as(Part::Ledge, State::Rest, whole.inset_by(0, -line, 0, 0));
            return;
        }
        let kept = cx.px(cx.look.size.files.kept_line);
        cx.fill(
            Rect::new(whole.x, whole.y, whole.width, kept),
            cx.look.color(Paint::Kept),
        );
        let ledge = whole.inset_by(0, kept, 0, 0);
        let edge = cx.px(cx.look.size.files.ledge_line) - line;
        cx.fill(
            Rect::new(ledge.x, ledge.y, ledge.width, edge),
            cx.look.color(Paint::Edge),
        );
        cx.surface_as(Part::Ledge, State::Rest, ledge.inset_by(0, edge, 0, 0));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_column_is_wide_enough_for_the_folder_that_is_kept() {
        let look = Look::built_in();
        let sizes = &look.size.files;
        let kept = |width, words| Columns::for_width(width, words, look).kept;
        let usual = look.size.open.folder[0] - 30.0;
        // As in the design, where that is enough.
        for words in [
            "Kept",
            "Kept with Projects",
            "Kept with Music",
            "Temporary",
            "",
        ] {
            assert_eq!(kept(usual, words), Some(sizes.kept), "{words}");
        }
        let words = "Kept with Documents";
        // What these words measure in IBM Plex Sans, with the square and the room around them.
        let needed = 126.0 + sizes.peg + sizes.peg_gap + 2.0 * look.size.list.padding;
        assert!(kept(usual, words) >= Some(needed));
        // The name of the file still gets its share, and no other column goes.
        let long = "Kept with Everything that I have ever drawn or painted";
        let columns = Columns::for_width(usual, long, look);
        let all = [
            columns.kept,
            columns.repository,
            columns.size,
            columns.changed,
        ];
        let sum: f32 = all.iter().flatten().sum();
        assert_eq!(all.iter().flatten().count(), 4);
        assert!(usual - sum >= sizes.name_min);
        let least = sizes.name_min + sizes.kept;
        assert_eq!(kept(least, long), Some(sizes.kept));
    }
}
