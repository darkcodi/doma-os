//! How the taskbar looks. Every size and color comes from the look, and every word from the model.

use crate::controls::{Arrow, Frames, Knob, Marked};
use crate::model::apps::Icon;
use crate::model::changes::{Changes, Line, Tone};
use crate::model::clock::{Month, WEEKDAYS};
use crate::model::menu::{Entry, Kind as Sort};
use crate::model::tray::{Item, ItemStatus, Picture as ItemPicture, Sign};
use crate::model::windows::{Page, Row, WindowRow};
use crate::model::{Question, Taskbar};
use crate::pictures::Pictures;
use doma_toolkit::*;
use std::sync::Arc;

/// From a sign in the tray to its menu.
const BELOW_TRAY: f32 = 4.0;
/// The month below the clock ends where the clock does. This wide it is on most days.
const MONTH_WIDTH: f32 = 207.0;
/// So many lines of a missed notification show at once. Longer ones scroll.
const MOST_LINES: usize = 14;

/// The place below a control where its popup opens, `width` wide and with the control's right edge.
pub fn place_of(control: &str) -> String {
    format!("{control}.place")
}

fn popup_place(control: &str, width: f32) -> View {
    View::new()
        .id(place_of(control))
        .pinned(Len::Auto, Len::Auto, 0.0, -BELOW_TRAY)
        .size(width, 1.0)
}

/// Everything the drawing needs besides the model.
pub struct Shown<'a> {
    pub model: &'a Taskbar,
    pub pictures: &'a Pictures,
    /// The pictures of tray icons, by the key of the icon.
    pub items: &'a std::collections::HashMap<String, Arc<Picture>>,
    /// The control whose popup is open.
    pub open: Option<&'a str>,
    /// The line of the popup that is marked.
    pub hot: Option<&'a str>,
}

impl Shown<'_> {
    pub fn bar(&self, cx: &ViewCx) -> View {
        let sizes = &cx.look().size.deskbar;
        let mut parts = vec![self.menu_button(cx), self.tray(cx)];
        parts.extend(self.missed(cx));
        parts.push(self.changes(cx));
        parts.push(self.pager(cx));
        parts.extend(self.apps(cx));
        column(parts)
            .id("taskbar")
            .role(Kit::Pane)
            .name("Taskbar")
            .surface(Part::Deskbar)
            .paddings(0.0, 0.0, sizes.bottom, sizes.left)
    }

    fn menu_button(&self, cx: &ViewCx) -> View {
        let sizes = &cx.look().size.deskbar;
        let mut button = row([
            icon("doma", cx.look().size.icon_medium),
            text("Doma"),
            spacer(),
            View::of("", Role::None, Arrow).rigid(),
        ])
        .gap(sizes.menu_gap)
        .paddings(0.0, sizes.menu_right, 0.0, sizes.menu_left)
        .height(sizes.menu)
        .surface(Part::DeskbarMenu)
        .id("taskbar.start")
        .role(Kit::Button)
        .name("Doma")
        .with_menu();
        button.control = Some(std::rc::Rc::new(Knob {
            // The menu begins right below the line under the button.
            menu: Some(1.0),
            // A shortcut leads here.
            by_key: self.model.is_by_key(),
            ..Knob::default()
        }));
        button
    }

    /// The parts below the menu button keep these distances.
    fn beside(&self, view: View, above: f32, cx: &ViewCx) -> View {
        let sizes = &cx.look().size.deskbar;
        view.margins(above, sizes.side_right, 0.0, sizes.side_left)
    }

    fn tray(&self, cx: &ViewCx) -> View {
        let sizes = &cx.look().size.deskbar;
        let signs = self
            .model
            .signs()
            .into_iter()
            .map(|sign| self.sign(sign, cx));
        let time = crate::model::clock::time(self.model.now());
        let clock = knob(
            row([
                text(time.clone()),
                popup_place("taskbar.clock", MONTH_WIDTH),
            ])
            .height(sizes.tray_glyph),
            Knob::default(),
        )
        .id("taskbar.clock")
        .role(Kit::Button)
        .name(time)
        .tooltip(crate::model::clock::date(self.model.now()))
        .expanded(self.open == Some("taskbar.clock"));
        let first = row(signs.chain([spacer(), clock]))
            .gap(sizes.tray_gap)
            .height(sizes.tray - 2.0);
        let items = self.model.items();
        let sharing = self.model.sharing();
        let mut lines = vec![first];
        if !items.is_empty() || sharing.is_some() {
            // The sign that somebody is watching comes before all others.
            let items = sharing
                .into_iter()
                .map(|sign| self.sign(sign, cx))
                .chain(items.into_iter().map(|(id, item)| self.item(id, item, cx)));
            lines.push(
                row(items)
                    .wrap()
                    .gap(sizes.tray_gap)
                    .line_gap(sizes.tray_gap)
                    .paddings(0.0, 0.0, 2.0, 0.0),
            );
        }
        let tray = column(lines).surface(Part::DeskbarTray).paddings(
            0.0,
            sizes.tray_right,
            0.0,
            sizes.tray_left,
        );
        self.beside(tray, sizes.above_part, cx)
    }

    fn sign(&self, sign: Sign, cx: &ViewCx) -> View {
        let size = cx.look().size.deskbar.tray_glyph;
        let popup = sign.slides;
        let drawing = View::of(
            "",
            Role::None,
            Glyph {
                name: sign.glyph.into(),
                width: None,
                paint: sign.alarm.then_some(Paint::No),
                off: !sign.on,
            },
        );
        let place = popup.then(|| popup_place(sign.id, size));
        let mut view = knob(
            row(std::iter::once(drawing).chain(place))
                .justify(Justify::Center)
                .size(size, size),
            Knob {
                menu: (!popup).then_some(BELOW_TRAY),
                wheel: popup,
                ..Knob::default()
            },
        )
        .rigid()
        .surface(Part::DeskbarGlyph)
        .id(sign.id)
        .role(Kit::Button)
        .name(sign.name)
        .value(sign.value.clone())
        .tooltip(format!("{}: {}", sign.name, sign.value));
        if popup {
            view = view.expanded(self.open == Some(sign.id));
        } else {
            view = view.with_menu();
        }
        view
    }

    fn item(&self, id: String, item: &Item, cx: &ViewCx) -> View {
        let size = cx.look().size.deskbar.tray_glyph;
        let small = cx.look().size.icon_small;
        let drawing = match (&item.picture, self.items.get(&item.key)) {
            (ItemPicture::Pixels(_), Some(picture)) => {
                image(picture.clone(), Fit::Whole).size(small, small)
            }
            (ItemPicture::Icon(name), _) => self.icon(name, small),
            (ItemPicture::Pixels(_), None) => icon("app", small),
        };
        let mut hint = item.name.clone();
        if !item.hint.is_empty() && item.hint != item.name {
            hint = format!("{hint}\n{}", item.hint);
        }
        let mut view = knob(
            row([drawing]).justify(Justify::Center).size(size, size),
            Knob {
                menu: item.only_menu.then_some(BELOW_TRAY),
                wheel: true,
                middle: true,
                by_key: false,
            },
        )
        .rigid()
        .surface(Part::DeskbarGlyph)
        .id(id)
        .role(Kit::Button)
        .name(item.name.clone())
        .value(match item.status {
            ItemStatus::NeedsAttention => "needs-attention",
            _ => "active",
        })
        .tooltip(hint);
        if !item.menu.is_empty() {
            view = view.with_menu();
        }
        view
    }

    /// An icon of the look, or one from a file once that has been read.
    pub fn icon(&self, name: &Icon, size: f32) -> View {
        match name {
            Icon::Look(name) => icon(name.as_str(), size),
            Icon::File(path) => match self.pictures.get(path) {
                Some(picture) => image(picture, Fit::Whole).size(size, size).rigid(),
                None => icon("app", size),
            },
        }
    }

    fn missed(&self, cx: &ViewCx) -> Option<View> {
        let sizes = &cx.look().size.deskbar;
        let missed = self.model.missed()?;
        let (number, words) = match missed.new {
            0 => (None, count(missed.all, "notification")),
            new => (Some(new), "missed".to_owned()),
        };
        let name = match number {
            Some(number) => format!("{number} missed"),
            None => words.clone(),
        };
        let mut line = Vec::from_iter(number.map(|number| badge(number, cx)));
        let words = text(words).grow();
        line.push(if number.is_some() {
            words
        } else {
            words.soft()
        });
        let [across, down] = sizes.changes_padding;
        let view = knob(row(line), Knob::default())
            .gap(sizes.changes_gap)
            .paddings(down + 1.0, across + 1.0, down + 1.0, across + 1.0)
            .min_height(sizes.changes)
            .surface(Part::DeskbarChanges)
            .id("taskbar.missed")
            .role(Kit::Button)
            .name(name)
            .value(missed.new.to_string())
            .expanded(self.open == Some("taskbar.missed"));
        Some(self.beside(view, sizes.above_part, cx))
    }

    fn changes(&self, cx: &ViewCx) -> View {
        let sizes = &cx.look().size.deskbar;
        let mut value = String::new();
        let mut hint = "Your changes".to_owned();
        let mut name = "Your changes".to_owned();
        let mut visiting = false;
        let lines = match self.model.changes() {
            // Says nothing rather than something that may be wrong.
            Changes::Loading => vec![text("")],
            Changes::Unavailable => vec![text("Not available").soft()],
            Changes::Visiting { version, line } => {
                visiting = true;
                value = "visiting".into();
                name = format!("Looking at {version}");
                let mut lines = vec![text("Looking at").small().soft(), text(version).strong()];
                lines.extend(self.second(line, cx));
                lines
            }
            Changes::Here { count, new, line } => {
                value = count.to_string();
                let mut first = match count {
                    0 => vec![text("No changes").soft().grow()],
                    1 => vec![badge(1, cx), text("change").grow()],
                    many => vec![badge(many, cx), text("changes").grow()],
                };
                name = match count {
                    0 => "No changes".into(),
                    count => crate::view::count(count, "change"),
                };
                if let Some((versions, from)) = new {
                    first.push(text(format!("+{versions} new")).soft().rigid());
                    hint = format!("{hint}\n{from}");
                }
                let mut lines = vec![row(first).gap(sizes.changes_gap)];
                if let Some(line) = &line {
                    hint = format!("{hint}\n{}", line.text);
                }
                lines.extend(self.second(line, cx));
                lines
            }
        };
        // The box has a line around it only under the pointer, but always leaves room for it.
        let [across, down] = sizes.changes_padding;
        let view = knob(column(lines), Knob::default())
            .justify(Justify::Center)
            .paddings(down + 1.0, across + 1.0, down + 1.0, across + 1.0)
            .min_height(sizes.changes)
            .surface(Part::DeskbarChanges)
            .selected(visiting)
            .id("taskbar.changes")
            .role(Kit::Button)
            .name(name)
            .value(value)
            .tooltip(hint);
        self.beside(view, sizes.above_part, cx)
    }

    /// What is being built, or what waits.
    fn second(&self, line: Option<Line>, cx: &ViewCx) -> Vec<View> {
        let Some(line) = line else {
            return Vec::new();
        };
        let sizes = &cx.look().size;
        let words = label("taskbar.changes.state", line.text).small();
        let words = match line.tone {
            Tone::Plain => words.soft(),
            Tone::Good => words.ink(Paint::Yes),
            Tone::Attention => words.ink(Paint::Warn),
            Tone::Bad => words.ink(Paint::No),
        };
        let mut lines = vec![words];
        if let Some(percent) = line.percent {
            lines.push(
                progress(
                    "taskbar.changes.progress",
                    "Progress",
                    f64::from(percent) / 100.0,
                )
                .value(percent.to_string())
                .height(sizes.progress.height_small)
                .margins(
                    sizes.deskbar.progress_above,
                    0.0,
                    sizes.deskbar.progress_below,
                    0.0,
                ),
            );
        }
        lines
    }

    fn pager(&self, cx: &ViewCx) -> View {
        let sizes = &cx.look().size.deskbar;
        let pages = self.model.pages().into_iter().map(|page| {
            let Page {
                number,
                current,
                frames,
            } = page;
            let frames = row([View::of("", Role::None, Frames(frames)).grow()]);
            knob(frames, Knob::default())
                .align(Align::Stretch)
                .surface(Part::Workspace)
                .selected(current)
                .grow()
                .height(sizes.workspaces)
                .id(format!("taskbar.workspace.{number}"))
                .role(Kit::Tab)
                .name(format!("Workspace {number}"))
                .tooltip(format!("Workspace {number}"))
        });
        self.beside(
            row(pages).gap(sizes.workspaces_gap),
            sizes.workspaces_above,
            cx,
        )
    }

    fn apps(&self, cx: &ViewCx) -> Option<View> {
        let sizes = &cx.look().size.deskbar;
        let rows = self.model.rows();
        if rows.is_empty() {
            return None;
        }
        let height: f32 = rows
            .iter()
            .map(|row| match row {
                Row::Window(WindowRow { icon: None, .. }) => sizes.window,
                _ => sizes.app,
            })
            .sum();
        let list = column(rows.into_iter().map(|row| self.app(row, cx)));
        // Everything above the list, and room for a line of tray icons, missed notifications and a build.
        let room = (cx.display_size().1 - 220.0).max(sizes.app * 4.0);
        let list = if height > room {
            scroll("taskbar.windows", list).height(room)
        } else {
            list
        };
        Some(
            column([list])
                .surface(Part::DeskbarApps)
                .paddings(sizes.apps_padding, 1.0, 0.0, 0.0)
                .margins(sizes.apps_above, 0.0, 0.0, 0.0),
        )
    }

    fn app(&self, line: Row, cx: &ViewCx) -> View {
        let sizes = &cx.look().size.deskbar;
        let small = cx.look().size.icon_small;
        match line {
            Row::App { name, icon } => row([self.icon(&icon, small), text(name).grow()])
                .gap(sizes.app_gap)
                .paddings(0.0, sizes.app_padding, 0.0, sizes.app_padding)
                .height(sizes.app),
            Row::Window(window) => {
                let title = if window.minimized {
                    format!("({})", window.title)
                } else {
                    window.title.clone()
                };
                let mut words = text(title).grow();
                if window.minimized {
                    words = words.soft();
                }
                let (left, height) = match window.icon {
                    Some(_) => (sizes.app_padding, sizes.app),
                    None => (sizes.window_left, sizes.window),
                };
                let mut parts = Vec::from_iter(window.icon.map(|icon| self.icon(&icon, small)));
                parts.push(words);
                if window.attention {
                    // The yellow of a badge, without a number.
                    parts.push(View::new().surface(Part::PegKept).size(9.0, 9.0).rigid());
                }
                let value = match (window.front, window.minimized, window.attention) {
                    (true, ..) => "front",
                    (_, true, _) => "hidden",
                    (.., true) => "needs-attention",
                    _ => "open",
                };
                knob(row(parts), Knob::default())
                    .gap(sizes.app_gap)
                    .paddings(0.0, sizes.app_padding, 0.0, left)
                    .height(height)
                    .surface(Part::DeskbarApp)
                    .selected(window.front)
                    .id(format!("taskbar.window.{}", window.number))
                    .role(Kit::ListItem)
                    .name(window.title.clone())
                    .value(value)
                    .tooltip(if window.title == window.app {
                        window.title
                    } else {
                        format!("{}\n{}", window.title, window.app)
                    })
                    .with_menu()
            }
        }
    }

    /// What opens below the clock, a sign with a slider or the missed notifications.
    pub fn popup(&self, entries: &[Entry], cx: &ViewCx) -> View {
        let sizes = &cx.look().size.menu;
        let lines = entries.iter().map(|entry| self.line(entry, cx));
        column(lines)
            .role(Kit::Menu)
            .surface(Part::Menu)
            .padding(sizes.padding)
    }

    /// The slider alone, while a key moves it.
    pub fn level(&self, entries: impl Iterator<Item = Entry>, cx: &ViewCx) -> View {
        let size = &cx.look().size;
        let sliders = entries.filter_map(|entry| match entry.kind {
            Sort::Slider(value, silent) => {
                Some(level(&entry, value, silent, size.deskbar.level[0], cx))
            }
            _ => None,
        });
        column(sliders)
            .role(Kit::Menu)
            .surface(Part::Menu)
            .padding(size.menu.padding)
    }

    fn line(&self, entry: &Entry, cx: &ViewCx) -> View {
        let look = cx.look();
        let sizes = &look.size.menu;
        let hot = self.hot == Some(entry.id.as_str()) && entry.enabled;
        let words = text(entry.text.as_str());
        let marked = |on: bool, line: Vec<View>| {
            let check = if on {
                View::of(
                    "",
                    Role::None,
                    Glyph {
                        name: "check".into(),
                        width: Some(13.0),
                        paint: (!hot).then_some(Paint::Mark),
                        off: false,
                    },
                )
            } else {
                View::new()
            };
            let mut parts = vec![row([check]).width(sizes.mark).rigid()];
            parts.extend(line);
            row(parts).paddings(0.0, sizes.item_right, 0.0, sizes.item_left)
        };
        let usable = |mut view: View, role: Kit| {
            view.control = Some(std::rc::Rc::new(Marked));
            view.surface(Part::MenuItem)
                .selected(hot)
                .id(entry.id.as_str())
                .role(role)
                .name(entry.text.as_str())
                .disabled(!entry.enabled)
        };
        match &entry.kind {
            Sort::Separator => separator().margins(
                sizes.separator_line,
                sizes.separator_side,
                sizes.separator - sizes.separator_line - 2.0,
                sizes.separator_side,
            ),
            Sort::Note | Sort::Heading => {
                let [down, across] = sizes.heading;
                words.soft().paddings(down, across, down, across)
            }
            Sort::Check(on) => usable(
                marked(*on, vec![words]).height(sizes.item).checked(*on),
                Kit::MenuItemCheckBox,
            ),
            Sort::Radio(on) => usable(
                marked(*on, vec![words]).height(sizes.item).checked(*on),
                Kit::MenuItemRadio,
            ),
            Sort::Command => usable(marked(false, vec![words]).height(sizes.item), Kit::MenuItem),
            Sort::Slider(value, silent) => level(entry, *value, *silent, 196.0, cx),
            Sort::Month(month) => calendar(month),
            Sort::Message {
                text,
                when,
                new,
                open,
            } => {
                let view = self.message(entry, text, when, *new, *open, hot, cx);
                let value = match (open, new) {
                    (true, _) => "open",
                    (_, true) => "new",
                    _ => "seen",
                };
                usable(view, Kit::MenuItem).expanded(*open).value(value)
            }
        }
    }

    /// A missed notification: two lines, or all of it with its buttons.
    #[allow(clippy::too_many_arguments)]
    fn message(
        &self,
        entry: &Entry,
        words: &str,
        when: &str,
        new: bool,
        open: bool,
        hot: bool,
        cx: &ViewCx,
    ) -> View {
        let look = cx.look();
        let sizes = &look.size.menu;
        let title = text(entry.text.as_str()).when(open, View::wrapped).grow();
        let size = look.size.tab.close;
        let buttons = entry.children.split_last();
        let close = match buttons {
            // Its room is always there, so that nothing moves under the pointer.
            Some((close, _)) if hot || open => View::new()
                .surface(Part::TabBox)
                .id(close.id.as_str())
                .role(Kit::Button)
                .name(close.text.as_str())
                .clickable(),
            _ => View::new(),
        };
        let mut lines = vec![
            row([
                if new { title.strong() } else { title },
                text(when).small().soft().rigid(),
                close.size(size, size).rigid(),
            ])
            .gap(8.0),
        ];
        if !words.is_empty() && !open {
            lines.push(text(words).small().soft());
        }
        if !words.is_empty() && open {
            let body = paragraph(words).margins(3.0, 0.0, 0.0, 0.0);
            // A letter is about 6 pixels wide, and a little more or less changes nothing: what doesn't fit scrolls.
            let count = |line: &str| line.chars().count().div_ceil(38).max(1);
            let long = words.split('\n').map(count).sum::<usize>() > MOST_LINES;
            lines.push(if long {
                let height = look.text(Type::Body).line * MOST_LINES as f32;
                scroll(format!("{}.text", entry.id), body).height(height)
            } else {
                body
            });
        }
        if let Some((_, buttons)) = buttons
            && open
            && !buttons.is_empty()
        {
            let buttons = buttons
                .iter()
                .map(|choice| button(choice.id.as_str(), choice.text.as_str()).compact());
            lines.push(
                row(buttons)
                    .wrap()
                    .gap(look.size.button.between)
                    .line_gap(6.0)
                    .justify(Justify::End)
                    .margins(6.0, 0.0, 2.0, 0.0),
            );
        }
        let drawing = match &entry.icon {
            Some(icon) => self.icon(icon, look.size.icon_medium),
            None => icon("app", look.size.icon_medium),
        };
        row([drawing, column(lines).grow()])
            .align(if open { Align::Start } else { Align::Center })
            .gap(sizes.icon_gap)
            .paddings(4.0, sizes.item_right, 4.0, sizes.item_left_icons)
            .width(300.0)
    }

    /// A question or a message in a window of its own, with the strip of BeOS on its left.
    pub fn question(&self, question: &Question, cx: &ViewCx) -> View {
        let line = cx.look().text(Type::Body).line;
        let mut words = vec![
            label("alert.text", question.text.as_str())
                .wrapped()
                .strong(),
        ];
        words.extend(question.more.iter().enumerate().map(|(at, more)| {
            // An empty line between two of them.
            let above = if at == 0 { 7.0 } else { line };
            paragraph(more.as_str())
                .soft()
                .margins(above, 0.0, 0.0, 0.0)
        }));
        let buttons = question.buttons.iter().map(|choice| {
            let view = button(choice.id, choice.text.as_str())
                .when(choice.default, |view| view.on_return().first_focus());
            match choice.id {
                "alert.cancel" | "alert.ok" => view.on_escape(),
                _ => view,
            }
        });
        dialog(question.icon, words, buttons)
    }
}

fn knob(mut view: View, control: Knob) -> View {
    view.control = Some(std::rc::Rc::new(control));
    view
}

fn badge(number: usize, cx: &ViewCx) -> View {
    let sizes = &cx.look().size.deskbar;
    let [width, height] = sizes.badge;
    // Three digits are enough to say that it is a lot.
    let number = if number > 999 {
        "999+".into()
    } else {
        number.to_string()
    };
    row([text(number)])
        .justify(Justify::Center)
        .surface(Part::Badge)
        .min_width(width)
        .height(height)
        .paddings(
            0.0,
            sizes.badge_padding - 1.0,
            0.0,
            sizes.badge_padding - 1.0,
        )
        .rigid()
}

fn count(number: usize, what: &str) -> String {
    match number {
        1 => format!("1 {what}"),
        number => format!("{number} {what}s"),
    }
}

fn level(entry: &Entry, value: u8, silent: bool, width: f32, cx: &ViewCx) -> View {
    let says = if silent {
        "Silent".to_owned()
    } else {
        format!("{value}%")
    };
    column([
        row([
            text(entry.text.as_str()).grow(),
            text(says).text(Type::Number).soft(),
        ]),
        slider(
            entry.id.as_str(),
            entry.text.as_str(),
            f64::from(value),
            0.0..=100.0,
        )
        .first_focus()
        .margins(5.0, 0.0, 0.0, 0.0),
    ])
    .paddings(6.0, 10.0, 8.0, 10.0)
    .width(width)
    .min_width(cx.look().size.menu.min_width)
}

fn calendar(month: &Month) -> View {
    let cell = |words: View| row([words]).justify(Justify::Center).size(24.0, 20.0);
    let mut cells: Vec<View> = WEEKDAYS
        .iter()
        .map(|day| cell(text(*day).soft()).height(16.0))
        .collect();
    for day in month.weeks.iter().flatten() {
        cells.push(match day {
            None => View::new(),
            Some(day) => {
                let words = text(day.to_string()).text(Type::Number);
                if *day == month.today {
                    cell(words)
                        .surface(Part::MenuItem)
                        .selected(true)
                        .id("taskbar.today")
                        .role(Kit::Label)
                        .name(day.to_string())
                } else {
                    cell(words)
                }
            }
        });
    }
    let columns = vec![Track::Is(24.0.into()); 7];
    column([
        label("taskbar.date", month.title.as_str()).strong(),
        grid(columns, cells)
            .line_gap(2.0)
            .margins(8.0, 0.0, 0.0, 0.0),
    ])
    .paddings(8.0, 10.0, 10.0, 10.0)
}
