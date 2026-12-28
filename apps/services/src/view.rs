//! How the window looks: that of Services in Windows 2000, with a plain name and a sentence for each.

use crate::app::{Asking, Services};
use crate::rows::{Row, starts_word};
use doma_toolkit::*;
use doma_units::act::Act;
use doma_units::systemd::{Starts, State};
use jiff::ZonedDateTime;

pub const MAIN: &str = "services";
pub const ASK: &str = "services.ask";
pub const TROUBLE: &str = "services.trouble";
pub const LIST: &str = "services.list";
/// A row, with its key behind.
pub const ROW: &str = "services.row.";

pub fn spec() -> WindowSpec {
    let [width, height] = Look::built_in().size.open.services;
    WindowSpec::new(MAIN, "Services", width, height)
        .icon("services")
        .min_size(480.0, 280.0)
}

pub fn columns() -> Columns {
    let sizes = &Look::built_in().size.services;
    Columns::new([
        Column::growing("name", "Name", sizes.name),
        Column::new("about", "What it does", sizes.about),
        Column::new("state", "State", sizes.state),
        Column::new("starts", "Starts", sizes.starts),
        Column::new("memory", "Memory", sizes.memory).right(),
    ])
}

/// `6 MB`, `1.2 GB`
pub fn megabytes(bytes: u64) -> String {
    let megabytes = bytes as f64 / f64::from(1 << 20);
    match megabytes {
        0.0 => "0 MB".into(),
        less if less < 1.0 => "1 MB".into(),
        some if some < 1000.0 => format!("{some:.0} MB"),
        many => format!("{:.1} GB", many / 1024.0),
    }
}

/// `09:12`, `yesterday, 09:12`, `24 December, 09:12`
fn since(at: i64, now: &ZonedDateTime) -> Option<String> {
    let at = jiff::Timestamp::from_microsecond(at)
        .ok()?
        .to_zoned_datetime(now.time_zone().clone());
    let yesterday = now.date().yesterday().ok();
    Some(match () {
        _ if at.date() == now.date() => at.strftime("%H:%M").to_string(),
        _ if yesterday == Some(at.date()) => at.strftime("yesterday, %H:%M").to_string(),
        _ if at.year() == now.year() => at.strftime("%-d %B, %H:%M").to_string(),
        _ => at.strftime("%-d %B %Y").to_string(),
    })
}

/// `Running since 09:12`
pub fn state(row: &Row, now: &ZonedDateTime) -> String {
    let since = row
        .service
        .as_ref()
        .and_then(|service| since(service.since?, now));
    let with = |words: &str| match &since {
        Some(since) => format!("{words} since {since}"),
        None => words.to_owned(),
    };
    match row.state() {
        State::Running => with("Running"),
        State::Done => with("Done"),
        State::Failed => with("Failed"),
        State::Starting => "Starting".into(),
        State::Restarting => "It ends again and again, and systemd restarts it".into(),
        State::Stopping => "Stopping".into(),
        State::Off if row.key.unit == "search-index" && row.starts != Starts::Never => "On".into(),
        State::Off => "Not running".into(),
    }
}

pub fn main(app: &Services, cx: &ViewCx) -> View {
    let sizes = &cx.look().size.services;
    let content = match app.is_gone {
        true => empty(
            "services.gone",
            "systemd doesn't answer",
            "What runs in the background can't be read right now.",
        )
        .surface(Part::Field)
        .grow(),
        false => list(app, cx),
    };
    let rows = app.rows();
    let running = rows
        .iter()
        .filter(|row| row.state() == State::Running)
        .count();
    let memory: u64 = rows.iter().filter_map(|row| app.memory.get(&row.key)).sum();
    let count = match rows.len() {
        1 => "1 service".to_owned(),
        count => format!("{count} services"),
    };
    let memory = if memory == 0 {
        String::new()
    } else {
        format!("Memory: {}", megabytes(memory))
    };
    column([
        menu_bar_with_logo(menus(app)),
        tools(app),
        row([pane(app, cx), content])
            .surface(Part::Sunk)
            .align(Align::Stretch)
            .min_height(0.0)
            .grow(),
        row([check_box(
            "services.system",
            "Show the system's services",
            app.all,
        )])
        .align(Align::Center)
        .paddings(5.0, 6.0, 5.0, 6.0)
        .rigid(),
        status_bar([
            label("services.count", count),
            label("services.running", format!("{running} running")).width(sizes.running),
            label("services.memory", memory).width(sizes.total),
        ]),
    ])
}

fn act_word(act: Act) -> &'static str {
    match act {
        Act::Start => "Start",
        Act::Stop => "Stop",
        Act::Restart => "Restart",
    }
}

/// What can be done with the chosen one, for the menus.
fn acts(app: &Services) -> Vec<MenuItem> {
    let row = app.chosen();
    let can = |act: Act| row.is_some_and(|row| app.can(row, act));
    let mut items: Vec<MenuItem> = Act::ALL
        .into_iter()
        .map(|act| {
            MenuItem::new(format!("services.{}", act.word()), act_word(act)).disabled(!can(act))
        })
        .collect();
    items.push(MenuItem::line());
    items.push(
        MenuItem::new("services.events-of", "Its lines in Event Viewer")
            .disabled(!row.is_some_and(Row::can_act)),
    );
    items
}

fn menus(app: &Services) -> Vec<Menu> {
    let mut action = acts(app);
    let properties = MenuItem::new("services.properties", "Properties").keys("Alt+Return");
    action.push(properties.disabled(app.chosen().is_none()));
    vec![
        Menu::new(
            "services.menu.file",
            "File",
            [MenuItem::new("services.close", "Close").keys("Alt+W")],
        ),
        Menu::new("services.menu.action", "Action", action),
        Menu::new(
            "services.menu.view",
            "View",
            [MenuItem::new("services.system.menu", "The system's services").checked(app.all)],
        ),
        Menu::help("services"),
    ]
}

/// What a right-click on a row offers.
pub fn row_menu(app: &Services) -> Vec<MenuItem> {
    if app.chosen().is_none() {
        return Vec::new();
    }
    let mut items = acts(app);
    items.push(MenuItem::line());
    items.push(MenuItem::new("services.properties", "Properties").bold());
    items
}

fn tools(app: &Services) -> View {
    let row = app.chosen();
    let tool_for = |act: Act, icon: &str| {
        let can = row.is_some_and(|row| app.can(row, act));
        tool(format!("services.{}", act.word()), icon)
            .words(act_word(act))
            .disabled(!can)
    };
    tool_bar([
        tool_for(Act::Start, "svc-start"),
        tool_for(Act::Stop, "svc-stop"),
        tool_for(Act::Restart, "refresh"),
        tool_line(),
        tool("services.properties", "properties")
            .words("Properties")
            .disabled(row.is_none()),
        tool_line(),
        tool("services.search", "search").words("Search"),
    ])
}

/// The words at the left: about the one that is chosen.
fn pane(app: &Services, cx: &ViewCx) -> View {
    let about = match app.chosen() {
        None => vec![paragraph(
            "Services run in the background, without a window. Select one to see what it does.",
        )],
        Some(row) => {
            let mut about = vec![
                paragraph(row.name.as_str())
                    .text(Type::Strong)
                    .role(Role::None),
                paragraph(row.key.unit.as_str()).soft(),
                gap(6.0),
                paragraph(format!("{}.", row.about.trim_end_matches('.'))).id("services.what"),
                gap(6.0),
                paragraph(state(row, cx.now())).id("services.state"),
            ];
            if let Some(memory) = app.memory.get(&row.key).filter(|_| row.is_on()) {
                about.push(paragraph(format!("Memory: {}", megabytes(*memory))));
            }
            if app.pending(row).is_some() {
                let words = format!(
                    "Starts: {}, once your change is active.",
                    starts_word(app.starts(row)).to_lowercase()
                );
                about.extend([
                    gap(6.0),
                    paragraph(words).id("services.pending"),
                    link("services.changes", "Your changes"),
                ]);
            }
            about.push(gap(10.0));
            if row.is_systems() {
                about.push(paragraph(
                    "The system needs this one. Doma asks before it stops it.",
                ));
                about.push(gap(10.0));
            }
            let links = [
                (Act::Start, "Start the service"),
                (Act::Stop, "Stop the service"),
                (Act::Restart, "Restart the service"),
            ];
            let links = links.into_iter().filter(|(act, _)| app.can(row, *act));
            about.extend(
                links.map(|(act, words)| link(format!("services.link.{}", act.word()), words)),
            );
            about.push(link("services.link.properties", "Properties"));
            about
        }
    };
    let also = [
        link("services.tasks", "Task Manager"),
        link("services.events", "Event Viewer"),
    ];
    let whole = Len::Part(1.0);
    let pane = side_pane("services.pane", "services", "Services", about, also)
        .width(whole)
        .min_height(whole);
    column([scroll("services.pane.scroll", pane).bar_when_needed()])
        .width(cx.look().size.pane.width)
        .rigid()
}

fn list(app: &Services, cx: &ViewCx) -> View {
    let columns = app.columns.fit(cx, LIST);
    let rows = app.rows();
    List::new(LIST, rows.len())
        .name("Services")
        .columns(&columns)
        .selection(&Selection::maybe(app.chosen_at()))
        .menu_on_rows()
        .show(cx, |at| {
            let one = &rows[at];
            let pale = |view: View| if one.is_systems() { view.soft() } else { view };
            let name = pale(item_name(one.name.as_str()));
            // Only a name that nobody has chosen for this list is longer, and then there is no room for a second one.
            let is_long = one.name.chars().count() > 28;
            let named = row([
                icon(one.icon, 16.0),
                if is_long { name } else { name.rigid() },
                // Also for the eyes of whoever looks for it by the name that systemd has.
                text(one.key.unit.as_str())
                    .soft()
                    .cut_end()
                    .margins(0.0, 0.0, 0.0, 3.0)
                    .when(is_long || one.key.unit == one.name, |_| View::new()),
            ])
            .gap(3.0)
            .align(Align::Center);
            let memory = app.memory.get(&one.key).filter(|_| one.is_on());
            let memory = memory.map(|memory| megabytes(*memory)).unwrap_or_default();
            let cells = [
                named,
                pale(text(one.about.as_str())).cut_end(),
                pale(text(one.state_word())),
                pale(text(starts_word(one.starts))),
                pale(text(memory)),
            ];
            columns
                .row(cx, cells)
                .id(format!("{ROW}{}", one.key.text()))
                .name(one.name.as_str())
                .value(
                    format!("{} {}", one.state_word(), starts_word(one.starts))
                        .trim()
                        .to_owned(),
                )
                .with_menu()
        })
        .bar_when_needed()
        .first_focus()
        .grow()
}

/// What happens when one stops that the system needs.
pub(crate) fn question(app: &Services, asking: &Asking) -> Option<View> {
    let row = app.any(&asking.key)?;
    let unit = &row.key.unit;
    let act = act_word(asking.act);
    let ends = row.ends();
    let asks = match row.known.and_then(|known| known.without.as_deref()) {
        _ if ends => format!(
            "Without {unit}, your session ends, and everything that is open is lost. {act} it?"
        ),
        Some(without) => format!("Without {unit}, {without}. {act} it?"),
        None => format!("The system may need {unit}. {act} it?"),
    };
    let more = match row.starts {
        _ if ends => {
            "Save your work first. Afterwards you sign in again, or restart this computer."
        }
        Starts::WhenNeeded => {
            "It is back as soon as something needs it, or when you start it here."
        }
        _ => "It is back after the next restart, or when you start it here.",
    };
    let buttons = [
        button("ask.no", "Cancel").on_escape(),
        button("ask.yes", act).on_return(),
    ];
    Some(alert("ask", "warning", asks, more, buttons))
}
