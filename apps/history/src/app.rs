//! The window of History.

use crate::timeline::{Action, Row, Saved, Shown, Timeline, Window};
use doma_changes::desk::{self, Msg};
use doma_changes::link::Link;
use doma_changes::parts;
use doma_toolkit::*;

pub const APP: AppInfo = AppInfo {
    id: "history",
    name: "History",
};

/// Rows that show before anybody makes the window larger.
const ROWS: usize = 7;

/// The height that the rest of the window needs, so that some of what a version does is always in sight.
const REST: f32 = 178.0;
/// What a strip above everything adds to that.
const STRIP: f32 = 40.0;
/// The part of [`REST`] around the words about a version.
const AROUND: f32 = 130.0;
/// How high a line of these words is.
const LINE: f32 = 16.5;

pub struct History {
    timeline: Timeline,
    link: Link,
}

impl History {
    pub fn new(start: Start, cx: &mut Cx<Msg>) -> History {
        History::on(None, start, cx)
    }

    /// Talks to services on another bus than the session's. For tests.
    pub fn on(bus: Option<String>, start: Start, cx: &mut Cx<Msg>) -> History {
        let link = desk::connect(bus, cx);
        let (timeline, asks) = Timeline::start(start.saved_as::<Saved>());
        desk::carry_out(asks, &link, cx);
        History { timeline, link }
    }

    fn act(&mut self, action: Action, cx: &mut Cx<Msg>) {
        let asks = self.timeline.act(action);
        desk::carry_out(asks, &self.link, cx);
    }

    fn main_view(&self, cx: &ViewCx) -> View {
        let shown = self.timeline.shown(cx.now());
        let mut parts = Vec::new();
        if let Some(text) = &shown.notice {
            parts.push(parts::notice("history", text, true));
        }
        if let Some((title, enabled)) = &shown.visit {
            parts.push(parts::visit_bar("history", title, *enabled, cx));
        }
        let rows = self.rows_in_sight(&shown, cx);
        let strips = STRIP * parts.len() as f32;
        let room = cx.window_size().1 - AROUND - strips - rows * cx.look().size.history.row;
        parts.push(steps(&shown));
        parts.push(self.list(&shown, rows, cx));
        parts.push(about(&shown, room / LINE));
        column(parts)
    }

    /// How many versions show at once.
    fn rows_in_sight(&self, shown: &Shown, cx: &ViewCx) -> f32 {
        let sizes = &cx.look().size.history;
        // A taller window shows more versions, not more empty space below them.
        let open = cx.look().size.open.history[1] - parts::frame(cx.look());
        let more = ((cx.window_size().1 - open).max(0.0) / sizes.row) as usize;
        let strips = usize::from(shown.visit.is_some()) + usize::from(shown.notice.is_some());
        let room = cx.window_size().1 - REST - STRIP * strips as f32;
        let most = ((room / sizes.row) as usize).clamp(3, ROWS + more);
        self.timeline.len().clamp(1, most) as f32
    }

    fn list(&self, shown: &Shown, rows: f32, cx: &ViewCx) -> View {
        let sizes = &cx.look().size.history;
        let count = self.timeline.len();
        let list = if count == 0 {
            column([label("history.empty", shown.empty.as_str()).soft()])
                .paddings(5.0, 8.0, 5.0, 8.0)
        } else {
            let picked = self.timeline.picked_at();
            List::new("history.list", count)
                .name("Versions")
                .row_height(sizes.row)
                .selection(&Selection::maybe(picked))
                .show(cx, |at| match self.timeline.row(at, cx.now()) {
                    Some(row) => version(&row, at, count, cx),
                    None => View::new(),
                })
                .first_focus()
        };
        list.surface(Part::Sunk)
            .height(rows * sizes.row + 2.0)
            .margins(0.0, 11.0, 0.0, 11.0)
            .share(0.0)
            .rigid()
    }
}

fn steps(shown: &Shown) -> View {
    let mut line = vec![
        button("history.back", "Back").enabled(shown.can_go_back),
        button("history.forward", "Forward").enabled(shown.can_go_forward),
        label("history.status", shown.status.as_str())
            .soft()
            .text_right()
            .busy(shown.going)
            .grow(),
    ];
    if let Some(percent) = shown.percent.filter(|_| shown.going) {
        line.push(parts::how_far(
            "history.progress",
            "Going there",
            percent,
            110.0,
        ));
    }
    if shown.can_stop {
        line.push(button("history.stop", "Cancel"));
    }
    row(line).gap(8.0).paddings(9.0, 10.0, 9.0, 10.0).rigid()
}

/// One version in the list, with its place on the line that goes through all of them.
fn version(version: &Row, at: usize, count: usize, cx: &ViewCx) -> View {
    let sizes = &cx.look().size;
    let side = sizes.list.padding;
    let cell = |words: &str, width: f32| {
        text(words)
            .paddings(0.0, side, 0.0, side)
            .width(width)
            .rigid()
    };
    let effect = cell(version.reach, sizes.history.effect).text_right();
    row([
        View::of(
            "",
            Role::None,
            Rail {
                first: at == 0,
                last: at + 1 == count,
                here: version.here,
                pushed: version.pushed,
            },
        )
        .size(sizes.history.line_width, sizes.history.row)
        .rigid(),
        cell(&version.day, sizes.history.day).soft(),
        text(version.title.as_str())
            .paddings(0.0, side, 0.0, side)
            .grow(),
        cell(&version.computer, sizes.history.computer).soft(),
        if version.here { effect } else { effect.soft() },
    ])
    .id(version.control.as_str())
    .name(version.title.as_str())
    .value(version.reach)
}

/// A piece of the line through all versions, with a mark for this one.
#[derive(Debug, PartialEq)]
struct Rail {
    first: bool,
    last: bool,
    here: bool,
    pushed: bool,
}

impl Control for Rail {
    fn draw(&self, cx: &mut DrawCx) {
        let place = cx.rect();
        let sizes = &cx.look.size.history;
        let state = if cx.mood().on_selection {
            State::Selected
        } else {
            State::Rest
        };
        let (left, width) = (cx.px(sizes.line_left), cx.px(1.0));
        let middle = cx.px((sizes.row - 1.0) / 2.0);
        let from = if self.first {
            place.y + middle
        } else {
            place.y
        };
        let to = if self.last {
            place.bottom() - middle
        } else {
            place.bottom()
        };
        cx.surface_as(
            Part::VersionLine,
            state,
            Rect::from_edges(place.x + left, from, place.x + left + width, to),
        );
        let (part, size) = match (self.here, self.pushed) {
            (true, _) => (Part::VersionHere, sizes.version_here),
            (false, true) => (Part::VersionPushed, sizes.version),
            (false, false) => (Part::Version, sizes.version),
        };
        let size = cx.px(size);
        let mark = Rect::new(
            place.x + left - (size - width) / 2,
            place.y + (place.height - size) / 2,
            size,
            size,
        );
        cx.surface_as(part, State::Rest, mark);
    }
}

/// What is known about the version that is picked, and the way there. There is room for so many lines.
fn about(shown: &Shown, lines: f32) -> View {
    // Where going leads comes before all that the version once changed: without scrolling, a small window names less of
    // that.
    let way = 2.5 + shown.also.len() as f32 + f32::from(u8::from(shown.older.is_some()));
    let all = shown.changed.len();
    let room = (lines - way).max(1.0) as usize;
    let named = match all > room || shown.more > 0 {
        true => all.min(room.saturating_sub(1).max(1)),
        false => all,
    };
    let more = shown.more + all - named;
    let mut words = Vec::new();
    let changed = shown.changed.iter().take(named);
    words.extend(changed.map(|text| paragraph(text.as_str())));
    if more > 0 {
        words.push(text(format!("and {more} more")).soft());
    }
    let mut way = Vec::new();
    if !shown.sentence.is_empty() {
        way.push(
            paragraph(shown.sentence.as_str())
                .id("history.effect")
                .when(shown.soft, View::soft),
        );
    }
    way.extend(shown.also.iter().map(|text| paragraph(text.as_str())));
    if let Some(older) = &shown.older {
        way.push(
            paragraph(older.as_str())
                .id("history.older")
                .ink(Paint::Warn)
                .margins(4.0, 0.0, 0.0, 0.0),
        );
    }
    if !way.is_empty() {
        words.push(column(way).margins(9.0, 0.0, 0.0, 0.0));
    }
    column([
        row([
            label("history.title", shown.title.as_str()).text(Type::Lead),
            label("history.when", shown.when.as_str()).soft().rigid(),
        ])
        .gap(8.0)
        .align(Align::Baseline)
        .rigid(),
        // Nothing that a version does is ever cut off without a sign.
        scroll("history.about", column(words)).bar_when_needed(),
        buttons([
            button("history.show-diff", "Show diff").enabled(shown.can_show_diff),
            button("history.go", "Go to this version")
                .enabled(shown.can_go)
                .on_return(),
        ]),
    ])
    .gap(3.0)
    .paddings(12.0, 12.0, 11.0, 12.0)
    .grow()
}

impl App for History {
    type Msg = Msg;

    fn windows(&self) -> Vec<WindowSpec> {
        let look = Look::built_in();
        let window = |window: Window| match window {
            Window::Main => Some(
                WindowSpec::framed("main", "History", look.size.open.history)
                    .min_size(420.0, 320.0),
            ),
            Window::Diff => {
                Some(WindowSpec::framed("diff", "Diff", look.size.open.diff).beside("main"))
            }
            Window::Alert => self
                .timeline
                .alert()
                .map(|alert| WindowSpec::alert("alert", alert.title.as_str(), "main")),
        };
        self.timeline
            .windows()
            .into_iter()
            .filter_map(window)
            .collect()
    }

    fn view(&self, window: &str, cx: &ViewCx) -> View {
        match window {
            "diff" => match self.timeline.diff_shown(cx.now()) {
                Some(diff) => parts::diff_window(&diff.diff, &diff.empty, &diff.footer),
                None => View::new(),
            },
            "alert" => match self.timeline.alert() {
                Some(alert) => parts::alert_view(alert),
                None => View::new(),
            },
            _ => self.main_view(cx),
        }
    }

    fn event(&mut self, event: Event, cx: &mut Cx<Msg>) {
        let action = match (event.window.as_str(), event.id.as_str(), event.what) {
            ("alert", _, What::Close | What::Cancel) => Action::Close(Window::Alert),
            ("alert", id, What::Activate) => {
                match self.timeline.alert().and_then(|alert| alert.choice(id)) {
                    Some(choice) => Action::Choose(choice),
                    None => return,
                }
            }
            ("diff", _, What::Close | What::Cancel) => Action::Close(Window::Diff),
            ("main", "", What::Close) => {
                cx.quit();
                return;
            }
            (_, "history.list", What::Select(selection)) => match selection.single() {
                Some(at) => Action::Select(at),
                None => return,
            },
            // `Return` in the list does what the button with the double border does.
            (_, "history.list", What::Open(_)) => Action::Go,
            (_, id, What::Activate) => match id {
                "history.back" => Action::Back,
                "history.forward" => Action::Forward,
                "history.go" => Action::Go,
                "history.stop" => Action::Stop,
                "history.return" => Action::Return,
                "history.keep" => Action::KeepVersion,
                "history.show-diff" => Action::ShowDiff,
                "history.again" => Action::Again,
                _ => return,
            },
            _ => return,
        };
        let reveal = matches!(
            action,
            Action::Back | Action::Forward | Action::Go | Action::Return
        );
        self.act(action, cx);
        if reveal && let Some(at) = self.timeline.picked_at() {
            cx.reveal("main", "history.list", at);
        }
    }

    fn message(&mut self, message: Msg, cx: &mut Cx<Msg>) {
        if let Msg::Heard(heard) = message {
            let before = self.timeline.picked_at();
            let asks = self.timeline.hear(*heard);
            desk::carry_out(asks, &self.link, cx);
            let after = self.timeline.picked_at();
            if let Some(at) = after.filter(|_| before != after) {
                cx.reveal("main", "history.list", at);
            }
        }
    }

    fn row_of(&self, _: &str, list: &str, name: &str) -> Option<usize> {
        if list != "history.list" {
            return None;
        }
        self.timeline.find(name)
    }

    fn save(&self) -> serde_json::Value {
        serde_json::to_value(self.timeline.saved()).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests;
