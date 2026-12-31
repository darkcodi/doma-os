//! The windows of Your changes.

use crate::alert::Choice;
use crate::author;
use crate::changes::{
    Action, Changes, Coming, Line, MergeShown, Row, Saved, Shown, Tone, Waiting, Window,
};
use crate::desk::{self, Msg};
use crate::link::Link;
use crate::parts;
use doma_toolkit::*;

pub const APP: AppInfo = AppInfo {
    id: "changes",
    name: "Your changes",
};

/// So many lines of what isn't active yet show at once, if the window is high enough. More of them scroll.
const WAITING: usize = 4;

/// Below this width, a name doesn't fit beside three buttons.
const NARROW: f32 = 420.0;

/// How high a line of words is.
const WORDS: f32 = 16.0;

/// The room that the box and the icon take from the name of a change.
const BESIDE_NAME: f32 = 44.0;

/// Explorer resolves file addresses on disk, including `..` after a symbolic link and names that are not text.
fn profile_folder(named: Option<std::ffi::OsString>) -> String {
    match named.as_deref().map(std::path::Path::new) {
        Some(path) if path.is_absolute() => file_address(path),
        _ => "~/.config/doma".into(),
    }
}

pub struct YourChanges {
    changes: Changes,
    link: Link,
    columns: Columns,
    /// The same with a column for the computers, for a profile that holds several.
    columns_with_places: Columns,
    /// The rows that are selected in the list, for `Space`.
    selection: Selection,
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
        let sizes = &Look::built_in().size.changes;
        let change = || Column::new("change", "Change", sizes.change).gives(sizes.change_least);
        let when = || Column::new("when", "When", sizes.time).unsorted();
        let place = Column::new("where", "Where", sizes.place).unsorted();
        let columns = Columns::new([change().unsorted(), when()]);
        let columns_with_places = Columns::new([change().unsorted(), place, when()]);
        YourChanges {
            changes,
            link,
            columns,
            columns_with_places,
            selection: Selection::none(),
        }
    }

    fn act(&mut self, action: Action, cx: &mut Cx<Msg>) {
        let now = cx.now().clone();
        let asks = self.changes.act(action, &now);
        desk::carry_out(asks, &self.link, cx);
    }

    fn main_view(&self, cx: &ViewCx) -> View {
        let shown = self.changes.shown(cx.now());
        let sizes = &cx.look().size.changes;
        let compact = cx.window_size().0 < cx.look().size.tool.changes_labels;
        let sync_tool = |id: &str, icon: &str, name: &str| {
            let item = tool(id, icon);
            if compact {
                item.tip(name)
            } else {
                item.words(name)
            }
        };
        let mut parts = vec![tool_bar([
            sync_tool("changes.get-changes", "get", "Get changes").enabled(shown.new.enabled),
            sync_tool("changes.push", "push", "Push").enabled(shown.not_pushed.enabled),
            tool_line(),
            tool("changes.show-diff", "diff")
                .words("Show diff")
                .enabled(shown.can_show_diff),
            tool("changes.profile-folder", "folder").words("Profile folder"),
            tool_line(),
            tool("changes.history", "history").words("History"),
        ])];
        if let Some((text, again)) = &shown.notice {
            parts.push(if shown.needs_recovery_key {
                parts::notice_with(
                    "changes",
                    text,
                    Some(button("changes.recovery", "Recovery key…")),
                )
            } else {
                parts::notice("changes", text, *again)
            });
        }
        if !shown.firefox.is_empty() {
            parts.push(parts::about_firefox("changes", &shown.firefox));
        }
        if let Some(visit) = &shown.visit {
            parts.push(parts::visit_bar("changes", &visit.title, visit.enabled, cx));
        }
        // What isn't committed comes first. What waits elsewhere has a box only while there is something in it.
        let heading = text("Not committed").strong().margins(
            0.0,
            0.0,
            sizes.heading_below,
            sizes.heading_left,
        );
        let mut page = vec![heading.rigid(), self.list(&shown, cx), message(&shown, cx)];
        if !shown.waiting.is_empty() {
            page.push(not_active(
                &shown,
                self.waiting_lines(cx.window_size().1),
                cx,
            ));
        }
        if shown.not_pushed.boxed {
            page.push(boxed_line("changes.not-pushed", &shown.not_pushed, cx));
        }
        if shown.new.boxed {
            page.push(boxed_line("changes.new", &shown.new, cx));
        }
        parts.push(column(page).padding(sizes.padding).grow());
        parts.push(status(&shown));
        column(parts).id("changes.window")
    }

    fn list(&self, shown: &Shown, cx: &ViewCx) -> View {
        let sizes = &cx.look().size.changes;
        let count = shown.changes.len();
        let places = self.changes.several();
        let columns = match places {
            true => &self.columns_with_places,
            false => &self.columns,
        };
        let columns = columns.fit(cx, "changes.changes");
        let list = List::new("changes.changes", count.max(1))
            .name("Not committed")
            .columns(&columns)
            .selection(&self.selection)
            .many()
            .menu_on_rows();
        let list = list.show(cx, |at| match shown.changes.get(at) {
            Some(change) => row_of(change, &columns, places, cx),
            None => row([label("changes.nothing", shown.changes_empty.as_str())]).paddings(
                0.0,
                0.0,
                0.0,
                cx.look().size.list.padding,
            ),
        });
        list.surface(Part::Sunk)
            .min_height(sizes.list_min)
            .bar_when_needed()
            .with_menu()
    }

    /// The room that the boxes and strips take, besides the lines of what isn't active yet.
    fn beside_the_list(&self) -> f32 {
        let look = Look::built_in();
        let sizes = &look.size.changes;
        let [top, _, bottom, _] = sizes.box_padding;
        let there = self.changes.there();
        let boxes =
            usize::from(there.waiting > 0) + usize::from(there.not_pushed) + usize::from(there.new);
        let lines = usize::from(there.not_pushed) + usize::from(there.new);
        boxes as f32 * (sizes.box_above + top + bottom)
            + (lines + there.strips) as f32 * sizes.line
            + there.strips as f32 * 9.0
            + there.more_sentences as f32 * WORDS
    }

    /// How many lines of what isn't active yet fit into a window of this height.
    fn waiting_lines(&self, height: f32) -> usize {
        let look = Look::built_in();
        let least = least_height(look) + self.beside_the_list();
        let room = (height - least) / look.size.changes.line;
        (room.max(0.0) as usize).clamp(1, WAITING)
    }

    /// The window is as high as what is in it needs, until somebody makes it larger or smaller.
    fn height(&self) -> f32 {
        let look = Look::built_in();
        let usual = look.size.open.changes[1];
        let lines = self.changes.there().waiting.min(WAITING);
        let more = self.beside_the_list() + lines as f32 * look.size.changes.line;
        // The list leaves room for one box.
        let sizes = &look.size.changes;
        let one = sizes.box_above + sizes.box_padding[0] + sizes.line + sizes.box_padding[2];
        usual + (more - one).max(0.0)
    }

    fn least(&self) -> f32 {
        let look = Look::built_in();
        let sizes = &look.size.changes;
        // A name and two lines about what went wrong. The buttons are below them in a window as narrow as that.
        let there = self.changes.there();
        let lines = there.waiting.min(3) + usize::from(there.failed);
        let gaps = lines.saturating_sub(1) as f32 * sizes.line_gap;
        let least = least_height(look)
            + self.beside_the_list()
            + lines as f32 * sizes.line
            + gaps
            + there.wrapped as f32 * WORDS;
        // In the usual width, sentences take less room.
        least.min(self.height())
    }
}

/// The least height of the window with nothing in it but the list and the message.
fn least_height(look: &Look) -> f32 {
    let sizes = &look.size.changes;
    look.size.tool.bar
        + look.size.list.status
        + 2.0 * sizes.padding
        + WORDS
        + sizes.heading_below
        + sizes.list_min
        + sizes.message_above
        + sizes.line
}

fn ink(tone: Tone, view: View) -> View {
    match tone {
        Tone::Plain => view,
        Tone::Soft => view.soft(),
        Tone::Good => view.ink(Paint::Yes),
        Tone::Bad => view.ink(Paint::Warn),
    }
}

/// One change that isn't committed.
fn row_of(change: &Row, columns: &Columns, places: bool, cx: &ViewCx) -> View {
    let icon = icon_as(Icon {
        name: parts::change_icon(&change.key).into(),
        size: 16.0,
        temporary: false,
        dims: true,
    });
    let tick = tick(change.control.as_str(), change.text.as_str(), change.ticked)
        .profile_key(change.key.as_str());
    let before = row([tick, icon]).gap(5.0).margins(0.0, 0.0, 0.0, 2.0);
    let room = columns.get("change").map_or(0.0, |column| column.width) - BESIDE_NAME;
    let name = named_with(before, change.text.as_str())
        .cut_end()
        .when(parts::is_long(&change.text, room), |view| {
            view.tooltip(change.text.as_str())
        });
    let when = text(change.time.as_str());
    let line = match places {
        true => columns.row(cx, [name, text(change.place.as_str()), when]),
        false => columns.row(cx, [name, when]),
    };
    line.name(change.text.as_str())
}

fn message(shown: &Shown, cx: &ViewCx) -> View {
    let sizes = &cx.look().size.changes;
    row([
        text("Message")
            .margins(0.0, 0.0, 0.0, sizes.heading_left)
            .rigid(),
        text_field("changes.message", shown.message.as_str())
            .name("Message")
            .hint(shown.hint)
            .first_focus()
            .grow(),
        button("changes.commit", "Commit")
            .enabled(shown.can_commit)
            .on_return()
            .width(sizes.button),
    ])
    .gap(sizes.gap)
    .margins(sizes.message_above, 0.0, 0.0, 0.0)
    .rigid()
}

/// A box for what waits elsewhere.
fn boxed(id: &str, title: &str, content: Vec<View>, cx: &ViewCx) -> View {
    let sizes = &cx.look().size.changes;
    let [top, right, bottom, left] = sizes.box_padding;
    group(id, title, content)
        .paddings(top, right, bottom, left)
        .margins(sizes.box_above, 0.0, 0.0, 0.0)
}

/// A box with a line of text and a button at its end.
fn boxed_line(id: &str, line: &Line, cx: &ViewCx) -> View {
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
        button(format!("{id}.button"), line.button.as_str())
            .enabled(line.enabled)
            .min_width(sizes.button),
    ])
    .gap(sizes.gap)
    .min_height(sizes.line);
    boxed(&format!("{id}.box"), &line.title, vec![content], cx)
}

fn not_active(shown: &Shown, most: usize, cx: &ViewCx) -> View {
    let sizes = &cx.look().size.changes;
    let rows = column(shown.waiting.iter().map(|waiting| waits(waiting, cx))).gap(sizes.line_gap);
    let tall = |waiting: &Waiting| {
        1 + 2 * usize::from(waiting.error.is_some()) + usize::from(waiting.note.is_some())
    };
    let lines = shown.waiting.iter().map(tall).sum::<usize>();
    // Nobody knows how long an error is. If the window is too low for it, it scrolls and doesn't push the rest out.
    let content = scroll("changes.waiting", rows)
        .bar_when_needed()
        .share(0.0)
        .when(lines > most, |view| {
            view.max_height(most as f32 * sizes.line)
        });
    let [top, _, bottom, _] = sizes.box_padding;
    boxed("changes.waiting.box", "Not active yet", vec![content], cx)
        .min_height(top + sizes.line + bottom)
        .share(0.0)
}

/// One change that isn't active yet: its name, where it stands, and what can be done now.
fn waits(waiting: &Waiting, cx: &ViewCx) -> View {
    let look = cx.look();
    let sizes = &look.size.changes;
    let picture = match &waiting.app {
        Some(app) => parts::app_icon(app),
        None => parts::change_icon(&waiting.key),
    };
    let what = row([icon(picture, 16.0), text(waiting.name.as_str()).grow()]).gap(sizes.line_gap);
    let slug = crate::words::slug(&waiting.key);
    let mut line = Vec::new();
    if !waiting.state.is_empty() {
        let state = label(format!("changes.state.{slug}"), waiting.state.as_str()).rigid();
        line.push(ink(waiting.tone, state));
    }
    if let Some(percent) = waiting.percent {
        let id = format!("changes.progress.{slug}");
        line.push(parts::how_far(id, &waiting.name, percent, sizes.progress));
    }
    line.extend(
        waiting
            .buttons
            .iter()
            .map(|b| button(b.id.as_str(), b.label)),
    );
    // One line and no more. In a height that is only the least, its words are rounded another way than the name.
    let line = row(line).gap(6.0).height(sizes.line).rigid();
    // Three buttons and a name are too much for one line in a narrow window. Then the buttons get one of their own.
    let mut lines = if waiting.buttons.len() > 2 && cx.window_size().0 < NARROW {
        vec![what.min_height(sizes.line), line.justify(Justify::End)]
    } else {
        vec![
            row([what.grow(), line])
                .gap(sizes.gap)
                .min_height(sizes.line),
        ]
    };
    let left = look.size.icon_small + sizes.line_gap;
    if let Some(error) = &waiting.error {
        let error = paragraph(error.as_str())
            .id(format!("changes.error.{slug}"))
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

fn status(shown: &Shown) -> View {
    let id = if shown.waiting.is_empty() {
        "changes.waiting"
    } else {
        "changes.status"
    };
    let mut words = vec![label(id, shown.active.as_str()).rigid()];
    if !shown.not_pushed.boxed {
        words.push(label("changes.not-pushed", shown.not_pushed.text.as_str()).grow());
    }
    // In a narrow window, the end of the words gives way to what stands beside them.
    let mut parts = vec![row(words).gap(4.0).max_width(Len::Part(1.0))];
    if !shown.new.boxed && !shown.new.text.is_empty() {
        parts.push(label("changes.new", shown.new.text.as_str()));
    }
    status_bar(parts)
}

fn log_window(key: &str, title: &str, look: &Look) -> WindowSpec {
    let [width, height] = look.size.open.diff;
    WindowSpec::new(key, title, width, height)
}

/// **Get changes**: what would change, and one choice for each question.
fn merge_view(merge: &MergeShown, cx: &ViewCx) -> View {
    let look = cx.look();
    let mut words = vec![paragraph(merge.text.as_str()).id("merge.text")];
    if !merge.changes.is_empty() {
        let item = |coming: &Coming| parts::Item {
            text: coming.text.clone(),
            always: coming.sensitive,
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
    let questions = column(questions).gap(7.0);
    words.push(if merge.questions.len() > 3 {
        scroll("merge.questions", questions.paddings(0.0, 8.0, 0.0, 0.0))
            .height(260.0)
            .margins(8.0, 0.0, 0.0, 0.0)
            .rigid()
    } else {
        questions.margins(8.0, 0.0, 0.0, 0.0)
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
            look.size.changes.progress,
        ));
    }
    let buttons = vec![
        button("merge.confirm", "Get changes")
            .enabled(merge.can_take)
            .on_return()
            .first_focus(),
        button("merge.cancel", "Cancel").on_escape(),
    ];
    dialog("laptop", [column(words)], buttons)
}

impl App for YourChanges {
    type Msg = Msg;

    fn windows(&self) -> Vec<WindowSpec> {
        let look = Look::built_in();
        let window = |window: Window| match window {
            Window::Main => Some(
                WindowSpec::new(
                    "main",
                    "Your changes",
                    look.size.open.changes[0],
                    self.height(),
                )
                .min_size(360.0, self.least()),
            ),
            Window::Author => Some(author::Editor::window("main", true)),
            Window::Diff => Some(log_window("diff", "Diff", look)),
            Window::Details => Some(log_window("details", "Details", look).min_size(300.0, 160.0)),
            Window::Merge => {
                let width = look.size.open.get_changes[0];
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
                    column([long_text("details.log", log)
                        .name("Details")
                        .surface(Part::Diff)])
                    .surface(Part::Sunk)
                    .grow(),
                    status_bar([label("details.footer", name)]),
                ])
            }),
            "merge" => self
                .changes
                .merge_shown()
                .map(|merge| merge_view(&merge, cx)),
            author::WINDOW => self
                .changes
                .author
                .as_ref()
                .map(|(editor, _)| editor.view(true)),
            "alert" => self.changes.alert().map(parts::alert_view),
            _ => Some(self.main_view(cx)),
        };
        shown.unwrap_or_else(View::new)
    }

    /// The menu of the list: of what is selected in it, or else of all of it.
    fn menu(&self, _window: &str, id: &str) -> Vec<MenuItem> {
        if id != "changes.changes" {
            return Vec::new();
        }
        let blocked = !self.changes.can_discard();
        let selected = self.selected();
        if selected.is_empty() {
            return vec![MenuItem::new("changes.discard-all", "Discard all…").disabled(blocked)];
        }
        let ticked = selected.iter().all(|(_, ticked)| *ticked);
        vec![
            MenuItem::new("changes.include", "Include in commit")
                .keys("Space")
                .checked(ticked),
            MenuItem::line(),
            MenuItem::new("changes.discard", "Discard…")
                .keys("Delete")
                .disabled(blocked),
        ]
    }

    fn event(&mut self, event: Event, cx: &mut Cx<Msg>) {
        if event.window == author::WINDOW {
            if let Some((editor, _)) = &mut self.changes.author {
                match editor.event(&event) {
                    Some(author::Done::Cancel) => self.act(Action::Close(Window::Author), cx),
                    Some(author::Done::Save(value)) => self.act(Action::SaveAuthor(value), cx),
                    None => {}
                }
            }
            return;
        }
        let action = match (event.window.as_str(), event.id.as_str(), event.what) {
            ("alert", _, What::Close | What::Cancel) => Action::Close(Window::Alert),
            ("alert", id, What::Activate) => {
                match self.changes.alert().and_then(|alert| alert.choice(id)) {
                    Some(choice) => {
                        // The rows below move up, and nobody has chosen those.
                        if matches!(choice, Choice::Discard(_)) {
                            self.selection = Selection::none();
                        }
                        Action::Choose(choice)
                    }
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
            (_, "changes.changes", What::Select(selection)) => {
                self.selection = selection;
                return;
            }
            (_, "changes.changes", What::Columns(columns)) => {
                match self.changes.several() {
                    true => self.columns_with_places = columns,
                    false => self.columns = columns,
                }
                return;
            }
            (_, "changes.changes", What::Open(_)) => Action::ShowDiff,
            ("main", "", What::Key(press)) if press.is(Key::Char(' ')) => {
                for (id, _) in self.selected() {
                    self.act(Action::Tick(id), cx);
                }
                return;
            }
            ("main", "", What::Key(press)) if press.is(Key::Delete) => self.discard_selected(),
            // All of them get the same tick, whatever each one had.
            (_, "changes.include", What::Activate) => {
                let selected = self.selected();
                let all = selected.iter().all(|(_, ticked)| *ticked);
                for (id, _) in selected.into_iter().filter(|(_, ticked)| *ticked == all) {
                    self.act(Action::Tick(id), cx);
                }
                return;
            }
            (_, id, What::Change(Value::Bool(_))) => match self.change_of(id, cx) {
                Some(tick) => tick,
                None => return,
            },
            (_, id, What::Activate) => match id {
                "changes.get-changes" | "changes.new.button" => Action::GetChanges,
                "changes.push" | "changes.not-pushed.button" => Action::Push,
                "changes.show-diff" => Action::ShowDiff,
                "changes.history" => Action::History,
                "changes.profile-folder" => {
                    Action::ProfileFolder(profile_folder(std::env::var_os("DOMA_PROFILE")))
                }
                "changes.recovery" => Action::RecoveryKey,
                "changes.commit" => Action::Commit,
                "changes.discard" => self.discard_selected(),
                "changes.discard-all" => Action::Discard(self.all()),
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
    /// The changes that are selected in the list: the ID, and whether it goes into the next version.
    fn selected(&self) -> Vec<(String, bool)> {
        let all = self.changes.picks();
        let rows = self.selection.rows().filter_map(|at| all.get(at));
        rows.map(|(id, ticked)| ((*id).into(), *ticked)).collect()
    }

    fn all(&self) -> Vec<String> {
        let all = self.changes.picks().into_iter();
        all.map(|(id, _)| id.into()).collect()
    }

    fn discard_selected(&self) -> Action {
        Action::Discard(self.selected().into_iter().map(|(id, _)| id).collect())
    }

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
