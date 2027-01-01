//! How the taskbar looks. Every size and color comes from the look, and every word from the model.

use crate::controls::{
    Cross, Drawing, Face, Knob, Mark, Marked, NumberedIcon, Pin, Place, Progress,
};
use crate::drawn::{Screens, drawn};
use crate::model::apps::Icon;
use crate::model::changes::Saying;
use crate::model::clock::{Month, WEEKDAYS};
use crate::model::menu::{Entry, Kind as Sort, Menu as Which, folder_name};
use crate::model::programs::{Named, Naming};
use crate::model::project::{Choosing, Staying};
use crate::model::tray::{
    Item, ItemStatus, Opens, Picture as ItemPicture, Place as Where, Shows, Sign,
};
use crate::model::windows::WindowRow;
use crate::model::{How, Leaving, Question, Risk, Taskbar};
use crate::pictures::Pictures;
use doma_profile::Projection;
use doma_toolkit::*;
use std::rc::Rc;
use std::sync::Arc;

/// From a sign up to the edge of the bar, where its menu begins.
const ABOVE: f32 = 4.0;
/// A button with nothing but its icon. More windows than fit in this size are in a menu.
const LEAST: f32 = 34.0;
/// How wide the clock is: room for `30 Sep` and a little around it, so that nothing moves when the day is another one.
const CLOCK: f32 = 52.0;
pub(crate) const ARROW: &str = "tray.arrow";

enum TrayButton<'a> {
    Sign(Sign),
    App(String, &'a Item),
}

impl TrayButton<'_> {
    /// Center the popup on the arrow without drawing a second copy of the icons on every bar.
    fn width(&self, cx: &ViewCx) -> f32 {
        let digits = match self {
            Self::Sign(sign) => sign.number.as_ref().map(String::len),
            Self::App(_, item) => item.telegram_unread().map(|count| count.to_string().len()),
        };
        digits.map_or(cx.look().size.taskbar.tray_step, |n| {
            NumberedIcon::width(n, cx)
        })
    }
}

fn arrow_width(steps: &[f32], cx: &ViewCx) -> f32 {
    let sizes = &cx.look().size.taskbar;
    // The toolkit rounds each part separately. Rounding only the total can push a badge onto a new row.
    let gap = cx.px(sizes.tray_padding - sizes.tray_gap / 2.0);
    let icons = steps.iter().map(|step| cx.px(*step) + gap).sum::<i32>() - gap;
    let pixels = icons + 2 * cx.px(sizes.panel_padding);
    (pixels as f32 / cx.scale()).ceil().min(sizes.panel_width)
}

/// Keep the same order, IDs and controls wherever a sign appears.
fn buttons(model: &Taskbar) -> impl Iterator<Item = (Where, TrayButton<'_>)> {
    let sign = |sign| (model.sign_place(&sign), TrayButton::Sign(sign));
    let apps = model
        .items()
        .into_iter()
        .map(|(id, item)| (model.item_place(item), TrayButton::App(id, item)));
    model
        .sharing()
        .into_iter()
        .map(sign)
        .chain(apps)
        .chain(model.signs().into_iter().map(sign))
}

pub(crate) fn behind_arrow(model: &Taskbar) -> impl Iterator<Item = String> {
    buttons(model).filter_map(|(place, button)| {
        (place == Where::Arrow).then(|| match button {
            TrayButton::Sign(sign) => sign.id.to_owned(),
            TrayButton::App(id, _) => id,
        })
    })
}

/// Balloons point here beside the clock. A count widens the bell's button to the left.
pub const SIGN: f32 = 66.0;

/// The place of a sign where its panel opens. It is as high as the bar.
pub fn place_of(control: &str) -> String {
    format!("{control}.place")
}

fn popup_place(control: &str) -> View {
    View::new()
        .id(place_of(control))
        .pinned(0.0, -ABOVE, 0.0, -2.0)
}

/// Everything the drawing needs besides the model.
pub struct Shown<'a> {
    pub model: &'a Taskbar,
    pub insertion: Option<usize>,
    pub pictures: &'a Pictures,
    /// The pictures of tray icons, by the key of the icon.
    pub items: &'a std::collections::HashMap<String, Arc<Picture>>,
    /// The control whose popup is open.
    pub open: Option<&'a str>,
    /// The line of the popup that is marked.
    pub hot: Option<&'a str>,
    /// A window that wants to be looked at is dark at this moment.
    pub lit: bool,
    /// Hears where the sign for changes is.
    pub place: Option<&'a Place>,
}

impl Shown<'_> {
    pub fn bar(&self, cx: &ViewCx) -> View {
        let sizes = &cx.look().size.taskbar;
        let line = || {
            let line = View::new()
                .surface(Part::SeparatorDown)
                .size(2.0, sizes.button);
            let grip = View::new()
                .surface(Part::Grip)
                .size(3.0, sizes.button - 4.0);
            row([line.rigid(), grip.margins(2.0, 0.0, 0.0, 2.0).rigid()])
                .align(Align::Start)
                .rigid()
        };
        let near = || gap(sizes.button_gap);
        let mut left = vec![self.start(cx), near(), line(), near()];
        let (tray, tray_width) = self.tray(cx);
        let start = sizes.start_padding.iter().sum::<f32>() + sizes.icon + sizes.start_gap + 33.0;
        let fixed =
            start + 2.0 * 7.0 + 5.0 * sizes.button_gap + 1.0 + 2.0 * sizes.side + sizes.quick;
        let room = cx.window_size().0 - fixed - tray_width;
        // Keep most of the middle for windows, even if the owner pins many apps.
        let slots = (room / (3.0 * sizes.quick)).floor().max(1.) as usize;
        let quick = self.quick(cx, slots);
        let room = room - (quick.len() - 1) as f32 * sizes.quick;
        left.extend(quick);
        left.extend([near(), line(), gap(sizes.button_gap + 1.0)]);
        let parts = left.into_iter().chain([self.tasks(room, cx), near(), tray]);
        row(parts)
            .align(Align::Start)
            .id("taskbar")
            .role(Kit::Pane)
            .name("Taskbar")
            // Where it is empty.
            .with_menu()
            .surface(Part::Taskbar)
            .paddings(sizes.top, sizes.side, 0.0, sizes.side)
    }

    fn start(&self, cx: &ViewCx) -> View {
        let face = Face {
            icon: Drawing::Icon("doma".into()),
            words: "Start".into(),
        };
        let start = Knob {
            menu: Some(0.0),
            // A shortcut leads here.
            by_key: self.model.is_by_key(),
            face: Some(face),
            ..Knob::default()
        };
        knob(View::new(), start)
            // Its words and the room around them are all it measures, also what the edge lies on.
            .padding(0.0)
            .rigid()
            .height(cx.look().size.taskbar.button)
            .surface(Part::Start)
            .id("taskbar.start")
            .role(Kit::Button)
            .name("Start")
            .tooltip("Click here to begin")
            .with_menu()
    }

    /// The small icons beside the start button.
    fn quick(&self, cx: &ViewCx, slots: usize) -> Vec<View> {
        let small = |id: String, name: String, drawing: View, button: Knob| {
            let size = cx.look().size.taskbar.quick;
            knob(row([drawing]).justify(Justify::Center), button)
                .size(size, size)
                .rigid()
                .margins((cx.look().size.taskbar.button - size) / 2.0, 0.0, 0.0, 0.0)
                .surface(Part::Quick)
                .id(id)
                .role(Kit::Button)
                .tooltip(name.as_str())
                .name(name)
        };
        let size = cx.look().size.taskbar.icon;
        let desktop = small(
            "taskbar.show-desktop".into(),
            "Show the desktop".into(),
            icon("show-desktop", size),
            Knob::default(),
        );
        let apps = self.model.quick();
        let overflow = apps.len() > slots;
        let shown = if overflow {
            slots.saturating_sub(1)
        } else {
            apps.len()
        };
        let mut buttons = vec![desktop];
        for (index, app) in apps.into_iter().take(shown).enumerate() {
            let drawing = self.icon(&app.icon, size);
            let pin = Pin {
                index,
                shown,
                mark: self.insertion,
            };
            buttons.push(
                small(
                    format!("taskbar.quick.{}", app.id),
                    app.name,
                    drawing,
                    Knob {
                        pin: Some(pin),
                        ..Knob::default()
                    },
                )
                .with_menu(),
            );
        }
        if overflow {
            let sizes = &cx.look().size.taskbar;
            buttons.push(
                knob(
                    row([text("»")]).justify(Justify::Center),
                    Knob {
                        menu: Some(ABOVE),
                        ..Knob::default()
                    },
                )
                .padding(0.)
                .size(sizes.quick, sizes.button)
                .rigid()
                .surface(Part::Quick)
                .id(format!("taskbar.pins.{shown}"))
                .role(Kit::Button)
                .name("More shortcuts")
                .tooltip("More shortcuts")
                .with_menu(),
            );
        }
        buttons
    }

    /// The buttons of the windows, in so much room. They are all equally wide, and get narrower.
    fn tasks(&self, room: f32, cx: &ViewCx) -> View {
        let sizes = &cx.look().size.taskbar;
        let rows = self.model.rows();
        let fit = ((room + sizes.button_gap) / (LEAST + sizes.button_gap)).max(1.0) as usize;
        let shown = if rows.len() > fit {
            fit.max(2) - 1
        } else {
            rows.len()
        };
        let more = (shown < rows.len()).then(|| {
            let hidden = &rows[shown..];
            let more = Knob {
                menu: Some(ABOVE),
                ..Knob::default()
            };
            knob(row([text("»")]).justify(Justify::Center), more)
                // In the middle of all of it, also of what the edge lies on.
                .padding(0.0)
                .size(LEAST, sizes.button)
                .rigid()
                .surface(Part::Task)
                .selected(hidden.iter().any(|row| row.front))
                .id(format!("taskbar.more.{shown}"))
                .role(Kit::Button)
                .name(format!("{} more windows", hidden.len()))
                .with_menu()
        });
        let buttons = rows.iter().take(shown).map(|row| self.task(row, cx));
        row(buttons.chain(more))
            .gap(sizes.button_gap)
            .min_width(0.0)
            .grow()
    }

    fn task(&self, window: &WindowRow, cx: &ViewCx) -> View {
        let sizes = &cx.look().size.taskbar;
        let calls = window.attention && !window.front;
        let value = match (window.front, window.minimized, window.attention) {
            (true, ..) => "front",
            (.., true) => "needs-attention",
            (_, true, _) => "hidden",
            _ => "open",
        };
        let hint = if window.title.contains(&window.app) {
            window.title.clone()
        } else {
            format!("{}\n{}", window.title, window.app)
        };
        let face = Face {
            icon: self.drawing(&window.icon),
            words: window.title.clone(),
        };
        let button = Knob {
            right: true,
            face: Some(face),
            ..Knob::default()
        };
        knob(View::new(), button)
            .width(sizes.button_width)
            // Only as many are shown as get `LEAST` each, which `bar` counts with the letters of 100%. Where letters are a
            // bit wider, all buttons give way a little, and none reaches into the tray.
            .min_width(0.0)
            .height(sizes.button)
            .surface(match calls && self.lit {
                true => Part::TaskCalls,
                false => Part::Task,
            })
            .selected(window.front)
            .id(format!("taskbar.window.{}", window.number))
            // The compositor has the menu of a window. Without this, that of the taskbar would open, too.
            .with_menu()
            .role(Kit::Button)
            .name(window.title.as_str())
            .value(value)
            .tooltip(hint)
            // The one in front is held down, so its words are a pixel lower than those of the others, as in the design.
            .on_purpose(Flaw::Crooked)
    }

    /// The tray, and how wide it is.
    fn tray(&self, cx: &ViewCx) -> (View, f32) {
        let sizes = &cx.look().size.taskbar;
        // Each sign has the room up to the next one, so that the pointer always is on one of them.
        let beside = sizes.tray_padding - sizes.tray_gap / 2.0;
        let time = crate::model::clock::time(self.model.now());
        let day = crate::model::clock::day(self.model.now());
        let both = column([text(time.as_str()), text(day)].map(|line| line.text(Type::Label)))
            .align(Align::Center);
        let mut clock_parts = vec![both, popup_place("taskbar.clock")];
        let mut arrow_parts = Vec::new();
        let mut parts = Vec::new();
        let mut width = beside + CLOCK;
        let mut behind = Vec::new();
        for (place, button) in buttons(self.model) {
            if place != Where::Tray
                && let TrayButton::Sign(sign) = &button
            {
                // A panel opened from the other row replaces it above the arrow. A keyboard
                // shortcut can still open Notification Center with the bell hidden.
                let parent = if place == Where::Arrow {
                    &mut arrow_parts
                } else {
                    &mut clock_parts
                };
                if matches!(sign.opens, Opens::Slider | Opens::Panel) {
                    parent.push(popup_place(sign.id));
                }
                if sign.id == "taskbar.changes" {
                    parent.extend(self.balloon_place(cx));
                }
            }
            match place {
                Where::Tray => {
                    let (view, step) = self.tray_button(button, false, cx);
                    width += step;
                    parts.push(view);
                }
                Where::Arrow => behind.push(button.width(cx)),
                Where::Hidden => {}
            }
        }
        if !behind.is_empty() {
            let open = self.open == Some(ARROW);
            let offset = (sizes.tray_step - arrow_width(&behind, cx)) / 2.0;
            arrow_parts.push(popup_place(ARROW).pinned(offset, -ABOVE, 0.0, -2.0));
            let face = row([icon("arrow-up", cx.look().size.icon_small)])
                .justify(Justify::Center)
                .size(sizes.tray_step, sizes.button - sizes.panel_padding)
                .surface(if open { Part::Held } else { Part::Quick });
            arrow_parts.push(face);
            let arrow = knob(row(arrow_parts), Knob::default())
                .size(sizes.tray_step, sizes.button)
                .rigid()
                .id(ARROW)
                .role(Kit::Button)
                .name("More tray icons")
                .tooltip("More tray icons")
                .expanded(open);
            width += sizes.tray_step;
            parts.insert(0, arrow);
        }
        let clock = knob(row(clock_parts).justify(Justify::Center), Knob::default())
            .width(CLOCK)
            .height(sizes.button)
            .rigid()
            .id("taskbar.clock")
            .role(Kit::Button)
            .name(time)
            .tooltip(crate::model::clock::date(self.model.now()))
            .expanded(self.open == Some("taskbar.clock"))
            // For the other mouse button. A click opens the month.
            .with_menu();
        parts.push(clock);
        let tray = row(parts)
            .height(sizes.button)
            .surface(Part::Tray)
            .paddings(0.0, 0.0, 0.0, beside)
            .rigid();
        (tray, width)
    }

    fn tray_button(&self, button: TrayButton, behind_arrow: bool, cx: &ViewCx) -> (View, f32) {
        match button {
            TrayButton::Sign(sign) => self.sign(&sign, behind_arrow, cx),
            TrayButton::App(id, item) => self.item(id, item, behind_arrow, cx),
        }
    }

    fn balloon_place(&self, cx: &ViewCx) -> Option<View> {
        let place = self.place?.within(cx.window_size().0);
        Some(View::of("", Role::None, place).pinned(0.0, 0.0, 0.0, 0.0))
    }

    fn sign(&self, sign: &Sign, behind_arrow: bool, cx: &ViewCx) -> (View, f32) {
        let sizes = &cx.look().size.taskbar;
        let (drawing, width) = match (sign.id, &sign.number) {
            (_, Some(number)) => NumberedIcon {
                muted: false,
                icon: sign.icon.clone(),
                number: number.clone(),
            }
            .view(cx),
            ("tray.layout", _) => (doma_layouts::badge(&sign.value), sizes.tray_step),
            _ => (
                icon(sign.icon.as_str(), cx.look().size.icon_small).disabled(!sign.on),
                sizes.tray_step,
            ),
        };
        let badge = sign
            .badge
            .map(|badge| icon(badge, cx.look().size.icon_small));
        let drawing = match badge {
            Some(badge) => stack([drawing]).children([badge.at(0.0, 0.0)]).rigid(),
            None => drawing,
        };
        let mut parts = vec![drawing];
        if let Some(percent) = sign.percent {
            let bar = View::of("", Role::None, Progress(percent));
            parts.push(bar.pinned(2.0, Len::Auto, 2.0, 2.0).height(5.0));
        }
        if sign.id == "taskbar.changes" && !behind_arrow {
            parts.extend(self.balloon_place(cx));
        }
        let is_menu = sign.opens == Opens::Menu;
        if !behind_arrow && matches!(sign.opens, Opens::Slider | Opens::Panel) {
            parts.push(popup_place(sign.id));
        }
        let opens = Knob {
            behind_arrow,
            menu: is_menu.then_some(ABOVE),
            wheel: sign.opens == Opens::Slider,
            ..Knob::default()
        };
        let view = knob(row(parts).justify(Justify::Center), opens)
            .size(width, sizes.button)
            .rigid()
            .surface(Part::TraySign)
            .id(sign.id)
            .role(Kit::Button)
            .name(sign.name.as_str())
            .value(sign.value.as_str())
            .tooltip(sign.hint.as_str());
        let view = match sign.opens {
            Opens::Menu => view.with_menu(),
            _ => view.expanded(self.open == Some(sign.id)),
        };
        (view, width)
    }

    fn item(&self, id: String, item: &Item, behind_arrow: bool, cx: &ViewCx) -> (View, f32) {
        let sizes = &cx.look().size.taskbar;
        let small = cx.look().size.icon_small;
        let (drawing, step) = if let Some(count) = item.telegram_unread() {
            NumberedIcon {
                icon: "telegram".into(),
                muted: item.telegram_muted,
                number: count.to_string(),
            }
            .view(cx)
        } else {
            let drawing = match (&item.picture, self.items.get(&item.key)) {
                (ItemPicture::Pixels(_), Some(picture)) => {
                    image(picture.clone(), Fit::Whole).size(small, small)
                }
                (ItemPicture::Icon(name), _) => self.icon(name, small),
                (ItemPicture::Pixels(_), None) => icon("app", small),
            };
            (drawing, sizes.tray_step)
        };
        let mut hint = item.name.clone();
        if !item.hint.is_empty() && item.hint != item.name {
            hint = format!("{hint}\n{}", item.hint);
        }
        let mut view = knob(
            row([drawing]).justify(Justify::Center),
            Knob {
                behind_arrow,
                menu: item.only_menu.then_some(ABOVE),
                wheel: true,
                middle: true,
                ..Knob::default()
            },
        )
        .size(step, sizes.button)
        .rigid()
        .surface(Part::TraySign)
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
        (view, step)
    }

    /// An icon of the look, or one from a file once that has been read.
    pub fn icon(&self, name: &Icon, size: f32) -> View {
        match self.drawing(name) {
            Drawing::Icon(name) => icon(name, size),
            Drawing::Picture(picture) => image(picture, Fit::Whole).size(size, size).rigid(),
        }
    }

    fn drawing(&self, name: &Icon) -> Drawing {
        match name {
            Icon::Look(name) => Drawing::Icon(name.clone()),
            Icon::File(path) => match self.pictures.get(path) {
                Some(picture) => Drawing::Picture(picture),
                None => Drawing::Icon("app".into()),
            },
        }
    }

    /// What opens above the clock, a sign with a slider or the missed notifications.
    pub fn popup(&self, entries: &[Entry], cx: &ViewCx) -> View {
        if self.open == Some(ARROW) {
            return self.more_icons(cx);
        }
        if self.open == Some("taskbar.missed") {
            return self.notifications(entries, cx);
        }
        if self.open == Some("tray.builds") {
            return self.builds(&entries[0], cx);
        }
        let sizes = &cx.look().size.menu;
        let lines = entries.iter().map(|entry| self.line(entry, cx));
        column(lines)
            .role(Kit::Menu)
            .surface(Part::Menu)
            .padding(sizes.padding)
    }

    fn more_icons(&self, cx: &ViewCx) -> View {
        let sizes = &cx.look().size.taskbar;
        let gap = sizes.tray_padding - sizes.tray_gap / 2.0;
        let (icons, steps): (Vec<_>, Vec<_>) = buttons(self.model)
            .filter(|(place, _)| *place == Where::Arrow)
            .map(|(_, button)| self.tray_button(button, true, cx))
            .unzip();
        let rows = row(icons).wrap().gap(gap);
        let room = cx.display_size().1 - sizes.height - sizes.panel_overhead;
        let list = scroll("tray.arrow.icons", rows)
            .height(Len::Auto)
            .bar_when_needed()
            .max_height(room.clamp(sizes.panel_min, sizes.panel_max));
        column([list])
            .width(arrow_width(&steps, cx))
            .paddings(0.0, sizes.panel_padding, 0.0, sizes.panel_padding)
            .surface(Part::Menu)
            .role(Kit::Menu)
    }

    fn builds(&self, open: &Entry, cx: &ViewCx) -> View {
        let jobs = self.model.builds.as_deref().unwrap_or_default();
        let sizes = &cx.look().size;
        let bar = &sizes.taskbar;
        let header = row([
            icon("tray-build-hammer", sizes.icon_small),
            text("Build server").strong().grow(),
            text(crate::model::tray::build_count(jobs)),
        ])
        .gap(bar.tray_padding)
        .padding(bar.panel_padding);
        let body = if jobs.is_empty() {
            text("No builds are running.")
                .id("tray.builds.empty")
                .padding(bar.panel_padding)
        } else {
            let mut rows = Vec::new();
            for job in jobs {
                if !rows.is_empty() {
                    rows.push(separator());
                }
                let title = row([
                    text(&job.project).strong().grow(),
                    text(&job.command).soft().rigid(),
                ])
                .gap(bar.tray_padding);
                let mut lines = vec![
                    title,
                    text(&job.stage).id(format!("tray.builds.{}.stage", job.id)),
                ];
                if let Some((done, total)) = job.progress {
                    lines.push(progress(
                        format!("tray.builds.{}.progress", job.id),
                        format!("{} — {}", job.project, job.stage),
                        done as f64 / total as f64,
                    ));
                }
                rows.push(column(lines).gap(bar.tray_gap).padding(bar.panel_padding));
            }
            let room = cx.display_size().1 - bar.height - bar.panel_overhead;
            scroll("tray.builds.list", column(rows))
                .height(Len::Auto)
                .bar_when_needed()
                .max_height(room.clamp(bar.panel_min, bar.panel_max))
        };
        let footer = row([spacer(), button(&open.id, &open.text)]).padding(bar.panel_padding);
        column([header, separator(), body, separator(), footer])
            .width(bar.panel_width)
            .role(Kit::Menu)
            .surface(Part::Menu)
            .padding(bar.tray_gap)
    }

    fn notifications(&self, entries: &[Entry], cx: &ViewCx) -> View {
        let bar = &cx.look().size.taskbar;
        let [messages @ .., read, dismiss] = entries else {
            return View::new();
        };
        let new = messages
            .iter()
            .filter(|m| matches!(m.kind, Sort::Message { new: true, .. }))
            .count();
        let count = match new {
            0 if messages.is_empty() => String::new(),
            0 => "All read".to_string(),
            n => format!("{n} unread"),
        };
        let heading = row([
            icon("notifications", cx.look().size.icon_small),
            text("Notification Center").strong().grow(),
            text(count),
        ])
        .gap(7.0)
        .padding(5.0);
        let action = |entry: &Entry| button(&entry.id, &entry.text).disabled(!entry.enabled);
        let footer = row([action(read), spacer(), action(dismiss)]).padding(6.0);
        let history = if messages.is_empty() {
            text("No notifications.")
                .id("taskbar.missed.empty")
                .padding(6.0)
        } else {
            let mut rows = Vec::new();
            for entry in messages {
                if !rows.is_empty() {
                    rows.push(separator());
                }
                rows.push(self.line(entry, cx));
            }
            // Leave room for the heading, the two buttons and the taskbar even on a small display.
            let room = cx.display_size().1 - bar.height - bar.panel_overhead;
            scroll("taskbar.missed.history", column(rows))
                .height(Len::Auto)
                .bar_when_needed()
                .max_height(room.clamp(bar.panel_min, bar.panel_max))
        };
        column([heading, separator(), history, separator(), footer])
            .width(bar.panel_width)
            .role(Kit::Menu)
            .surface(Part::Menu)
            .padding(4.0)
    }

    /// What a key has just done: the slider that it moves, or words for what is only on or off.
    pub fn level(&self, shows: Shows, cx: &ViewCx) -> View {
        let size = &cx.look().size;
        let slides = |sign: View, slides: View, says: String| {
            let line = [
                sign,
                slides.grow(),
                text(says).text(Type::Number).width(34.0).rigid(),
            ];
            row(line).gap(8.0).width(size.taskbar.level[0])
        };
        // The same drawing as in the tray.
        let slider = |menu: Which, sign: &str| {
            let signs = self.model.signs();
            let sign = signs.into_iter().find(|one| one.id == sign)?;
            let sign = icon(sign.icon.as_str(), size.icon_small);
            self.model
                .menu(&menu)
                .iter()
                .find_map(|entry| match entry.kind {
                    Sort::Slider(value, silent) => Some(slides(
                        sign.clone(),
                        slider_of(entry, value),
                        says(value, silent),
                    )),
                    _ => None,
                })
        };
        let line = match shows {
            Shows::Volume => slider(Which::Volume, "tray.volume"),
            Shows::Brightness => slider(Which::Night, "tray.night-light"),
            Shows::Light => self.model.system().keyboard_light.map(|light| {
                let value = light.percent();
                let id = "tray.keyboard-light.level";
                let slider =
                    doma_toolkit::slider(id, "Keyboard light", f64::from(value), 0.0..=100.0);
                let says = match value {
                    0 => "Off".into(),
                    value => says(value, false),
                };
                let sign = icon("tray-keyboard-light", size.icon_small);
                slides(sign.disabled(value == 0), slider, says)
            }),
            _ => self.model.said_by_key(shows).map(|said| {
                let sign = icon(said.sign, size.icon_small).disabled(said.grey);
                let words = text(said.words).id("tray.level").role(Kit::Label);
                row([sign, words]).gap(8.0)
            }),
        };
        column(line)
            .role(Kit::Menu)
            .surface(Part::Menu)
            .paddings(7.0, 10.0, 7.0, 12.0)
    }

    fn line(&self, entry: &Entry, cx: &ViewCx) -> View {
        let look = cx.look();
        let sizes = &look.size.menu;
        let hot = self.hot == Some(entry.id.as_str()) && entry.enabled;
        let words = text(entry.text.as_str());
        let marked = |sign: Option<signs::Sign>, words: View| {
            let mark = sign.map(|sign| {
                View::of("", Role::None, Mark(sign)).margins(0.0, 0.0, 0.0, sizes.mark_left)
            });
            row([row(mark).width(sizes.mark).rigid(), words])
                .paddings(0.0, sizes.keys_right, 0.0, 0.0)
                .height(sizes.item)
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
                marked(on.then_some(signs::TICK), words).checked(*on),
                Kit::MenuItemCheckBox,
            ),
            Sort::Radio(on) => usable(
                marked(on.then_some(signs::DOT), words).checked(*on),
                Kit::MenuItemRadio,
            ),
            Sort::Layout(on) => {
                let letters = doma_layouts::badge(&entry.text).margins(1.0, 0.0, 0.0, 0.0);
                let words = row([letters, words]).gap(6.0);
                usable(
                    marked(on.then_some(signs::DOT), words).checked(*on),
                    Kit::MenuItemRadio,
                )
            }
            Sort::Command | Sort::Strong => usable(marked(None, words), Kit::MenuItem),
            Sort::Slider(value, silent) => level(entry, *value, *silent),
            Sort::Battery(sign, runs) => row([
                icon(*sign, 32.0),
                column([
                    label(entry.id.as_str(), entry.text.as_str()).strong(),
                    text(runs.as_str()).id("tray.battery.runs").soft(),
                ]),
            ])
            .gap(8.0)
            .paddings(6.0, 12.0, 4.0, 8.0),
            Sort::Gauge(percent, does) => row([
                text(entry.text.as_str()).width(54.0).rigid(),
                progress(
                    entry.id.as_str(),
                    entry.text.as_str(),
                    f64::from(*percent) / 100.0,
                )
                .value(format!("{percent}%, {does}"))
                .height(13.0)
                .width(76.0),
                text(format!("{percent}%"))
                    .text(Type::Number)
                    .width(32.0)
                    .rigid(),
                text(*does).soft(),
            ])
            .gap(7.0)
            .paddings(2.0, 12.0, 2.0, 10.0),
            Sort::Month(month) => calendar(month, look.size.control),
            Sort::Message {
                text,
                when,
                new,
                open,
            } => {
                let view = self.message(entry, text, when, *new, *open, cx);
                let value = match (open, new) {
                    (true, _) => "open",
                    (_, true) => "new",
                    _ => "seen",
                };
                usable(view, Kit::MenuItem)
                    .expanded(*open)
                    .value(value)
                    .selected(*open || hot)
            }
        }
    }

    /// A missed notification: two lines, or all of it with its buttons.
    fn message(
        &self,
        entry: &Entry,
        words: &str,
        when: &str,
        new: bool,
        open: bool,
        cx: &ViewCx,
    ) -> View {
        let look = cx.look();
        let title = text(entry.text.as_str()).when(open, View::wrapped).grow();
        let buttons = entry.children.split_last();
        let close = buttons.map_or_else(View::new, |(close, _)| cross(&close.id, &close.text));
        let mut lines = vec![
            row([
                if new { title.strong() } else { title },
                text(when).soft().rigid(),
                close.size(16.0, 14.0).rigid(),
            ])
            .gap(6.0),
        ];
        if !words.is_empty() && !open {
            lines.push(text(words));
        }
        if !words.is_empty() && open {
            lines.push(paragraph(words));
        }
        if let Some((_, buttons)) = buttons
            && open
            && !buttons.is_empty()
        {
            let buttons = buttons
                .iter()
                .map(|choice| button(choice.id.as_str(), choice.text.as_str()));
            lines.push(
                row(buttons)
                    .wrap()
                    .gap(look.size.button.between)
                    .line_gap(6.0)
                    .justify(Justify::End)
                    .margins(5.0, 0.0, 0.0, 0.0),
            );
        }
        let drawing = match &entry.icon {
            Some(icon) => self.icon(icon, look.size.icon_small),
            None => icon("app", look.size.icon_small),
        };
        let item = row([drawing, column(lines).gap(3.0).grow()])
            .align(Align::Start)
            .gap(7.0);
        if open {
            // The menu's selection color shows only around the row.
            column([item.padding(4.0).surface(Part::Header)]).padding(2.0)
        } else {
            item.padding(6.0)
        }
    }

    /// A question or a message in a window of its own.
    pub fn question(&self, question: &Question) -> View {
        let buttons = question.buttons.iter().map(|choice| {
            let view = button(choice.id, choice.text.as_str())
                .when(choice.default, |view| view.on_return().first_focus());
            let sleeps = choice.id.starts_with("battery.") && self.model.falls_asleep();
            let view = view.disabled(sleeps);
            match choice.id {
                "alert.cancel" | "alert.ok" | "battery.stay-on" | "battery.ok" => view.on_escape(),
                _ => view,
            }
        });
        alert(
            "alert",
            question.icon,
            question.text.as_str(),
            question.more.join("\n"),
            buttons,
        )
    }

    /// What `Ctrl+Alt+Del` opens, as it was in Windows 2000.
    pub fn box_of_five(&self) -> View {
        // All of them equally wide, whatever is written on them.
        let third = Track::Share(1.0, 0.0.into());
        let above = row([
            icon("doma", 32.0).rigid(),
            paragraph("If an app doesn't respond, Task Manager can end it.").grow(),
        ]);
        column([
            above.gap(14.0).align(Align::Center),
            separator(),
            grid(
                [third; 3],
                [
                    button("box.lock", "Lock"),
                    button("box.sign-out", "Sign out…"),
                    button("box.shut-down", "Shut down…"),
                    button("box.tasks", "Task Manager")
                        .on_return()
                        .first_focus(),
                    button("box.cancel", "Cancel").on_escape(),
                ],
            )
            .gap(6.0)
            .line_gap(6.0),
        ])
        .gap(10.0)
        .padding(12.0)
    }

    /// What `Super+P` opens: the four ways to use several displays, each with a drawing and what it means here.
    pub fn projection(&self, choosing: &Choosing, cx: &ViewCx) -> View {
        let sizes = &cx.look().size.projection;
        let several = &self.model.together().several;
        let rows = Projection::ALL.iter().enumerate().map(|(at, show)| {
            let chosen = *show == choosing.chosen;
            let off = several.is_alone() && at > 0;
            let ink = match (chosen, off) {
                (true, _) => Paint::SelectInk,
                (_, true) => Paint::InkSoft,
                _ => Paint::Ink,
            };
            let (name, says) = (several.name(*show), several.says(*show));
            let words = column([
                text(name).text(Type::ControlStrong).ink(ink),
                text(says.as_str())
                    .ink(ink)
                    .id(format!("projection.{at}.says"))
                    .role(Kit::Label),
            ]);
            let screens = Screens {
                show: *show,
                laptop: several.is_laptop(),
                second: !several.is_alone(),
            };
            row([drawn(screens, sizes.drawing), words.gap(1.0).grow()])
                .gap(sizes.gap)
                .align(Align::Center)
                .paddings(0.0, sizes.side, 0.0, sizes.side)
                .surface(Part::MenuItem)
                .selected(chosen)
                .height(sizes.row)
                .id(format!("projection.{at}"))
                .role(Kit::MenuItemRadio)
                .name(name)
                .value(says)
                .enabled(!off)
                .clickable()
        });
        let key = |key: &str, does: &str| {
            row([text(key).text(Type::ControlStrong), text(does)])
                .gap(5.0)
                .rigid()
        };
        let keys = match several.is_alone() {
            true => vec![key("Esc", "Close")],
            false => vec![
                key("P", "Next"),
                key("Return", "Take it"),
                key("Esc", "Leave it as it is"),
            ],
        };
        column([
            column(rows)
                .surface(Part::Sunk)
                .id("projection")
                .role(Kit::Menu)
                .name("What the screens show"),
            row(keys).gap(20.0).justify(Justify::Center),
        ])
        .gap(sizes.above)
        .padding(sizes.padding)
        .width(sizes.width)
        .surface(Part::Window)
    }

    /// The number of a display, large in its corner while the list is open. Two that show the same have both.
    pub fn number_of(&self, display: &str, cx: &ViewCx) -> View {
        let together = self.model.together();
        let shown = std::iter::once(display).chain(
            together
                .copies
                .iter()
                .map(String::as_str)
                .filter(|_| together.parts.first().is_some_and(|first| first == display)),
        );
        let numbers: Vec<String> = shown
            .filter_map(|name| together.several.number(name))
            .map(|number| number.to_string())
            .collect();
        let sizes = &cx.look().size.projection;
        let number = text(numbers.join(" | ")).text(Type::ScreenMark);
        row([number.id("projection.number").role(Kit::Label)])
            .justify(Justify::Center)
            .align(Align::Center)
            .paddings(sizes.mark[0], sizes.mark[1], sizes.mark[0], sizes.mark[1])
            .surface(Part::Window)
    }

    /// Asks whether something stays that has made a display dark. Display Properties asks the same about a layout.
    pub fn staying(&self, staying: &Staying) -> View {
        let mut left = Countdown::new(staying.of);
        left.set_left(staying.left);
        countdown(
            "projection.trial",
            "display",
            "Keep this layout?",
            staying.text.as_str(),
            left,
            [
                button("projection.keep", "Keep this layout")
                    .on_return()
                    .disabled(staying.busy),
                button("projection.go-back", "Go back")
                    .on_escape()
                    .disabled(staying.busy),
            ],
        )
    }

    /// Asks what the computer should do, and says what that would erase.
    pub fn leaving(&self, leaving: &Leaving) -> View {
        let chosen = How::ALL.iter().position(|how| *how == leaving.how);
        let choices = How::ALL.map(|how| {
            let id = match how {
                How::Restart => "alert.restart",
                How::ShutDown => "alert.shut-down",
                How::SignOut => "alert.sign-out",
            };
            Choice::new(how.words()).id(id)
        });
        let does = match leaving.how {
            How::Restart => "Closes all programs, and starts the computer again.",
            How::ShutDown => "Closes all programs, and turns the computer off.",
            How::SignOut => "Closes all programs.",
        };
        let mut lines = vec![
            text("What do you want the computer to do?"),
            drop_down("alert.how", chosen, choices)
                .name("What the computer does")
                .margins(6.0, 0.0, 6.0, 0.0),
            paragraph(does),
        ];
        if let Some((title, more)) = leaving.risk.words() {
            lines.push(separator().margins(9.0, 0.0, 8.0, 0.0));
            lines.push(label("alert.text", title).strong().wrapped());
            lines.extend(
                more.split('\n')
                    .map(|line| paragraph(line).margins(4.0, 0.0, 0.0, 0.0)),
            );
        }
        if matches!(leaving.risk, Risk::Folders(_)) {
            let keep = (!leaving.risk.folders().is_empty())
                .then(|| button("alert.keep", "Keep after restart"));
            let both = keep
                .into_iter()
                .chain([button("alert.let-go", "Don't warn again")]);
            lines.push(row(both).gap(8.0).margins(8.0, 0.0, 0.0, 0.0));
        }
        // Nobody loses files by pressing Return.
        let safe = leaving.risk == Risk::Nothing;
        let shows = matches!(leaving.risk, Risk::Folders(_) | Risk::Unknown)
            .then(|| button("alert.show-in-explorer", "Show in Explorer"));
        let buttons = shows.into_iter().chain([
            button("alert.ok", "OK").when(safe, |view| view.on_return().first_focus()),
            button("alert.cancel", "Cancel")
                .on_escape()
                .when(!safe, |view| view.on_return().first_focus()),
        ]);
        dialog("shutdown", lines, buttons)
    }

    /// Asks what a folder of the Start menu is called, and for a new one also where it goes.
    pub fn naming(&self, naming: &Naming) -> View {
        let name = text_field("folder.name", naming.name.as_str())
            .first_focus()
            .grow();
        let mut lines = vec![line("Name", name)];
        if matches!(naming.what, Named::NewFor(_)) {
            let at = naming.others.iter().position(|path| *path == naming.within);
            let paths = std::iter::once("").chain(naming.others.iter().map(String::as_str));
            let places = drop_down(
                "folder.in",
                Some(at.map_or(0, |at| at + 1)),
                paths.map(folder_name),
            );
            lines.push(line("In", places.grow()));
        }
        let buttons = [
            button("folder.ok", "OK")
                .enabled(naming.is_ready())
                .on_return(),
            button("folder.cancel", "Cancel").on_escape(),
        ];
        dialog("programs", [form(lines)], buttons)
    }

    /// What there is to say about changes, above their sign, which is this far from the right end of the balloon.
    pub fn balloon(&self, saying: &Saying, tail: f32) -> View {
        balloon("taskbar.balloon", saying.icon, &saying.title, &saying.words).tail_at(tail)
    }
}

/// A small x that closes something.
pub fn cross(id: &str, name: &str) -> View {
    row([View::of("", Role::None, Cross).size(16.0, 14.0)])
        .size(16.0, 14.0)
        .rigid()
        .surface(Part::Quick)
        .id(id)
        .role(Kit::Button)
        .name(name)
        .clickable()
}

fn knob(mut view: View, control: Knob) -> View {
    view.control = Some(Rc::new(control));
    view
}

fn says(value: u8, silent: bool) -> String {
    match silent {
        true => "Silent".into(),
        false => format!("{value}%"),
    }
}

fn slider_of(entry: &Entry, value: u8) -> View {
    let (id, name) = (entry.id.as_str(), entry.text.as_str());
    slider(id, name, f64::from(value), 0.0..=100.0)
}

fn level(entry: &Entry, value: u8, silent: bool) -> View {
    column([
        row([
            text(entry.text.as_str()).grow(),
            text(says(value, silent)).text(Type::Number),
        ]),
        slider_of(entry, value)
            .first_focus()
            .margins(3.0, 0.0, 0.0, 0.0),
    ])
    .paddings(6.0, 8.0, 6.0, 8.0)
    .width(196.0)
}

fn calendar(month: &Month, button: f32) -> View {
    let arrow = |id: &str, name: &str, sign| {
        row([View::of("", Role::None, Mark(sign))])
            .justify(Justify::Center)
            .align(Align::Center)
            .surface(Part::Button)
            .size(button, button)
            .id(id)
            .role(Kit::Button)
            .name(name)
            .tooltip(name)
            .clickable()
            .rigid()
    };
    let heading = row([
        arrow("taskbar.clock.previous", "Previous month", signs::LEFT),
        row([label("taskbar.month", month.title.as_str()).strong()])
            .justify(Justify::Center)
            .grow(),
        arrow("taskbar.clock.next", "Next month", signs::RIGHT),
    ])
    .align(Align::Center);
    let cell = |words: View| row([words]).justify(Justify::Center).size(26.0, 18.0);
    let names = WEEKDAYS.iter().map(|day| cell(text(*day)));
    let names = row(names)
        .surface(Part::PaneCap)
        .paddings(0.0, 4.0, 0.0, 4.0);
    let mut cells = Vec::new();
    for day in month.weeks.iter().flatten() {
        cells.push(match day {
            None => View::new(),
            Some(day) => {
                let words = text(day.to_string()).text(Type::Number);
                if Some(*day) == month.today {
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
    let columns = vec![Track::Is(26.0.into()); 7];
    let days = column([names, grid(columns, cells).paddings(3.0, 4.0, 4.0, 4.0)]);
    column([
        heading,
        days.surface(Part::Sunk).padding(2.0),
        row([link("taskbar.date", month.date.as_str()).tooltip("Go to today")])
            .justify(Justify::Center),
    ])
    .gap(6.0)
    .paddings(7.0, 8.0, 8.0, 8.0)
}
