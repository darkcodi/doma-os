//! The windows of Your changes.

use crate::changes::{Action, Changes, Line, MergeShown, Saved, Shown, Tone, Waiting, Window};
use crate::desk::{self, Msg};
use crate::link::Link;
use crate::parts;
use doma_toolkit::*;

pub const APP: AppInfo = AppInfo {
    id: "changes",
    name: "Your changes",
};

/// So many changes that aren't active yet show at once, if the window is high enough. More of them scroll.
const WAITING: usize = 4;

/// The height that the rest of the window needs, besides the lines of what isn't active yet.
const REST: f32 = 306.0;
/// What a strip above everything adds to that.
const STRIP: f32 = 46.0;

/// How wide the bar beside a build is.
const BAR: f32 = 120.0;

/// Below this width, a name doesn't fit beside three buttons.
const NARROW: f32 = 420.0;

pub struct YourChanges {
    changes: Changes,
    link: Link,
}

impl YourChanges {
    pub fn new(start: Start, cx: &mut Cx<Msg>) -> YourChanges {
        YourChanges::on(None, start, cx)
    }

    /// Talks to services on another bus than the session's. For tests.
    pub fn on(bus: Option<String>, start: Start, cx: &mut Cx<Msg>) -> YourChanges {
        let link = desk::connect(bus, cx);
        let (changes, asks) = Changes::start(start.saved_as::<Saved>());
        desk::carry_out(asks, &link, cx);
        YourChanges { changes, link }
    }

    fn act(&mut self, action: Action, cx: &mut Cx<Msg>) {
        let now = cx.now().clone();
        let asks = self.changes.act(action, &now);
        desk::carry_out(asks, &self.link, cx);
    }

    fn main_view(&self, cx: &ViewCx) -> View {
        let shown = self.changes.shown(cx.now());
        let mut parts = Vec::new();
        if let Some((text, again)) = &shown.notice {
            parts.push(parts::notice("changes", text, *again));
        }
        if let Some(visit) = &shown.visit {
            parts.push(parts::visit_bar("changes", &visit.title, visit.enabled, cx));
        }
        parts.push(section(
            true,
            "changes.new",
            &shown.new,
            "changes.get-changes",
            cx,
        ));
        parts.push(not_active(&shown, cx));
        parts.push(not_committed(&shown, cx));
        parts.push(section(
            false,
            "changes.not-pushed",
            &shown.not_pushed,
            "changes.push",
            cx,
        ));
        column(parts).id("changes.window")
    }
}

fn boxed(first: bool, heading: &str, content: Vec<View>, cx: &ViewCx) -> View {
    let sizes = &cx.look().size.changes;
    let [top, right, bottom, left] = sizes.section;
    let heading = text(heading)
        .strong()
        .margins(0.0, 0.0, sizes.heading_below, 0.0)
        .rigid();
    column(std::iter::once(heading).chain(content))
        .paddings(top, right, bottom, left)
        .when(!first, |view| view.surface(Part::Section))
}

fn ink(tone: Tone, view: View) -> View {
    match tone {
        Tone::Plain => view,
        Tone::Soft => view.soft(),
        Tone::Good => view.ink(Paint::Yes),
        Tone::Bad => view.ink(Paint::Warn),
    }
}

/// A heading, and a line of text with a button at its end.
fn section(first: bool, id: &str, line: &Line, button_id: &str, cx: &ViewCx) -> View {
    let sizes = &cx.look().size.changes;
    let words = label(id, line.text.as_str());
    // Bad news can be longer than one line.
    let words = if line.tone == Tone::Bad {
        words.wrapped()
    } else {
        words
    };
    let content = row([
        ink(line.tone, words.grow()),
        button(button_id, line.button.as_str()).enabled(line.enabled),
    ])
    .gap(sizes.line_gap)
    .min_height(sizes.line);
    boxed(first, &line.title, vec![content], cx).rigid()
}

fn not_active(shown: &Shown, cx: &ViewCx) -> View {
    let sizes = &cx.look().size.changes;
    let content = if shown.waiting.is_empty() {
        row([label("changes.waiting", shown.waiting_empty.as_str()).soft()]).min_height(sizes.line)
    } else {
        let rows = column(shown.waiting.iter().map(|waiting| waits(waiting, cx)));
        let tall = |waiting: &Waiting| {
            1 + 2 * usize::from(waiting.error.is_some()) + usize::from(waiting.note.is_some())
        };
        // The changes below need room, too, and so does the button that pushes.
        let strips = usize::from(shown.visit.is_some()) + usize::from(shown.notice.is_some());
        let room = cx.window_size().1 - REST - STRIP * strips as f32;
        let most = ((room / sizes.line) as usize).clamp(2, WAITING);
        if shown.waiting.iter().map(tall).sum::<usize>() > most {
            // The next step has a second border around it, which is cut off at the edge of what scrolls.
            let around = cx.look().size.button.default_side;
            scroll("changes.waiting", rows.paddings(around, around, 0.0, 0.0))
                .height(most as f32 * sizes.line + around)
                .margins(-around, 0.0, 0.0, 0.0)
                .bar_when_needed()
                .rigid()
        } else {
            rows
        }
    };
    boxed(false, "Not active yet", vec![content], cx).rigid()
}

fn waits(waiting: &Waiting, cx: &ViewCx) -> View {
    let look = cx.look();
    let sizes = &look.size.changes;
    let picture = waiting.app.as_deref().map_or("updates", parts::app_icon);
    let what = row([
        icon(picture, look.size.icon_small),
        text(waiting.name.as_str()).grow(),
    ])
    .gap(sizes.line_gap);
    let mut line = Vec::new();
    if !waiting.state.is_empty() {
        let id = format!("changes.state.{}", crate::words::slug(&waiting.key));
        line.push(ink(waiting.tone, label(id, waiting.state.as_str()).rigid()));
    }
    if let Some(percent) = waiting.percent {
        let id = format!("changes.progress.{}", crate::words::slug(&waiting.key));
        line.push(parts::how_far(id, &waiting.name, percent, BAR));
    }
    let side = look.size.button.default_side;
    line.extend(waiting.buttons.iter().map(|b| {
        // It looks like the next step, but `Return` in the message commits and never activates anything.
        let next = |view: View| {
            view.surface(Part::ButtonDefault)
                .margins(0.0, side, 0.0, side)
        };
        button(b.id.as_str(), b.label).when(b.main, next)
    }));
    let line = row(line).gap(sizes.line_gap).min_height(sizes.line).rigid();
    // Three buttons and a name are too much for one line in a narrow window. Then the buttons get one of their own.
    let mut lines = if waiting.buttons.len() > 2 && cx.window_size().0 < NARROW {
        vec![what.min_height(sizes.line), line.justify(Justify::End)]
    } else {
        vec![
            row([what.grow(), line])
                .gap(sizes.line_gap)
                .min_height(sizes.line),
        ]
    };
    let left = look.size.icon_small + sizes.line_gap;
    if let Some(error) = &waiting.error {
        let id = format!("changes.error.{}", crate::words::slug(&waiting.key));
        let error = paragraph(error.as_str())
            .id(id)
            .ink(Paint::Warn)
            .margins(1.0, 0.0, 4.0, left);
        // It belongs to the name, and the buttons to both.
        lines.insert(1, error);
    }
    if let Some(note) = &waiting.note {
        lines.push(
            paragraph(note.as_str())
                .id("changes.needs-restart")
                .soft()
                .margins(1.0, 0.0, 4.0, left),
        );
    }
    column(lines)
}

fn not_committed(shown: &Shown, cx: &ViewCx) -> View {
    let sizes = &cx.look().size;
    let list = if shown.changes.is_empty() {
        let nothing = column([paragraph(shown.changes_empty.as_str())
            .id("changes.nothing")
            .soft()]);
        scroll(
            "changes.changes",
            nothing.paddings(5.0, sizes.list.padding, 5.0, sizes.list.padding),
        )
    } else {
        let rows = shown.changes.iter().map(|change| {
            check_box(change.control.as_str(), change.text.as_str(), change.ticked)
                .profile_key(change.key.as_str())
        });
        scroll(
            "changes.changes",
            column(rows).paddings(4.0, sizes.list.padding, 4.0, sizes.list.padding),
        )
    };
    let message = row([
        text("Message").rigid(),
        text_field("changes.message", shown.message.as_str())
            .name("Message")
            .hint(shown.hint)
            .grow(),
    ])
    .gap(8.0)
    .margins(9.0, 0.0, 8.0, 0.0)
    .rigid();
    let foot = buttons([
        button("changes.show-diff", "Show diff").enabled(shown.can_show_diff),
        button("changes.commit", "Commit").enabled(shown.can_commit),
    ]);
    let content = vec![
        list.surface(Part::Sunk).min_height(sizes.row * 2.0),
        message,
        foot,
    ];
    boxed(false, "Not committed", content, cx).grow()
}

/// **Get changes**: what would change, and one choice for each question.
fn merge_view(merge: &MergeShown, cx: &ViewCx) -> View {
    let look = cx.look();
    let mut words = vec![paragraph(merge.text.as_str()).id("merge.text").strong()];
    if !merge.changes.is_empty() {
        let item = |text: &String| parts::Item {
            text: text.clone(),
            ..parts::Item::default()
        };
        let items: Vec<parts::Item> = merge.changes.iter().map(item).collect();
        let list = parts::lines("merge.changes", "What would change", &items, 6, cx);
        words.push(list.margins(9.0, 1.0, 0.0, 1.0));
    }
    let questions = merge.questions.iter().map(|question| {
        let sides = question.sides.iter().map(|side| {
            let mut words = RichText::new().plain(&side.text);
            if !side.from.is_empty() {
                words = words.plain("\u{2002}").soft(&side.from);
            }
            radio(side.control.as_str(), words, side.picked)
        });
        let id = format!("merge.question.{}", crate::words::slug(&question.id));
        group(
            id.as_str(),
            question.title.as_str(),
            [radios(
                format!("{id}.sides"),
                question.title.as_str(),
                sides,
            )],
        )
    });
    let questions = column(questions).gap(20.0).margins(12.0, 0.0, 0.0, 0.0);
    words.push(if merge.questions.len() > 3 {
        scroll("merge.questions", questions.paddings(0.0, 8.0, 0.0, 0.0))
            .height(260.0)
            .rigid()
    } else {
        questions
    });
    if !merge.note.is_empty() {
        words.push(
            ink(merge.tone, paragraph(merge.note.as_str()).id("merge.note"))
                .margins(9.0, 0.0, 9.0, 0.0),
        );
    }
    if let Some(percent) = merge.percent {
        words.push(parts::how_far(
            "merge.progress",
            "Getting the changes",
            percent,
            BAR,
        ));
    }
    let buttons = vec![
        button("merge.cancel", "Cancel").on_escape(),
        button("merge.confirm", "Get changes")
            .enabled(merge.can_take)
            .on_return()
            .first_focus(),
    ];
    let height = look.size.open.get_changes[1] - parts::frame(look);
    dialog("laptop", [column(words)], buttons)
        .when(!merge.questions.is_empty(), |view| view.min_height(height))
}

impl App for YourChanges {
    type Msg = Msg;

    fn windows(&self) -> Vec<WindowSpec> {
        let look = Look::built_in();
        let window = |window: Window| match window {
            Window::Main => Some(
                WindowSpec::framed("main", "Your changes", look.size.open.changes)
                    .min_size(360.0, 420.0),
            ),
            Window::Diff => {
                Some(WindowSpec::framed("diff", "Diff", look.size.open.diff).beside("main"))
            }
            Window::Details => Some(
                WindowSpec::framed("details", "Details", look.size.open.diff)
                    .min_size(300.0, 160.0),
            ),
            Window::Merge => {
                let width = look.size.open.get_changes[0] - parts::frame(look);
                Some(WindowSpec::dialog("merge", "Get changes", "main", width))
            }
            Window::Alert => self
                .changes
                .alert()
                .map(|alert| WindowSpec::alert("alert", alert.title.as_str(), "main")),
        };
        self.changes
            .windows()
            .into_iter()
            .filter_map(window)
            .collect()
    }

    fn view(&self, window: &str, cx: &ViewCx) -> View {
        let shown = match window {
            "diff" => self
                .changes
                .diff_shown()
                .map(|diff| parts::diff_window(&diff.diff, &diff.empty, &diff.footer)),
            "details" => self.changes.details_shown().map(|(name, log)| {
                column([
                    long_text("details.log", log)
                        .name("Details")
                        .surface(Part::Diff),
                    status_bar([label("details.footer", name).grow()]),
                ])
            }),
            "merge" => self
                .changes
                .merge_shown()
                .map(|merge| merge_view(&merge, cx)),
            "alert" => self.changes.alert().map(parts::alert_view),
            _ => Some(self.main_view(cx)),
        };
        shown.unwrap_or_else(View::new)
    }

    fn event(&mut self, event: Event, cx: &mut Cx<Msg>) {
        let action = match (event.window.as_str(), event.id.as_str(), event.what) {
            ("alert", _, What::Close | What::Cancel) => Action::Close(Window::Alert),
            ("alert", id, What::Activate) => {
                match self.changes.alert().and_then(|alert| alert.choice(id)) {
                    Some(choice) => Action::Choose(choice),
                    None => return,
                }
            }
            ("diff", _, What::Close | What::Cancel) => Action::Close(Window::Diff),
            ("details", _, What::Close | What::Cancel) => Action::Close(Window::Details),
            ("merge", _, What::Close | What::Cancel) => Action::Close(Window::Merge),
            ("merge", id, what) => match (id, what) {
                ("merge.cancel", What::Activate) => Action::Close(Window::Merge),
                ("merge.confirm", What::Activate) => Action::Take,
                (id, What::Change(_) | What::Activate) => match self.side(id) {
                    Some(pick) => pick,
                    None => return,
                },
                _ => return,
            },
            ("main", "", What::Close) => {
                cx.quit();
                return;
            }
            ("main", "", What::Active(true)) => Action::Seen,
            (_, "changes.message", What::Change(Value::Text(text))) => Action::Message(text),
            (_, "changes.message", What::Submit) => Action::Commit,
            (_, id, What::Change(Value::Bool(_))) => match self.change_of(id, cx) {
                Some(tick) => tick,
                None => return,
            },
            (_, id, What::Activate) => match id {
                "changes.get-changes" => Action::GetChanges,
                "changes.push" => Action::Push,
                "changes.show-diff" => Action::ShowDiff,
                "changes.commit" => Action::Commit,
                "changes.return" => Action::Return,
                "changes.keep" => Action::KeepVersion,
                "changes.again" => Action::Again,
                id => match self.waiting_action(id, cx) {
                    Some(action) => action,
                    None => return,
                },
            },
            _ => return,
        };
        self.act(action, cx);
    }

    fn message(&mut self, message: Msg, cx: &mut Cx<Msg>) {
        match message {
            Msg::Heard(heard) => {
                let now = cx.now().clone();
                let asks = self.changes.hear(*heard, &now);
                desk::carry_out(asks, &self.link, cx);
            }
            Msg::Tick => self.changes.tick(),
        }
    }

    fn save(&self) -> serde_json::Value {
        serde_json::to_value(self.changes.saved()).unwrap_or_default()
    }
}

impl YourChanges {
    fn side(&self, control: &str) -> Option<Action> {
        let questions = self.changes.merge_shown()?.questions;
        questions.into_iter().find_map(|question| {
            let side = question.sides.iter().find(|side| side.control == control)?;
            Some(Action::Pick(question.id.clone(), side.keep.into()))
        })
    }

    fn change_of(&self, control: &str, cx: &Cx<Msg>) -> Option<Action> {
        let rows = self.changes.shown(cx.now()).changes;
        let row = rows.into_iter().find(|row| row.control == control)?;
        Some(Action::Tick(row.id))
    }

    /// The buttons beside what isn't active yet bring their own actions.
    fn waiting_action(&self, control: &str, cx: &Cx<Msg>) -> Option<Action> {
        let rows = self.changes.shown(cx.now()).waiting;
        let button = rows
            .into_iter()
            .flat_map(|row| row.buttons)
            .find(|button| button.id == control)?;
        Some(button.action)
    }
}

#[cfg(test)]
mod tests;
