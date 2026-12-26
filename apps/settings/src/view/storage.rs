use super::parts;
use crate::desk::Desk;
use crate::page::Cx;
use crate::pages::storage::{Msg, Stays, Storage};
use crate::words;
use doma_toolkit::{
    Align, Choice, Color, Control, DrawCx, Event, Kit, List, Paint, Part, Rect, Role, Selection,
    Track, Type, Value, View, ViewCx, What, button, column, drop_down, group, heading, icon, label,
    named, row, text,
};
use std::f64::consts::TAU;

const TEMPORARY: &str = "settings.storage.temporary";
const VERSIONS: &str = "settings.storage.versions";
const CLEARED: &str = "settings.storage.cleared";
/// The list of what is gone after the next restart is never lower than this.
const LEAST: f32 = 58.0;

pub fn view(page: &Storage, desk: &Desk, cx: &ViewCx) -> View {
    let sizes = page.parts();
    let free = page.space().map(|space| space.free);
    let parts = [
        ("kept", Paint::StorageKept, "Kept files", sizes.kept),
        (
            "temporary",
            Paint::StorageTemporary,
            "Temporary files",
            sizes.temporary,
        ),
        ("away", Paint::StorageCleared, "Cleared away", sizes.cleared),
        ("apps", Paint::StorageApps, "Apps and versions", sizes.apps),
        ("free", Paint::StorageFree, "Free space", free),
    ];
    let pie = Pie {
        total: page.space().map_or(0, |space| space.total),
        parts: parts
            .iter()
            .map(|(_, paint, _, size)| (*paint, size.unwrap_or(0)))
            .collect(),
    };
    let [wide, high] = cx.look().size.settings.pie;
    let pie = View::of("settings.storage.pie", Kit::Meter, pie)
        .name("What is on the disk")
        .value(page.space_words())
        .size(wide, high + cx.look().size.settings.pie_height)
        .align_self(Align::Center)
        .rigid();
    let disk = row([
        icon("storage", 32.0),
        column([
            text("Doma").strong(),
            label("settings.storage.space", page.space_words()),
        ]),
    ])
    .gap(8.0)
    .margins(0.0, 0.0, 6.0, 0.0);
    let legend = parts
        .iter()
        .map(|(id, paint, name, size)| key(id, *paint, name, *size));
    let above = row([
        column([disk].into_iter().chain(legend))
            .max_width(280.0)
            .grow(),
        pie.margins(0.0, 6.0, 0.0, 0.0),
    ])
    .gap(28.0)
    .rigid();
    let gone = column([
        heading("Gone after the next restart")
            .margins(0.0, 0.0, 4.0, 0.0)
            .rigid(),
        items(page, cx),
    ])
    .min_height(0.0)
    .grow();
    let away = row([
        days(page, CLEARED, Stays::Cleared, desk),
        button("settings.storage.show-cleared", "Show them…"),
    ])
    .gap(8.0);
    let stays = parts::labeled(
        Track::Fit,
        [
            (
                "Earlier versions",
                days(page, VERSIONS, Stays::Versions, desk),
            ),
            ("Temporary files of earlier boots", away),
        ],
    );
    let always = parts::words("", "The version before the current one always stays.")
        .soft()
        .margins(8.0, 0.0, 0.0, 0.0);
    column([
        above,
        gone,
        group(
            "settings.storage.stays",
            "How long things stay",
            [stays, always],
        ),
    ])
}

fn key(id: &str, paint: Paint, name: &str, size: Option<u64>) -> View {
    let size = size.map(words::size).unwrap_or_default();
    row([
        View::of("", Role::None, Swatch(paint))
            .size(11.0, 11.0)
            .rigid(),
        text(name).grow(),
        label(format!("settings.storage.size.{id}"), size)
            .text(Type::Number)
            .rigid(),
    ])
    .gap(7.0)
    .height(18.0)
}

fn days(page: &Storage, id: &str, what: Stays, desk: &Desk) -> View {
    let now = page.days(what, desk);
    let choices = page.choices(what, desk);
    let chosen = choices.iter().position(|days| Some(*days) == now);
    let choices = choices
        .iter()
        .map(|days| Choice::new(words::days(*days)).id(format!("{id}.{days}")));
    drop_down(id, chosen, choices)
        .width(84.0)
        .enabled(now.is_some())
}

fn items(page: &Storage, cx: &ViewCx) -> View {
    let items = page.temporary().unwrap_or_default();
    if items.is_empty() {
        let words = match page.temporary() {
            Some(_) if !page.is_counting() => "Nothing. Everything in Home is kept",
            _ => "Looking through your files",
        };
        return column([label("settings.storage.nothing", words)])
            .paddings(3.0, 6.0, 3.0, 6.0)
            .surface(Part::Sunk)
            .min_height(LEAST)
            .grow();
    }
    let at = items.iter().position(|i| Some(&*i.name) == page.selected());
    List::new(TEMPORARY, items.len())
        .name("Gone after the next restart")
        .selection(&Selection::maybe(at))
        .show(cx, |at| {
            let item = &items[at];
            let (picture, role) = match item.folder {
                true => ("folder", Role::Folder),
                false => ("text", Role::File),
            };
            let size = words::size(item.size);
            row([
                named(picture, item.name.as_str(), true).grow(),
                text(size.as_str())
                    .text(Type::Number)
                    .paddings(0.0, 6.0, 0.0, 6.0)
                    .rigid(),
            ])
            .id(format!("{TEMPORARY}.{}", item.name))
            .role(role)
            .name(item.name.as_str())
            .value(size)
            .tooltip("A double click shows it in Explorer")
        })
        .surface(Part::Sunk)
        .min_height(LEAST)
        .bar_when_needed()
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
        (None, What::Select(selection)) if id == TEMPORARY => {
            if let Some(at) = selection.single() {
                page.select(at);
            }
        }
        (None, What::Open(at)) if id == TEMPORARY => page.show_item(*at, cx),
        _ => {}
    }
}

/// The row of something that is gone after the next restart.
pub fn row_of(page: &Storage, list: &str, name: &str) -> Option<usize> {
    let mut items = page.temporary()?.iter();
    items
        .position(|item| item.name == name)
        .filter(|_| list == TEMPORARY)
}

/// A small square with a line around it, in front of what it stands for.
#[derive(Debug, Clone, PartialEq)]
struct Swatch(Paint);

impl Control for Swatch {
    fn draw(&self, cx: &mut DrawCx) {
        let (rect, line, edge, color) = (
            cx.rect(),
            cx.px(1.0),
            cx.look.color(Paint::Ink),
            cx.look.color(self.0),
        );
        cx.fill(rect, edge);
        cx.fill(rect.inset(line), color);
    }
}

/// The disk as a flat cylinder, seen from above and in front, with a slice for each part.
#[derive(Debug, Clone, PartialEq)]
struct Pie {
    total: u64,
    parts: Vec<(Paint, u64)>,
}

/// No slice is thinner than this part of the whole. What is there shows, however small it is.
const THINNEST: f64 = 0.02;

/// What a pixel of the pie belongs to: a slice from above, or its side.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Spot {
    Nothing,
    Top(usize),
    Side(usize),
}

impl Pie {
    /// Where each slice ends, from 0 to 1. The last one takes what is left, so it is the one that gives way.
    fn ends(&self) -> Vec<f64> {
        let total = self.total.max(1) as f64;
        let mut end = 0.0;
        let last = self.parts.len().saturating_sub(1);
        let ends = self.parts.iter().enumerate().map(|(at, (_, size))| {
            let share = match *size {
                0 => 0.0,
                size => (size as f64 / total).max(THINNEST),
            };
            end = if at == last {
                1.0
            } else {
                f64::min(1.0, end + share)
            };
            end
        });
        ends.collect()
    }

    /// The slices begin at the left and go around by the front.
    fn slice(ends: &[f64], across: f64, down: f64) -> usize {
        let turn = down.atan2(-across) / TAU;
        let turn = if turn < 0.0 { turn + 1.0 } else { turn };
        ends.iter()
            .position(|end| turn < *end)
            .unwrap_or(ends.len() - 1)
    }

    /// What each pixel is, row by row.
    fn spots(&self, width: i32, height: i32, thick: i32) -> Vec<Vec<Spot>> {
        let ends = self.ends();
        let (a, b) = (f64::from(width) / 2.0, f64::from(height) / 2.0);
        let spot = |x: i32, y: i32| {
            let across = (f64::from(x) + 0.5 - a) / a;
            let down = (f64::from(y) + 0.5 - b) / b;
            if across * across + down * down <= 1.0 {
                return Spot::Top(Self::slice(&ends, across, down));
            }
            let front = (1.0 - across * across).max(0.0).sqrt();
            let below = down - front;
            match below > 0.0 && below <= f64::from(thick) / b {
                true => Spot::Side(Self::slice(&ends, across, front)),
                false => Spot::Nothing,
            }
        };
        (0..height + thick)
            .map(|y| (0..width).map(|x| spot(x, y)).collect())
            .collect()
    }
}

impl Control for Pie {
    fn draw(&self, cx: &mut DrawCx) {
        if self.total == 0 {
            return;
        }
        let rect = cx.rect();
        let thick = cx.px(cx.look.size.settings.pie_height);
        let spots = self.spots(rect.width, rect.height - thick, thick);
        let at = |x: i32, y: i32| {
            let line = usize::try_from(y).ok().and_then(|y| spots.get(y));
            let spot = usize::try_from(x).ok().and_then(|x| line?.get(x));
            spot.copied().unwrap_or(Spot::Nothing)
        };
        let ink = cx.look.color(Paint::Ink);
        let color = |spot: Spot| match spot {
            Spot::Nothing => None,
            Spot::Top(at) => Some(cx.look.color(self.parts[at].0)),
            Spot::Side(at) => Some(darker(cx.look.color(self.parts[at].0))),
        };
        let mut runs: Vec<(Rect, Color)> = Vec::new();
        for y in 0..rect.height {
            for x in 0..rect.width {
                let own = at(x, y);
                // A black line goes around the whole and between the slices.
                let differs = |other: Spot| other != own;
                let outside = [at(x - 1, y), at(x, y - 1)].contains(&Spot::Nothing);
                let edge = outside || differs(at(x + 1, y)) || differs(at(x, y + 1));
                let Some(color) = color(own).map(|color| if edge { ink } else { color }) else {
                    continue;
                };
                match runs.last_mut() {
                    Some((run, last))
                        if *last == color && run.y == rect.y + y && run.right() == rect.x + x =>
                    {
                        run.width += 1;
                    }
                    _ => runs.push((Rect::new(rect.x + x, rect.y + y, 1, 1), color)),
                }
            }
        }
        for (run, color) in runs {
            cx.fill(run, color);
        }
    }
}

/// The same color in the shade.
fn darker(color: Color) -> Color {
    let part = |value: u8| (u16::from(value) * 5 / 8) as u8;
    Color {
        r: part(color.r),
        g: part(color.g),
        b: part(color.b),
        a: color.a,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_parts_show_and_the_slices_never_go_around_twice() {
        let ends = |total, sizes: &[u64]| {
            let parts = sizes.iter().map(|size| (Paint::Ink, *size)).collect();
            Pie { total, parts }.ends()
        };
        assert_eq!(
            ends(1000, &[500, 1, 0, 250, 249]),
            [0.5, 0.52, 0.52, 0.77, 1.0]
        );
        assert_eq!(ends(1000, &[1000, 1, 1]), [1.0, 1.0, 1.0]);
        assert_eq!(ends(0, &[5, 5]), [1.0, 1.0]);
    }
}
