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

pub struct History {
    timeline: Timeline,
    link: Link,
    columns: Columns,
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
        let sizes = &Look::built_in().size.history;
        let column = |id: &str, title: &str, width: f32| Column::new(id, title, width).unsorted();
        let columns = Columns::new([
            column("line", "", sizes.line_width),
            column("day", "Day", sizes.day),
            column("version", "Version", sizes.message).gives(sizes.message_least),
            column("computer", "Made on", sizes.computer),
            column("going", "Going there", sizes.effect),
        ]);
        History {
            timeline,
            link,
            columns,
        }
    }

    fn act(&mut self, action: Action, cx: &mut Cx<Msg>) {
        let asks = self.timeline.act(action);
        desk::carry_out(asks, &self.link, cx);
    }

    fn main_view(&self, cx: &ViewCx) -> View {
        let shown = self.timeline.shown(cx.now());
        let mut parts = vec![tool_bar([
            tool("history.back", "back")
                .words("Back")
                .enabled(shown.can_go_back),
            tool("history.forward", "forward")
                .words("Forward")
                .enabled(shown.can_go_forward),
            tool_line(),
            tool("history.show-diff", "diff")
                .words("Show diff")
                .enabled(shown.can_show_diff),
            tool_line(),
            tool("history.changes", "changes").words("Your changes"),
        ])];
        if let Some(text) = &shown.notice {
            parts.push(parts::notice("history", text, true));
        }
        if let Some((title, enabled)) = &shown.visit {
            parts.push(parts::visit_bar("history", title, *enabled, cx));
        }
        parts.push(self.list(&shown, cx));
        parts.push(about(&shown, cx));
        parts.push(foot(&shown, cx));
        column(parts)
    }

    fn list(&self, shown: &Shown, cx: &ViewCx) -> View {
        let sizes = &cx.look().size.history;
        let count = self.timeline.len();
        let above = self.timeline.above();
        let columns = self.columns.fit(cx, "history.list");
        let list = List::new("history.list", (count + above).max(1))
            .name("Versions")
            .columns(&columns)
            .row_height(sizes.row)
            .selection(&Selection::maybe(self.timeline.picked_row()))
            .show(cx, |at| {
                let version = match at.checked_sub(above) {
                    None => self.timeline.now_row(),
                    Some(at) => self.timeline.row(at, cx.now()),
                };
                match version {
                    Some(version) => row_of(&version, at, count + above, &columns, cx),
                    None => row([label("history.empty", shown.empty.as_str())]).paddings(
                        0.0,
                        0.0,
                        0.0,
                        cx.look().size.list.padding,
                    ),
                }
            })
            .first_focus();
        let [top, right, bottom, left] = sizes.list_margin;
        list.surface(Part::Sunk)
            .bar_when_needed()
            .min_height(sizes.list_min)
            .margins(top, right, bottom, left)
    }
}

/// One version in the list, with its place on the line that goes through all of them.
fn row_of(version: &Row, at: usize, count: usize, columns: &Columns, cx: &ViewCx) -> View {
    let sizes = &cx.look().size.history;
    let rail = Rail {
        first: at == 0,
        last: at + 1 == count,
        here: version.here,
        now: version.now,
    };
    let rail = View::of("", Role::None, rail)
        .height(sizes.row)
        .paddings(0.0, 0.0, 0.0, 0.0);
    columns
        .row(
            cx,
            [
                rail,
                text(version.day.as_str()),
                named(version.icon, version.title.as_str(), false)
                    .cut_end()
                    .paddings(0.0, 0.0, 0.0, 5.0),
                text(version.computer.as_str()),
                text(version.reach),
            ],
        )
        .id(version.control.as_str())
        .name(version.title.as_str())
        .value(version.reach)
}

/// A piece of the dotted line through all versions, with a mark for this one.
#[derive(Debug, PartialEq)]
struct Rail {
    first: bool,
    last: bool,
    here: bool,
    now: bool,
}

impl Control for Rail {
    fn draw(&self, cx: &mut DrawCx) {
        let place = cx.rect();
        let sizes = &cx.look.size.history;
        let (row, left, size) = (sizes.row, sizes.line_left, sizes.version);
        // The mark stands in the middle of the row, one pixel up.
        let top = ((row - size) / 2.0).floor();
        let from = if self.first { cx.px(top) } else { 0 };
        let to = if self.last {
            cx.px(top + size)
        } else {
            place.height
        };
        let x = place.x + cx.px(left);
        let line = Rect::from_edges(x, place.y + from, x + cx.px(1.0), place.y + to);
        let ink = cx.look.color(Paint::Shadow);
        cx.dotted(line, ink);
        if self.here {
            let at = Point::new(x - cx.px(1.0), place.y + cx.px(top - 1.0));
            cx.pixels(signs::HERE, at, ink);
            return;
        }
        let state = if self.now {
            State::Selected
        } else {
            State::Rest
        };
        let half = (size / 2.0).floor();
        let size = cx.px(size);
        let mark = Rect::new(x - cx.px(half), place.y + cx.px(top), size, size);
        cx.surface_as(Part::Version, state, mark);
    }

    fn focusable(&self) -> bool {
        false
    }
}

/// What is known about the row that is picked, and what going there does.
fn about(shown: &Shown, cx: &ViewCx) -> View {
    let sizes = &cx.look().size.history;
    let mut words = vec![label("history.title", shown.title.as_str()).strong()];
    if !shown.when.is_empty() {
        words.push(label("history.when", shown.when.as_str()));
    }
    let mut changed: Vec<View> = shown
        .changed
        .iter()
        .map(|text| paragraph(text.as_str()))
        .collect();
    if shown.more > 0 {
        changed.push(text(format!("and {} more", shown.more)));
    }
    if !changed.is_empty() {
        words.push(column(changed).margins(sizes.between, 0.0, 0.0, 0.0));
    }
    let mut way = Vec::new();
    if !shown.sentence.is_empty() {
        way.push(paragraph(shown.sentence.as_str()).id("history.effect"));
    }
    way.extend(shown.also.iter().map(|text| paragraph(text.as_str())));
    if let Some(older) = &shown.older {
        way.push(
            paragraph(older.as_str())
                .id("history.older")
                .ink(Paint::Warn),
        );
    }
    if !way.is_empty() {
        words.push(column(way).margins(sizes.between, 0.0, 0.0, 0.0));
    }
    let [top, right, bottom, left] = sizes.about_margin;
    let [above, end, below, start] = sizes.about_padding;
    // Nothing that a version does is ever cut off without a sign.
    scroll(
        "history.about",
        column(words).paddings(above, end, below, start),
    )
    .bar_when_needed()
    .surface(Part::Sunk)
    .height(sizes.about - top - bottom)
    .margins(top, right, bottom, left)
    .share(0.0)
    .rigid()
}

/// How long versions stay, or how far the way is, and the button that goes there.
fn foot(shown: &Shown, cx: &ViewCx) -> View {
    let sizes = &cx.look().size.history;
    let status = label("history.status", shown.status.as_str()).busy(shown.going);
    let mut line = vec![status.grow()];
    if let Some(percent) = shown.percent.filter(|_| shown.going) {
        let name = "Going there";
        line.push(parts::how_far(
            "history.progress",
            name,
            percent,
            sizes.progress,
        ));
    }
    if shown.can_stop {
        line.push(button("history.stop", "Cancel"));
    }
    line.push(
        button("history.go", "Go to this version")
            .enabled(shown.can_go)
            .on_return()
            .min_width(sizes.button),
    );
    let [top, right, bottom, left] = sizes.foot;
    row(line)
        .gap(8.0)
        .paddings(top, right, bottom, left)
        .rigid()
}

impl App for History {
    type Msg = Msg;

    fn windows(&self) -> Vec<WindowSpec> {
        let look = Look::built_in();
        let window = |window: Window| match window {
            Window::Main => Some({
                // The window makes room for a strip, until somebody makes it larger or smaller.
                let strips = 32.0 * self.timeline.strips() as f32;
                let [width, height] = look.size.open.history;
                let sizes = &look.size.history;
                let least = look.size.tool.bar
                    + sizes.list_margin[0]
                    + sizes.list_min
                    + sizes.about
                    + sizes.foot[0]
                    + look.size.changes.line
                    + sizes.foot[2];
                WindowSpec::new("main", "History", width, height + strips)
                    .min_size(440.0, least + strips * 41.0 / 32.0)
            }),
            Window::Diff => Some({
                let [width, height] = look.size.open.diff;
                WindowSpec::new("diff", "Diff", width, height)
            }),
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
                Some(at) => match at.checked_sub(self.timeline.above()) {
                    Some(at) => Action::Select(at),
                    None => Action::SelectNow,
                },
                None => return,
            },
            (_, "history.list", What::Columns(columns)) => {
                self.columns = columns;
                return;
            }
            // `Return` in the list does what the default button does.
            (_, "history.list", What::Open(_)) => Action::Go,
            (_, id, What::Activate) => match id {
                "history.back" => Action::Back,
                "history.forward" => Action::Forward,
                "history.go" => Action::Go,
                "history.stop" => Action::Stop,
                "history.return" => Action::Return,
                "history.keep" => Action::KeepVersion,
                "history.show-diff" => Action::ShowDiff,
                "history.changes" => Action::YourChanges,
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
        if reveal && let Some(at) = self.timeline.picked_row() {
            cx.reveal("main", "history.list", at);
        }
    }

    fn message(&mut self, message: Msg, cx: &mut Cx<Msg>) {
        if let Msg::Heard(heard) = message {
            let before = self.timeline.picked_row();
            let asks = self.timeline.hear(*heard);
            desk::carry_out(asks, &self.link, cx);
            let after = self.timeline.picked_row();
            if let Some(at) = after.filter(|_| before != after) {
                cx.reveal("main", "history.list", at);
            }
        }
    }

    fn row_of(&self, _: &str, list: &str, name: &str) -> Option<usize> {
        if list != "history.list" {
            return None;
        }
        self.timeline
            .find(name)
            .map(|at| at + self.timeline.above())
    }

    fn save(&self) -> serde_json::Value {
        serde_json::to_value(self.timeline.saved()).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests;
