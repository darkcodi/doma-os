//! Power Options, after the property sheet of Windows 2000.

use crate::desk::Desk;
use crate::page::{Cx, WINDOW};
use crate::pages::power::{
    ACTION, ADVANCED_TAB, ALARMS_TAB, Alarm, DELETE, METER_TAB, Msg, New, Power, SAVE_AS, When,
};
use crate::view::parts::{warning, words};
use crate::words::clock;
use doma_profile::{Minutes, PowerAction, Speed};
use doma_toolkit::{
    Align, Choice, Event, Track, Value, View, What, WindowSpec, alert, button, check_box, column,
    dialog, drop_down, grid, group, icon, label, paragraph, progress, row, slider, spacer, text,
    text_field,
};

const SCHEME: &str = "settings.power.scheme";
const SAVE: &str = "settings.power.save-as";
const REMOVE: &str = "settings.power.delete";
const NAME: &str = "settings.power.name";
const AWAKE: &str = "settings.power.awake";
const EACH: &str = "settings.power.each";
const LIMIT: &str = "settings.power.stop-charging";
const FULLY: &str = "settings.power.charge-fully";
const LID: &str = "settings.power.lid";
const BUTTON: &str = "settings.power.power-button";
const MOON: &str = "settings.power.moon-key";
const DARKER: &str = "settings.power.darker";
const THEN: &str = "settings.power.then";
/// What the IDs in the column for the battery end with.
const ON_BATTERY: &str = "-on-battery";

/// A drop-down of a scheme, and the words before it.
const WIDE: f32 = 122.0;
const WORDS: f32 = 150.0;
/// From a tick to what stands below its words.
const INDENT: f32 = 18.0;

pub fn view(page: &Power, tab: usize, desk: &Desk) -> View {
    match tab {
        ALARMS_TAB => column(Alarm::ALL.map(|one| alarm(page, one, desk))),
        METER_TAB => meter(page, desk),
        ADVANCED_TAB => advanced(page, desk),
        _ => schemes(page, desk),
    }
}

/// A picture and what the tab is for.
fn intro(page: &Power, words: &str) -> View {
    let sign = if page.has_battery() { "power" } else { "plug" };
    row([icon(sign, 32.0), paragraph(words).grow()]).gap(12.0)
}

/// Something to choose from. Without a profile, nobody knows what counts, and nothing can be chosen.
fn list<T: PartialEq>(
    id: &str,
    name: &str,
    now: Option<&T>,
    all: &[T],
    words: impl Fn(&T) -> String,
) -> View {
    let chosen = now.and_then(|now| all.iter().position(|one| one == now));
    drop_down(id, chosen, all.iter().map(|one| Choice::new(words(one))))
        .name(name)
        .enabled(!all.is_empty())
}

fn schemes(page: &Power, desk: &Desk) -> View {
    let ready = desk.setup().is_some();
    let all = page.schemes(desk);
    let scheme = page.scheme(desk);
    let names: Vec<String> = all.iter().map(|one| page.title(one)).collect();
    let now = scheme.as_ref().map(|scheme| page.title(scheme));
    let choose = list(SCHEME, "Power scheme", now.as_ref(), &names, String::clone);
    let choose = match ready {
        true => choose.unchosen("None of these"),
        false => choose,
    };
    let below = row([
        spacer(),
        button(SAVE, "Save as…").enabled(ready),
        button(REMOVE, "Delete").enabled(page.can_delete(desk)),
    ])
    .gap(6.0)
    .margins(8.0, 0.0, 0.0, 0.0);
    let title = match now {
        Some(name) => format!("Settings for {name}"),
        None => "Settings".into(),
    };
    column([
        intro(
            page,
            "Pick the scheme that suits how you use this computer. What you change below belongs to that scheme.",
        ),
        group(
            "settings.power.schemes",
            "Power schemes",
            [column([choose, below])],
        ),
        group("settings.power.settings", title, [values(page, desk)]),
        awake(page, desk),
    ])
}

/// **Stay awake**, and in one line that the times above don't count now.
fn awake(page: &Power, desk: &Desk) -> View {
    let now = page.awake();
    let says = now.map(|awake| {
        let end = awake.until.and_then(|until| clock(until, &desk.now()));
        let end = end.unwrap_or_else(|| "you turn it off".into());
        let says = format!("The times above don't count until {end}.");
        words("settings.power.awake.note", says)
            .soft()
            .margins(2.0, 0.0, 0.0, INDENT)
    });
    let tick = check_box(AWAKE, "Stay awake", now.is_some()).enabled(page.has_session());
    column([tick].into_iter().chain(says)).margins(8.0, 0.0, 0.0, 0.0)
}

/// The times and the speed: one column, or two if there is a battery.
fn values(page: &Power, desk: &Desk) -> View {
    let columns: &[(When, &str, &str)] = match page.has_battery() {
        true => &[
            (When::PluggedIn, "", "plugged in"),
            (When::OnBattery, ON_BATTERY, "on battery"),
        ],
        false => &[(When::PluggedIn, "", "")],
    };
    let named = |words: &str, when: &str| match when {
        "" => words.to_owned(),
        when => format!("{words}, {when}"),
    };
    let mut cells = Vec::new();
    if page.has_battery() {
        let head =
            |sign: &str, words: &str| row([icon(sign, 16.0), text(words)]).gap(5.0).height(20.0);
        cells.extend([
            View::new(),
            head("plug", "Plugged in"),
            head("battery", "On battery"),
        ]);
    }
    let times = |id: &str, words: &str, of: fn(&doma_profile::SchemeValues) -> Minutes| {
        let lists = columns.iter().map(move |(when, end, name)| {
            let now = page.values(*when, desk).as_ref().map(of);
            let all = now.map_or_else(Vec::new, Power::times);
            let id = format!("settings.power.{id}{end}");
            list(&id, &named(words, name), now.as_ref(), &all, |time| {
                Power::time_words(*time)
            })
        });
        std::iter::once(text(words))
            .chain(lists)
            .collect::<Vec<_>>()
    };
    let displays = match page.has_battery() {
        true => "Switch off the display after",
        // A computer on a desk often has several.
        false => "Switch off the displays after",
    };
    cells.extend(times("displays-off", displays, |values| {
        values.displays_off
    }));
    cells.extend(times("sleep", "Sleep after", |values| values.sleep));
    let speeds: Vec<(Option<Speed>, Vec<Speed>)> = columns
        .iter()
        .map(|(when, ..)| {
            let now = page.values(*when, desk).map(|values| values.speed);
            (now, now.map_or_else(Vec::new, |now| page.speeds(now)))
        })
        .collect();
    // Not every computer has a choice.
    if speeds.iter().any(|(_, all)| !all.is_empty()) {
        cells.push(text("Speed"));
        for ((_, end, name), (now, all)) in columns.iter().zip(&speeds) {
            let id = format!("settings.power.speed{end}");
            cells.push(list(
                &id,
                &named("Speed", name),
                now.as_ref(),
                all,
                |speed| speed.title().to_owned(),
            ));
        }
    }
    let words = match page.has_battery() {
        true => WORDS,
        // There is room, and one letter more.
        false => WORDS + WIDE / 4.0,
    };
    let tracks = std::iter::once(Track::Is(words.into()))
        .chain(columns.iter().map(|_| Track::Is(WIDE.into())));
    grid(tracks.collect::<Vec<_>>(), cells)
        .gap(10.0)
        .line_gap(7.0)
        .align(Align::Center)
}

fn alarm(page: &Power, alarm: Alarm, desk: &Desk) -> View {
    let id = |what: &str| format!("settings.power.{}.{what}", alarm.id());
    let level = page.level(alarm, desk);
    let (on, percent) = level.unwrap_or((false, 0));
    let does = page.alarmed(alarm, desk);
    let (title, says) = match alarm {
        Alarm::Low => ("Low battery", "Warn when the battery is down to"),
        Alarm::NearlyEmpty => ("Nearly empty", "Act when the battery is down to"),
    };
    let most = f64::from(alarm.most());
    let shown = format!("{percent}%");
    group(
        format!("settings.power.{}", alarm.id()),
        title,
        [
            row([
                check_box(id("on"), says, on)
                    .enabled(level.is_some())
                    .rigid(),
                label(id("percent"), shown.as_str())
                    .strong()
                    .disabled(!on)
                    .rigid(),
            ])
            .gap(4.0),
            row([
                text("0%").soft().rigid(),
                slider(
                    id("level"),
                    format!("{title}, percent"),
                    percent.into(),
                    0.0..=most,
                )
                .steps(1.0)
                .value(shown)
                .enabled(on)
                .grow(),
                text(format!("{most}%")).soft().rigid(),
            ])
            .gap(8.0)
            .margins(6.0, 0.0, 4.0, INDENT),
            row([
                column([
                    label(id("message"), does.message),
                    label(id("then"), does.then),
                ])
                .grow(),
                button(id("action"), "Alarm action…").enabled(on).rigid(),
            ])
            .align(Align::End)
            .margins(0.0, 0.0, 0.0, INDENT),
        ],
    )
}

fn meter(page: &Power, desk: &Desk) -> View {
    let line = |words: &str, id: &str, value: String| {
        let value = label(format!("settings.power.{id}"), value).strong();
        row([text(words).width(WORDS).rigid(), value]).gap(8.0)
    };
    let mut parts = vec![
        line("Current power source:", "source", page.source().into()),
        line(page.left_in(), "left", page.left().unwrap_or_default()),
    ];
    parts.extend(
        page.holds()
            .map(|holds| line("It still holds:", "holds", holds)),
    );
    parts.push(
        progress("settings.power.level", page.left_in(), page.part_left())
            .margins(8.0, 0.0, 10.0, 0.0),
    );
    let batteries = page.batteries();
    if !batteries.is_empty() {
        parts.push(check_box(EACH, "Show each battery", page.each));
    }
    if page.each {
        let cells = batteries.into_iter().map(|one| {
            let soft = one.holds.map(|holds| text(holds).soft());
            let lines = [text(one.name.as_str()).strong(), text(one.level)];
            row([icon(one.icon, 32.0), column(lines.into_iter().chain(soft))]).gap(8.0)
        });
        let cells: Vec<View> = cells.collect();
        if !cells.is_empty() {
            let half = Track::Share(1.0, 0.0.into());
            parts.push(
                grid([half; 2], cells)
                    .gap(12.0)
                    .line_gap(8.0)
                    .margins(12.0, 0.0, 4.0, 0.0),
            );
        }
    }
    column([
        group("settings.power.status", "Power status", parts),
        group(
            "settings.power.charging",
            "Charging",
            [charging(page, desk)],
        ),
    ])
}

fn charging(page: &Power, desk: &Desk) -> View {
    let Some(stops_at) = page.stops_at() else {
        return text("This computer can't stop charging at 80%.")
            .id("settings.power.no-limit")
            .soft();
    };
    let on = page.stops_charging(desk);
    let fully = page.charges_fully();
    // Beside a limit that is off, there is nothing to make an exception of.
    let once = (on == Some(true) && page.has_session()).then(|| {
        button(
            FULLY,
            match fully {
                true => format!("Stop at {stops_at}% again"),
                false => "Charge fully once".into(),
            },
        )
        .rigid()
    });
    let tick = check_box(
        LIMIT,
        format!("Stop charging at {stops_at}%"),
        on == Some(true),
    )
    .enabled(on.is_some())
    .grow();
    let more = match (on, fully) {
        (Some(true), true) => {
            format!("This once, it charges fully. After that, it stops at {stops_at}% again.")
        }
        _ => "Batteries that are rarely full keep their strength for more years.".into(),
    };
    column([
        row([tick].into_iter().chain(once))
            .gap(8.0)
            .align(Align::Center),
        text(more)
            .id("settings.power.charging.note")
            .soft()
            .margins(0.0, 0.0, 0.0, INDENT),
    ])
}

fn advanced(page: &Power, desk: &Desk) -> View {
    let ask = |words: &str, list: View| column([text(words), list]).gap(3.0);
    let title = |action: &PowerAction| action.title().to_owned();
    let power = desk.setup().map(|setup| setup.power);
    let buttons: &[PowerAction] = match power {
        Some(_) => &PowerAction::OF_BUTTONS,
        None => &[],
    };
    let mut asks = Vec::new();
    if page.has_lid() {
        let (lids, now, differs) = match page.lid(desk) {
            None => (&[][..], None, String::new()),
            Some((one, other)) => (
                &PowerAction::OF_LID[..],
                (one == other || !page.has_battery()).then_some(one),
                Power::lid_differs(one, other),
            ),
        };
        let lid = list(LID, "When I close the lid", now.as_ref(), lids, title);
        asks.push(ask("When I close the lid:", lid.unchosen(differs)));
    }
    let button = power.map(|power| power.power_button);
    asks.push(ask(
        "When I press the power button:",
        list(
            BUTTON,
            "When I press the power button",
            button.as_ref(),
            buttons,
            title,
        ),
    ));
    let moon = power.map(|power| power.moon_key);
    asks.push(ask(
        "When I press the key with the moon:",
        list(
            MOON,
            "When I press the key with the moon",
            moon.as_ref(),
            buttons,
            title,
        ),
    ));
    let (what, name) = match page.has_lid() {
        true => (
            "Choose what the lid, the button and the key do.",
            "Lid and buttons",
        ),
        false => ("Choose what the button and the key do.", "Buttons"),
    };
    let darker = desk.setup().map(|setup| setup.power_on_battery.darker);
    let options = page.has_battery().then(|| {
        let words = "Make the display a little darker on battery";
        let darker = check_box(DARKER, words, darker == Some(true)).enabled(darker.is_some());
        group("settings.power.options", "Options", [darker])
    });
    let parts = [
        intro(page, what),
        group("settings.power.buttons", name, [column(asks).gap(9.0)]),
    ];
    column(parts.into_iter().chain(options))
}

pub fn windows(page: &Power) -> Vec<WindowSpec> {
    let dialog =
        |key: &str, title: &str, width| WindowSpec::dialog(key, title, WINDOW, width).icon("power");
    let save = page
        .new_name()
        .map(|_| dialog(SAVE_AS, "Save scheme", 330.0));
    let delete = page
        .leaves()
        .map(|_| WindowSpec::alert(DELETE, "Delete scheme?", WINDOW).icon("power"));
    let action = page.alarm().map(|alarm| {
        let title = match alarm {
            Alarm::Low => "Alarm action: low battery",
            Alarm::NearlyEmpty => "Alarm action: nearly empty",
        };
        dialog(ACTION, title, 360.0)
    });
    save.into_iter().chain(delete).chain(action).collect()
}

pub fn window(page: &Power, desk: &Desk) -> View {
    if let Some(name) = page.new_name() {
        return save_as(page, name, desk);
    }
    if let Some(alarm) = page.alarm() {
        return action(page, alarm, desk);
    }
    let name = page.leaves().unwrap_or_default();
    alert(
        "settings.power.delete-scheme",
        "question",
        format!("Delete the scheme “{name}”?"),
        "Only its name goes. This computer keeps the times and the speed that it has now.",
        [
            button("settings.power.delete.ok", "Delete").on_return(),
            button("settings.power.cancel", "Cancel").on_escape(),
        ],
    )
}

fn save_as(page: &Power, name: &str, desk: &Desk) -> View {
    let field = text_field(NAME, name)
        .name("Save this power scheme as")
        .first_focus()
        .margins(4.0, 0.0, 0.0, 0.0);
    let note = page.name_note(desk).map(|(bad, note)| {
        let note = match bad {
            true => warning("settings.power.name.note", &note),
            false => words("settings.power.name.note", note).soft(),
        };
        note.margins(6.0, 0.0, 0.0, 0.0)
    });
    let content = [text("Save this power scheme as:"), field]
        .into_iter()
        .chain(note);
    dialog(
        "power",
        content,
        [
            button("settings.power.save", "Save")
                .enabled(!name.trim().is_empty())
                .on_return(),
            button("settings.power.cancel", "Cancel").on_escape(),
        ],
    )
}

fn action(page: &Power, alarm: Alarm, desk: &Desk) -> View {
    let does = page.alarmed(alarm, desk);
    let (_, percent) = page.level(alarm, desk).unwrap_or_default();
    let now = page.action(alarm, desk);
    let then = list(
        THEN,
        "Then",
        now.as_ref(),
        &PowerAction::OF_BATTERY,
        |action| action.title().to_owned(),
    );
    dialog(
        "battery-empty",
        [
            text(format!("When the battery is down to {percent}%")).strong(),
            words("settings.power.shows", does.shows).margins(4.0, 0.0, 10.0, 0.0),
            row([text("Then:").rigid(), then.width(WIDE)]).gap(8.0),
            words("settings.power.does", does.does).margins(6.0, 0.0, 0.0, 0.0),
        ],
        [button("settings.power.close", "Close")
            .on_return()
            .on_escape()],
    )
}

pub fn event(page: &mut Power, event: &Event, desk: &Desk, cx: &mut Cx<Msg>) {
    let id = event.id.as_str();
    match (id, &event.what) {
        ("", What::Close | What::Cancel) if event.window != "power" => page.close_window(),
        ("settings.power.cancel" | "settings.power.close", What::Activate) => page.close_window(),
        (SCHEME, What::Change(Value::Choice(at))) => page.choose_scheme(*at, desk, cx),
        (SAVE, What::Activate) => page.ask_for_name(desk),
        (NAME, What::Change(Value::Text(name))) => page.type_name(name.clone()),
        (NAME, What::Submit) | ("settings.power.save", What::Activate) => page.save_as(desk, cx),
        (REMOVE, What::Activate) => page.ask_to_delete(desk),
        ("settings.power.delete.ok", What::Activate) => page.delete(desk, cx),
        (EACH, What::Change(Value::Bool(on))) => page.each = *on,
        (LIMIT, What::Change(Value::Bool(on))) => page.set_stops_charging(*on, desk, cx),
        (FULLY, What::Activate) => page.charge_fully(!page.charges_fully(), cx),
        (AWAKE, What::Change(Value::Bool(on))) => page.stay_awake(*on, cx),
        (DARKER, What::Change(Value::Bool(on))) => page.set_darker(*on, desk, cx),
        (LID | BUTTON | MOON | THEN, What::Change(Value::Choice(at))) => {
            let all: &[PowerAction] = match id {
                LID => &PowerAction::OF_LID,
                THEN => &PowerAction::OF_BATTERY,
                _ => &PowerAction::OF_BUTTONS,
            };
            let Some(action) = all.get(*at).copied() else {
                return;
            };
            match id {
                LID => page.set_lid(action, desk, cx),
                BUTTON => page.set_power_button(action, desk, cx),
                MOON => page.set_moon_key(action, desk, cx),
                _ => page.set_action(action, desk, cx),
            }
        }
        (_, what) => {
            let Some(id) = id.strip_prefix("settings.power.") else {
                return;
            };
            if let What::Change(Value::Choice(at)) = what {
                value_chosen(page, id, *at, desk, cx);
            }
            let alarm = Alarm::ALL.into_iter().find_map(|alarm| {
                let rest = id.strip_prefix(alarm.id())?.strip_prefix('.')?;
                Some((alarm, rest))
            });
            match (alarm, what) {
                (Some((alarm, "on")), What::Change(Value::Bool(on))) => {
                    page.switch_alarm(alarm, *on, desk, cx);
                }
                (Some((alarm, "level")), What::Change(Value::Number(to))) => page.slide(alarm, *to),
                (Some((_, "level")), What::Submit) => page.let_go(desk, cx),
                (Some((alarm, "action")), What::Activate) => page.show_action(alarm),
                _ => {}
            }
        }
    }
}

/// A line of the scheme has another value.
fn value_chosen(page: &mut Power, id: &str, at: usize, desk: &Desk, cx: &mut Cx<Msg>) {
    let (what, when) = match id.strip_suffix(ON_BATTERY) {
        Some(what) => (what, When::OnBattery),
        None => (id, When::PluggedIn),
    };
    let Some(now) = page.values(when, desk) else {
        return;
    };
    let time = |now: Minutes| Power::times(now).get(at).copied();
    let new = match what {
        "displays-off" => time(now.displays_off).map(New::DisplaysOff),
        "sleep" => time(now.sleep).map(New::Sleep),
        "speed" => page.speeds(now.speed).get(at).copied().map(New::Speed),
        _ => None,
    };
    if let Some(new) = new {
        page.change(when, new, desk, cx);
    }
}
