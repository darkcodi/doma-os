//! Power Options, after the property sheet of Windows 2000.

use crate::desk::Desk;
use crate::page::{Cx, WINDOW};
use crate::pages::power::{
    ACTION, ADVANCED_TAB, ALARMS_TAB, Alarm, METER_TAB, Msg, New, Power, Values, When,
};
use crate::view::parts::words;
use crate::words::ahead;
use doma_profile::{Minutes, PowerAction, PowerMode};
use doma_toolkit::{
    Align, Choice, Event, Track, Value, View, What, WindowSpec, button, check_box, column, dialog,
    drop_down, grid, group, icon, label, paragraph, progress, radio, radios, row, slider, text,
};

const MODE: &str = "settings.power.mode";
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

/// A column for plugged in or on battery, and the words before it.
const WIDE: f32 = 122.0;
const WORDS: f32 = 150.0;
/// A line with a radio button.
const LINE: f32 = 20.0;
/// From a tick to what stands below its words.
const INDENT: f32 = 18.0;

pub fn view(page: &Power, tab: usize, desk: &Desk) -> View {
    match tab {
        ALARMS_TAB => column(Alarm::ALL.map(|one| alarm(page, one, desk))),
        METER_TAB => meter(page, desk),
        ADVANCED_TAB => advanced(page, desk),
        _ => modes(page, desk),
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

fn modes(page: &Power, desk: &Desk) -> View {
    let note = page
        .mode_note()
        .map(|note| words("settings.power.mode.note", note).soft());
    let mode = [mode(page, desk)].into_iter().chain(note);
    column([
        intro(
            page,
            "Choose how much power this computer uses, and what it does when nobody is there.",
        ),
        group(
            "settings.power.modes",
            "Power mode",
            [column(mode).gap(6.0)],
        ),
        group(
            "settings.power.nobody",
            "When nobody uses this computer",
            [times(page, desk)],
        ),
        awake(page, desk),
    ])
}

/// What each column is for, what its IDs end with, and what is added to the names in it.
type Column = (When, &'static str, &'static str);

/// One column, or two if there is a battery.
fn columns(page: &Power) -> &'static [Column] {
    match page.has_battery() {
        true => &[
            (When::PluggedIn, "", ", plugged in"),
            (When::OnBattery, ON_BATTERY, ", on battery"),
        ],
        false => &[(When::PluggedIn, "", "")],
    }
}

/// What stands above two columns.
fn heads(page: &Power) -> Vec<View> {
    let head = |sign: &str, words: &str| row([icon(sign, 16.0), text(words)]).gap(5.0).height(20.0);
    match page.has_battery() {
        true => vec![
            View::new(),
            head("plug", "Plugged in"),
            head("battery", "On battery"),
        ],
        false => Vec::new(),
    }
}

fn in_columns(page: &Power, cells: Vec<View>) -> View {
    let words = match page.has_battery() {
        true => WORDS,
        // There is room, and one letter more.
        false => WORDS + WIDE / 4.0,
    };
    let tracks = std::iter::once(Track::Is(words.into()))
        .chain(columns(page).iter().map(|_| Track::Is(WIDE.into())));
    grid(tracks.collect::<Vec<_>>(), cells)
        .gap(10.0)
        .line_gap(7.0)
        .align(Align::Center)
}

/// What a mode does, in a few words.
fn does(mode: PowerMode) -> &'static str {
    match mode {
        PowerMode::PowerSaver => "Slower, uses least power",
        PowerMode::Balanced => "Fast when it has to be",
        PowerMode::Performance => "Fastest, uses most power",
    }
}

/// The three modes, once or twice.
fn mode(page: &Power, desk: &Desk) -> View {
    let line = |view: View| row([view]).height(LINE);
    let mut cells = heads(page);
    let explained =
        PowerMode::ALL.map(|mode| line(text(does(mode)).soft().margins(1.0, 0.0, 0.0, 0.0)));
    cells.push(column(explained));
    cells.extend(columns(page).iter().map(|(when, end, name)| {
        let id = format!("{MODE}{end}");
        let now = page.values(*when, desk).map(|values| values.mode);
        let one = |mode: PowerMode| {
            let one = radio(
                format!("{id}.{}", mode.name()),
                mode.title(),
                now == Some(mode),
            );
            line(one.enabled(now.is_some() && page.has_mode(mode)))
        };
        radios(&id, format!("Power mode{name}"), PowerMode::ALL.map(one))
    }));
    in_columns(page, cells)
}

/// **Stay awake**, and in one line that the times above don't count now.
fn awake(page: &Power, desk: &Desk) -> View {
    let now = page.awake();
    let says = now.map(|awake| {
        let end = awake.until.and_then(|until| ahead(until, &desk.now()));
        let end = end.unwrap_or_else(|| "you turn it off".into());
        let says = format!("The times above don't count until {end}.");
        words("settings.power.awake.note", says)
            .soft()
            .margins(2.0, 0.0, 0.0, INDENT)
    });
    let tick = check_box(AWAKE, "Stay awake", now.is_some()).enabled(page.has_session());
    column([tick].into_iter().chain(says))
}

fn times(page: &Power, desk: &Desk) -> View {
    let mut cells = heads(page);
    let mut line = |id: &str, words: &str, of: fn(&Values) -> Minutes| {
        cells.push(text(words));
        cells.extend(columns(page).iter().map(|(when, end, name)| {
            let now = page.values(*when, desk).as_ref().map(of);
            let all = now.map_or_else(Vec::new, Power::times);
            let id = format!("settings.power.{id}{end}");
            list(&id, &format!("{words}{name}"), now.as_ref(), &all, |time| {
                Power::time_words(*time)
            })
        }));
    };
    let displays = match page.has_battery() {
        true => "Switch off the display after",
        // A computer on a desk often has several.
        false => "Switch off the displays after",
    };
    line("displays-off", displays, |values| values.displays_off);
    line("sleep", "Sleep after", |values| values.sleep);
    in_columns(page, cells)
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
    let action = page.alarm().map(|alarm| {
        let title = match alarm {
            Alarm::Low => "Alarm action: low battery",
            Alarm::NearlyEmpty => "Alarm action: nearly empty",
        };
        WindowSpec::dialog(ACTION, title, WINDOW, 360.0).icon("power")
    });
    action.into_iter().collect()
}

pub fn window(page: &Power, desk: &Desk) -> View {
    match page.alarm() {
        Some(alarm) => action(page, alarm, desk),
        None => View::new(),
    }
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
        ("settings.power.close", What::Activate) => page.close_window(),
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
                time_chosen(page, id, *at, desk, cx);
            }
            if let (Some((list, mode)), What::Change(Value::Bool(true))) =
                (id.split_once('.'), what)
            {
                let when = match list {
                    "mode" => Some(When::PluggedIn),
                    "mode-on-battery" => Some(When::OnBattery),
                    _ => None,
                };
                let mode = PowerMode::ALL.into_iter().find(|one| one.name() == mode);
                if let (Some(when), Some(mode)) = (when, mode) {
                    page.change(when, New::Mode(mode), desk, cx);
                }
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

fn time_chosen(page: &mut Power, id: &str, at: usize, desk: &Desk, cx: &mut Cx<Msg>) {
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
        _ => None,
    };
    if let Some(new) = new {
        page.change(when, new, desk, cx);
    }
}

pub fn ups(ups: doma_platform::power::Battery, source: &str) -> View {
    let line = |id: &str, name: &str, value: &str| {
        row([text(name).width(WORDS).rigid(), label(id, value).strong()]).gap(8.0)
    };
    column([
        row([icon("plug", 32.0), paragraph("The uninterruptible power supply (UPS) keeps this computer running during a power cut.").grow()]).gap(12.0),
        group("settings.power.ups", "Power status", [
            line("settings.power.ups.source", "Current power source:", source),
            line("settings.power.ups.charge", "UPS charge:", &format!("{}%", ups.percent)),
            progress("settings.power.ups.level", "UPS charge", f64::from(ups.percent) / 100.0).margins(8.0,0.0,10.0,0.0),
        ]),
        group("settings.power.cut", "During a power cut", [
            paragraph("The power mode and times stay the same."),
            paragraph("Doma warns you when the UPS runs low."),
        ]),
    ])
}
