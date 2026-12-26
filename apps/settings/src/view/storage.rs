use super::parts;
use crate::desk::Desk;
use crate::disk::Item;
use crate::page::Cx;
use crate::pages::storage::{Msg, Stays, Storage};
use crate::words;
use doma_toolkit::{
    Choice, Control, DrawCx, Event, Icon, Kit, Look, Paint, Part, Rect, Role, State, Track, Type,
    Value, View, ViewCx, What, button, buttons, column, drop_down, grid, group, heading, icon,
    icon_as, label, row, scroll, text,
};

const TEMPORARY: &str = "settings.storage.temporary";
const VERSIONS: &str = "settings.storage.versions";
const CLEARED: &str = "settings.storage.cleared";
/// The list of what is gone after the next restart is never lower than this.
const LEAST: f32 = 62.0;
/// How high everything else on the page is, with the gaps between.
const AROUND: f32 = 336.0;

/// What a part of the disk looks like.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Ground {
    Color(Paint),
    Box(Part),
}

const KEPT: Ground = Ground::Color(Paint::Kept);
const APPS: Ground = Ground::Color(Paint::StorageApps);
const LOOSE: Ground = Ground::Box(Part::StorageTemporary);
const AWAY: Ground = Ground::Box(Part::StorageCleared);

pub fn view(page: &Storage, desk: &Desk, cx: &ViewCx) -> View {
    let look = cx.look();
    let sizes = page.parts();
    let disk = row([
        icon("disk", 40.0),
        column([
            text("Doma").strong(),
            label("settings.storage.space", page.space_words()).soft(),
        ])
        .grow(),
    ])
    .gap(12.0)
    .rigid();
    let bar = Bar {
        total: page.space().map_or(0, |space| space.total),
        parts: vec![
            (KEPT, sizes.kept.unwrap_or(0)),
            (LOOSE, sizes.temporary.unwrap_or(0)),
            (AWAY, sizes.cleared.unwrap_or(0)),
            (APPS, sizes.apps.unwrap_or(0)),
        ],
    };
    let bar = View::of("settings.storage.bar", Kit::Meter, bar)
        .name("What is on the disk")
        .value(page.space_words())
        .surface(Part::Sunk)
        .height(look.size.settings.storage_bar)
        .rigid();
    let half = Track::Share(1.0, 0.0.into());
    let legend = grid(
        [half, half],
        [
            key("kept", KEPT, "Kept files", sizes.kept),
            key("apps", APPS, "Apps and versions", sizes.apps),
            key("temporary", LOOSE, "Temporary files", sizes.temporary),
            key("away", AWAY, "Cleared away", sizes.cleared),
        ],
    )
    .gap(34.0)
    .line_gap(4.0)
    .rigid();
    let stays = parts::labeled(
        Track::Fit,
        [
            (
                "Earlier versions",
                days(page, VERSIONS, Stays::Versions, desk),
            ),
            (
                "Temporary files of earlier boots",
                days(page, CLEARED, Stays::Cleared, desk),
            ),
        ],
        cx,
    );
    let always = text("The version before the current one always stays.")
        .soft()
        .margins(9.0, 0.0, 0.0, 0.0);
    column([
        disk,
        bar,
        legend,
        heading("Gone after the next restart")
            .margins(4.0, 0.0, 0.0, 0.0)
            .rigid(),
        items(page, cx).margins(-4.0, 0.0, 0.0, 0.0),
        group(
            "settings.storage.stays",
            "How long things stay",
            [stays, always],
        ),
        buttons([button(
            "settings.storage.show-cleared",
            "Show what was cleared away…",
        )]),
    ])
}

fn key(id: &str, ground: Ground, name: &str, size: Option<u64>) -> View {
    let size = size.map(words::size).unwrap_or_default();
    row([
        View::of("", Role::None, Swatch(ground))
            .size(12.0, 12.0)
            .rigid(),
        text(name).grow(),
        label(format!("settings.storage.size.{id}"), size)
            .text(Type::Number)
            .soft()
            .rigid(),
    ])
    .gap(7.0)
}

fn days(page: &Storage, id: &str, what: Stays, desk: &Desk) -> View {
    let now = page.days(what, desk);
    let choices = page.choices(what, desk);
    let chosen = choices.iter().position(|days| Some(*days) == now);
    let choices = choices
        .iter()
        .map(|days| Choice::new(words::days(*days)).id(format!("{id}.{days}")));
    // As wide as "7 days", also while that isn't known.
    drop_down(id, chosen, choices)
        .min_width(70.0)
        .enabled(now.is_some())
}

fn items(page: &Storage, cx: &ViewCx) -> View {
    let look = cx.look();
    let items = page.temporary().unwrap_or_default();
    let mut lines: Vec<View> = items.iter().map(|item| line(item, look)).collect();
    if lines.is_empty() {
        let words = match page.temporary() {
            Some(_) if !page.is_counting() => "Nothing. Everything in Home is kept",
            _ => "Looking through your files",
        };
        let nothing = label("settings.storage.nothing", words).soft();
        lines.push(in_line(row([nothing]), look));
    }
    // In the design there is no scroll bar while everything fits.
    let room = cx.window_size().1 - AROUND;
    let fits = lines.len() as f32 * look.size.row <= room.max(LEAST);
    let list = match fits {
        true => column(lines),
        false => scroll(TEMPORARY, column(lines)),
    };
    let list = list.surface(Part::Temporary).grow();
    column([list]).surface(Part::Sunk).min_height(LEAST).grow()
}

fn in_line(view: View, look: &Look) -> View {
    let sizes = &look.size.list;
    view.gap(sizes.gap)
        .paddings(0.0, sizes.item_padding, 0.0, sizes.item_padding)
        .height(look.size.row)
        .rigid()
}

fn line(item: &Item, look: &Look) -> View {
    let (picture, role) = match item.folder {
        true => ("folder", Role::Folder),
        false => ("text", Role::File),
    };
    let picture = Icon {
        name: picture.into(),
        size: look.size.icon_small,
        temporary: true,
        dims: false,
    };
    let line = row([
        icon_as(picture),
        text(item.name.as_str()).cut_middle().grow(),
        text(words::size(item.size))
            .text(Type::Number)
            .soft()
            .rigid(),
    ]);
    in_line(line, look)
        .id(format!("{TEMPORARY}.{}", item.name))
        .role(role)
        .name(item.name.as_str())
        .value(words::size(item.size))
        .surface(Part::Row)
        .clickable()
}

pub fn event(page: &mut Storage, event: &Event, desk: &Desk, cx: &mut Cx<Msg>) {
    let id = event.id.as_str();
    let what = match id {
        VERSIONS => Some(Stays::Versions),
        CLEARED => Some(Stays::Cleared),
        _ => None,
    };
    match (what, &event.what) {
        (Some(what), What::Change(Value::Choice(at))) => {
            if let Some(days) = page.choices(what, desk).get(*at) {
                page.set_days(what, *days, desk, cx);
            }
        }
        (None, What::Activate) if id == "settings.storage.show-cleared" => page.show_cleared(cx),
        (None, What::Activate) => {
            let rest = id.strip_prefix(TEMPORARY);
            if let Some(name) = rest.and_then(|id| id.strip_prefix('.')) {
                page.show_item(name, cx);
            }
        }
        _ => {}
    }
}

impl Ground {
    fn draw(self, rect: Rect, cx: &mut DrawCx) {
        match self {
            Ground::Color(paint) => {
                let color = cx.look.color(paint);
                cx.fill(rect, color);
            }
            Ground::Box(part) => cx.surface_as(part, State::Rest, rect),
        }
    }
}

/// A small square with a line around it, in front of what it stands for.
#[derive(Debug, Clone, PartialEq)]
struct Swatch(Ground);

impl Control for Swatch {
    fn draw(&self, cx: &mut DrawCx) {
        let (rect, edge) = (cx.rect(), cx.look.color(Paint::Edge));
        cx.fill(rect, edge);
        self.0.draw(rect.inset(cx.px(1.0)), cx);
    }
}

/// The disk as a bar, with each part as wide as it is large.
#[derive(Debug, Clone, PartialEq)]
struct Bar {
    total: u64,
    parts: Vec<(Ground, u64)>,
}

impl Bar {
    /// How wide each part is. What is there shows, however small it is.
    fn widths(&self, width: i32, least: i32) -> Vec<i32> {
        let mut left = width;
        self.parts
            .iter()
            .map(|(_, size)| {
                let share = *size as f64 / self.total.max(1) as f64;
                let wide = (share * f64::from(width)).round() as i32;
                let wide = if *size == 0 { 0 } else { wide.max(least) }.min(left);
                left -= wide;
                wide
            })
            .collect()
    }
}

impl Control for Bar {
    fn draw(&self, cx: &mut DrawCx) {
        let line = cx.px(1.0);
        let inner = cx.rect().inset(line);
        let edge = cx.look.color(Paint::Edge);
        let widths = self.widths(inner.width, 4 * line);
        let mut x = inner.x;
        for ((ground, _), wide) in self.parts.iter().zip(widths) {
            if wide > 0 {
                ground.draw(Rect::new(x, inner.y, wide - line, inner.height), cx);
                cx.fill(
                    Rect::new(x + wide - line, inner.y, line, inner.height),
                    edge,
                );
                x += wide;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_parts_show_and_the_bar_never_overflows() {
        let bar = |total, sizes: &[u64]| {
            let parts = sizes.iter().map(|size| (KEPT, *size)).collect();
            Bar { total, parts }.widths(400, 4)
        };
        assert_eq!(bar(1000, &[500, 1, 0, 250]), [200, 4, 0, 100]);
        assert_eq!(bar(1000, &[1000, 1, 1]), [400, 0, 0]);
        assert_eq!(bar(0, &[5, 5]), [400, 0]);
    }
}
