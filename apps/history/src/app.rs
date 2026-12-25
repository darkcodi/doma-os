//! The window of History.

use crate::timeline::{Action, Row, Saved, Shown, Timeline, Window};
use doma_toolkit::*;
use doma_tray::desk::{self, Msg};
use doma_tray::link::Link;
use doma_tray::parts;

pub const APP: AppInfo = AppInfo {
    id: "history",
    name: "History",
};

/// Rows that show before anybody makes the window larger.
const ROWS: usize = 7;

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
            parts.push(parts::visit_bar("history", title, *enabled));
        }
        parts.push(steps(&shown, cx));
        parts.push(self.list(&shown, cx));
        parts.push(about(&shown, cx));
        column(parts)
    }

    fn list(&self, shown: &Shown, cx: &ViewCx) -> View {
        let sizes = &cx.look().size.history;
        let count = self.timeline.len();
        // A taller window shows more versions, not more empty space below them.
        let open = cx.look().size.open.history[1] - parts::frame(cx.look());
        let more = ((cx.window_size().1 - open).max(0.0) / sizes.row) as usize;
        let rows = count.clamp(1, ROWS + more) as f32;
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

fn steps(shown: &Shown, cx: &ViewCx) -> View {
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
        line.push(parts::progress(
            "history.progress",
            "Going there",
            percent,
            110.0,
            cx.look(),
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

/// What is known about the version that is picked, and the way there.
fn about(shown: &Shown, cx: &ViewCx) -> View {
    let mut words = Vec::new();
    words.extend(shown.changed.iter().map(|text| paragraph(text.as_str())));
    if shown.more > 0 {
        words.push(text(format!("and {} more", shown.more)).soft());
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
        scroll_if_needed(shown, column(words)),
        parts::buttons_at_the_end(
            vec![
                button("history.show-diff", "Show diff").enabled(shown.can_show_diff),
                button("history.go", "Go to this version")
                    .enabled(shown.can_go)
                    .on_return(),
            ],
            cx.look(),
        ),
    ])
    .gap(3.0)
    .paddings(12.0, 12.0, 11.0, 12.0)
    .grow()
}

/// A scroll bar only where the words may not fit. Nothing that a version does is ever cut off.
fn scroll_if_needed(shown: &Shown, words: View) -> View {
    let lines = shown.changed.len() + shown.also.len() + shown.sentence.len() / 70;
    if lines > 6 {
        scroll("history.about", words)
    } else {
        words.clip().grow()
    }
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
            Window::Diff => Some(WindowSpec::framed("diff", "Diff", look.size.open.diff)),
            Window::Alert => self
                .timeline
                .alert()
                .map(|alert| parts::alert_window(alert, look)),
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
                Some(diff) => {
                    parts::diff_view("diff.lines", &diff.files, &diff.empty, &diff.footer, cx)
                }
                None => View::new(),
            },
            "alert" => match self.timeline.alert() {
                Some(alert) => parts::alert_view(alert, cx.look()),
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
            let asks = self.timeline.hear(heard);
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
