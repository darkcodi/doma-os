//! The rows of buttons: `browser.uiCustomization.state` and the two lines for the other direction of the tabs, all in `prefs.js`. **A damaged
//! layout means a Firefox without a window,** so everything is checked before it goes in there.
//!
//! Firefox keeps one layout for tabs above the pages and one for tabs at the side, but not all of the one that isn't on:
//!
//! | | Tabs above | Tabs at the side |
//! | --- | --- | --- |
//! | `placements` of `TabsToolbar` | the row of the tabs | nothing |
//! | `placements` of `nav-bar` | [`Row::NavBar`] | [`Row::NavBarWithVerticalTabs`] |
//! | `horizontalTabstrip` | no line | the row of the tabs |
//! | `navBarWhenVerticalTabs` | [`Row::NavBarWithVerticalTabs`] | no line |
//!
//! So while the tabs are at the side, [`Row::NavBar`] is unknown. Firefox doesn't move anything itself if the switch changes while it is closed,
//! and then the rows have to go along.
//!
//! What Firefox does by itself is no choice: the numbers of the spaces, `vertical-spacer`, and a button for importing that it takes away again.

use crate::prefs::{Prefs, flag};
use crate::{Lines, Trouble, Wish, json};
use doma_firefox::list::VERTICAL_TABS;
use doma_firefox::{DOMA_KEYS_BUTTON, Key, Known, Part, Row, Settings, Value};
use serde_json::{Value as Json, json};
use std::collections::BTreeSet;

const STATE: &str = "browser.uiCustomization.state";
const TABS: &str = "browser.uiCustomization.horizontalTabstrip";
const NAV_BAR: &str = "browser.uiCustomization.navBarWhenVerticalTabs";
/// While this is true, Firefox takes [`IMPORT`] away as soon as somebody has bookmarks.
const OWN_IMPORT: &str = "browser.bookmarks.addedImportButton";
const IMPORT: &str = "import-button";
/// Without the last two, a new Firefox takes the button for the home page away and puts the one for the sidebar back.
const PROTON: &str = "browser.proton.toolbar.version";
const SIDEBAR_SHOWN: &str = "browser.toolbarbuttons.introduced.sidebar-button";
const SIDEBAR: &str = "sidebar.revamp";

const SPACE: &str = "customizableui-special-";
const SPACES: [&str; 3] = ["spring", "spacer", "separator"];
/// Firefox puts it into the row with the address field by itself, and it only counts while the tabs are at the side.
const SPACER: &str = "vertical-spacer";
/// Buttons that Firefox puts back unless it has shown them once.
const SHOWN: [&str; 5] = [
    "reset-pbm-toolbar-button",
    "ai-window-toggle",
    "smartwindow-group-tabs-button",
    "developer-button",
    "screenshot-button",
];
/// The form of the toolbars in Firefox 162.
const VERSION: i64 = 28;

const AT_THE_SIDE: &str = "vertical-tabs";
const ROWS: [(Row, &str); 6] = [
    (Row::NavBar, "nav-bar"),
    (Row::Tabs, "TabsToolbar"),
    (Row::Bookmarks, "PersonalToolbar"),
    (Row::MenuBar, "toolbar-menubar"),
    (Row::Overflow, "widget-overflow-fixed-list"),
    (Row::Extensions, "unified-extensions-area"),
];

pub fn read(prefs: &Prefs) -> Known {
    found(prefs).unwrap_or_else(|_| Known::unknown(Part::Toolbar))
}

fn is_vertical(prefs: &Prefs) -> bool {
    flag(prefs, VERTICAL_TABS) == Some(true)
}

/// `None`: Firefox was never open.
fn state(prefs: &Prefs) -> Result<Option<Json>, Trouble> {
    let Some(value) = prefs.get(STATE) else {
        return Ok(None);
    };
    let Value::Text(state) = value else {
        return Err(Trouble::UnknownForm);
    };
    let state = json::read(state.as_bytes())?;
    let areas = state["placements"].as_object();
    let has_form = areas.is_some_and(|areas| areas.values().all(|row| json::texts(row).is_some()))
        && state["currentVersion"]
            .as_i64()
            .is_some_and(|version| version > 0)
        && state
            .get("seen")
            .is_none_or(|seen| json::texts(seen).is_some());
    has_form.then_some(Some(state)).ok_or(Trouble::UnknownForm)
}

/// A row that is kept for the other direction.
fn kept(prefs: &Prefs, name: &str) -> Result<Option<Vec<String>>, Trouble> {
    let Some(value) = prefs.get(name) else {
        return Ok(None);
    };
    let Value::Text(row) = value else {
        return Err(Trouble::UnknownForm);
    };
    let row = json::any(row.as_bytes())?;
    json::texts(&row).map(Some).ok_or(Trouble::UnknownForm)
}

fn area(state: &Json, name: &str) -> Option<Vec<String>> {
    json::texts(&state["placements"][name])
}

/// `spring` for `customizableui-special-spring3`.
fn plain(button: &str) -> &str {
    let Some(space) = button.strip_prefix(SPACE) else {
        return button;
    };
    let space = space.trim_end_matches(|c: char| c.is_ascii_digit());
    let mut spaces = SPACES.into_iter();
    spaces.find(|one| *one == space).unwrap_or(button)
}

fn is_space(button: &str) -> bool {
    SPACES.contains(&plain(button))
}

/// A row without what nobody has chosen.
fn row(buttons: &[String]) -> Vec<String> {
    let buttons = buttons
        .iter()
        .filter(|one| ![SPACER, DOMA_KEYS_BUTTON].contains(&one.as_str()));
    buttons.map(|one| plain(one).into()).collect()
}

fn usual(row: Row) -> Vec<String> {
    row.usual().iter().map(|one| one.to_string()).collect()
}

/// What a click on **Vertical tabs** makes of the row with the address field: the buttons beside the tabs come behind it.
fn with_vertical_tabs(nav_bar: &[String], tabs: &[String]) -> Vec<String> {
    // A stranger can have made both of them very long.
    let there: BTreeSet<&String> = nav_bar.iter().collect();
    let stays = |one: &&String| {
        let goes = ["tabbrowser-tabs", "new-tab-button", "spring"];
        !goes.contains(&one.as_str()) && !one.ends_with("-browser-action") && !there.contains(one)
    };
    let moved = tabs.iter().filter(stays);
    nav_bar.iter().chain(moved).cloned().collect()
}

fn found(prefs: &Prefs) -> Result<Known, Trouble> {
    let state = state(prefs)?;
    let is_vertical = is_vertical(prefs);
    let mut settings = Settings::new();
    let mut unknown = BTreeSet::new();
    let mut say = |key: Row, buttons: Option<Vec<String>>| {
        if let Some(buttons) = buttons {
            settings.insert(Key::Toolbar(key), Value::List(row(&buttons)));
        }
    };
    let of = |name: &str| state.as_ref().and_then(|state| area(state, name));
    // What the switch alone makes of a Firefox that nobody has touched. It says no more than the switch.
    let made_of_usual = |tabs: Option<Vec<String>>| {
        let tabs = tabs.unwrap_or_else(|| usual(Row::Tabs));
        with_vertical_tabs(&usual(Row::NavBar), &tabs)
    };
    for (key, name) in ROWS {
        match key {
            Row::NavBar if is_vertical => {
                unknown.insert(Key::Toolbar(key));
                let made = made_of_usual(kept(prefs, TABS)?.map(|tabs| row(&tabs)));
                let buttons = of(name).filter(|buttons| row(buttons) != made);
                say(Row::NavBarWithVerticalTabs, buttons);
            }
            Row::Tabs if is_vertical => say(key, kept(prefs, TABS)?),
            Row::Bookmarks if flag(prefs, OWN_IMPORT) == Some(true) => {
                let buttons = of(name).map(|mut buttons| {
                    buttons.retain(|one| one != IMPORT);
                    buttons
                });
                say(key, buttons);
            }
            _ => say(key, of(name)),
        }
    }
    if !is_vertical && let Some(buttons) = kept(prefs, NAV_BAR)? {
        let or_usual = |key: Row, name: &str| of(name).map_or_else(|| usual(key), |one| row(&one));
        let nav_bar = or_usual(Row::NavBar, "nav-bar");
        let made = with_vertical_tabs(&nav_bar, &or_usual(Row::Tabs, "TabsToolbar"));
        // Somebody has only turned it on and off again, now or before they moved a button in another row.
        if ![made, made_of_usual(None)].contains(&row(&buttons)) {
            say(Row::NavBarWithVerticalTabs, Some(buttons));
        }
    }
    if let Some(state) = &state {
        let version = state["currentVersion"].as_i64().unwrap_or_default();
        settings.insert(Key::ToolbarVersion, Value::Number(version));
        let placed = placed(state);
        let mut seen = json::texts(&state["seen"]).unwrap_or_default();
        seen.retain(|one| !placed.contains(one) && !SHOWN.contains(&one.as_str()) && one != IMPORT);
        settings.insert(Key::ToolbarKnown, Value::List(seen));
    }
    let mut known = Known::of(settings);
    known.unknown.keys.extend(unknown);
    Ok(known)
}

/// Every button that is somewhere.
fn placed(state: &Json) -> BTreeSet<String> {
    let areas = state["placements"].as_object().into_iter().flatten();
    let buttons = areas.filter_map(|(_, buttons)| json::texts(buttons));
    buttons.flatten().filter(|one| !is_space(one)).collect()
}

/// Gives each space a number of its own, as Firefox does.
struct Numbers(u64);

impl Numbers {
    fn after(prefs: &Prefs, state: &Json) -> Numbers {
        let number = |button: &str| -> Option<u64> {
            let digits = |c: char| c.is_ascii_digit();
            let name = button.strip_prefix(SPACE)?.trim_end_matches(digits);
            button[SPACE.len() + name.len()..].parse().ok()
        };
        let areas = state["placements"].as_object().into_iter().flatten();
        let areas = areas.filter_map(|(_, buttons)| json::texts(buttons));
        let kept = [TABS, NAV_BAR].map(|name| kept(prefs, name).ok().flatten());
        let buttons = areas.chain(kept.into_iter().flatten()).flatten();
        let last = buttons.filter_map(|one| number(&one)).max();
        let count = state["newElementCount"].as_u64().unwrap_or_default();
        // Nobody has so many, and Firefox counts on from here.
        Numbers(last.unwrap_or_default().max(count).min(u32::MAX.into()))
    }

    fn give(&mut self, buttons: Vec<String>) -> Vec<String> {
        let numbered = buttons.into_iter().map(|one| {
            if !SPACES.contains(&one.as_str()) {
                return one;
            }
            self.0 += 1;
            format!("{SPACE}{one}{}", self.0)
        });
        numbered.collect()
    }
}

/// The new buttons, and between them what was there and is no choice: before the same button, or else behind the same one.
fn beside_the_old(old: &[String], mut new: Vec<String>) -> Vec<String> {
    for own in [DOMA_KEYS_BUTTON, SPACER] {
        let Some(at) = old.iter().position(|one| one == own) else {
            continue;
        };
        let place = |one: &String| {
            let mut buttons = new.iter().filter(|_| !is_space(one));
            buttons.position(|other| other == one)
        };
        let next = old[at + 1..].iter().find_map(place);
        let last = || old[..at].iter().rev().find_map(place).map(|at| at + 1);
        let at = next.or_else(last).unwrap_or(new.len());
        new.insert(at, own.into());
    }
    new
}

/// Also for a change of [`VERTICAL_TABS`], because the layout moves with it.
pub fn lines(prefs: &Prefs, wish: &Wish) -> Result<Lines, Trouble> {
    let plan = &wish.plan;
    let old = state(prefs)?;
    let was_vertical = is_vertical(prefs);
    let is_vertical = match plan.changes.get(&Key::preference(VERTICAL_TABS)) {
        Some(value) => *value == Some(Value::Flag(true)),
        None => was_vertical,
    };
    // Then each row has to be written, and otherwise only those that change.
    let is_new = old.is_none();
    let turns = is_new || was_vertical != is_vertical;
    let mut state = old.unwrap_or_else(|| {
        let version = match plan.whole.get(&Key::ToolbarVersion) {
            Some(Value::Number(version)) => *version,
            _ => VERSION,
        };
        json!({"placements": {}, "seen": [], "dirtyAreaCache": [], "currentVersion": version, "newElementCount": 0})
    });
    let before = placed(&state);
    let mut numbers = Numbers::after(prefs, &state);
    let own = |key: Row| match plan.whole.get(&Key::Toolbar(key)) {
        Some(Value::List(buttons)) => Some(buttons.clone()),
        _ => None,
    };
    let wanted = |key: Row| own(key).unwrap_or_else(|| usual(key));
    let changes = |key: Row| turns || plan.changes.contains_key(&Key::Toolbar(key));
    let nav_bar_beside_vertical_tabs = || {
        let is_usual = own(Row::NavBar).is_none() && own(Row::Tabs).is_none();
        own(Row::NavBarWithVerticalTabs).unwrap_or_else(|| match is_usual {
            true => usual(Row::NavBarWithVerticalTabs),
            false => with_vertical_tabs(&wanted(Row::NavBar), &wanted(Row::Tabs)),
        })
    };

    let mut rows: Vec<(&str, Vec<String>)> = Vec::new();
    for (key, name) in ROWS {
        let buttons = match key {
            Row::NavBar if is_vertical => {
                changes(Row::NavBarWithVerticalTabs).then(nav_bar_beside_vertical_tabs)
            }
            Row::Tabs if is_vertical => turns.then(Vec::new),
            _ if matches!(key, Row::NavBar | Row::Tabs) => changes(key).then(|| wanted(key)),
            // These don't move.
            _ => (is_new || plan.changes.contains_key(&Key::Toolbar(key))).then(|| wanted(key)),
        };
        rows.extend(buttons.map(|buttons| (name, buttons)));
    }
    if turns {
        let tabs = is_vertical.then(|| String::from("tabbrowser-tabs"));
        rows.push((AT_THE_SIDE, tabs.into_iter().collect()));
    }
    let mut lines = Lines::new();
    for (name, buttons) in rows {
        let buttons = beside_the_old(&area(&state, name).unwrap_or_default(), buttons);
        let buttons = numbers.give(buttons);
        json::inside(&mut state, "placements")?.insert(name.into(), buttons.into());
    }
    let mut keep = |numbers: &mut Numbers, name: &str, buttons: Option<Vec<String>>| {
        let row = buttons.map(|buttons| Json::from(numbers.give(buttons)).to_string());
        lines.insert(name.into(), row.map(Value::Text));
    };
    match is_vertical {
        true => {
            if changes(Row::Tabs) {
                keep(&mut numbers, TABS, Some(wanted(Row::Tabs)));
            }
            if turns {
                keep(&mut numbers, NAV_BAR, None);
            }
        }
        false => {
            // Firefox would put another space there.
            if turns {
                keep(&mut numbers, TABS, None);
            }
            if changes(Row::NavBarWithVerticalTabs) {
                keep(&mut numbers, NAV_BAR, own(Row::NavBarWithVerticalTabs));
            }
        }
    }

    // One that somebody has removed comes back unless Firefox has seen it.
    let after = placed(&state);
    let mut seen = json::texts(&state["seen"]).unwrap_or_default();
    let mut shown: Vec<String> = SHOWN.map(String::from).to_vec();
    if let Some(Value::List(known)) = plan.whole.get(&Key::ToolbarKnown) {
        shown.extend(known.iter().cloned());
    }
    let gone = before.difference(&after).filter(|one| *one != IMPORT);
    shown.extend(gone.cloned());
    for one in shown {
        if !seen.contains(&one) {
            seen.push(one);
        }
    }
    let rows = json::inside(&mut state, "placements")?;
    let all = rows.values().filter_map(json::texts).flatten();
    let all = all.filter(|one| !is_space(one)).count();
    if all != after.len() {
        // Firefox would take it out of one of the two rows, and that would look like a click.
        return Err(Trouble::NotTheSame);
    }
    state["seen"] = seen.into();
    state["newElementCount"] = numbers.0.into();
    lines.insert(STATE.into(), Some(Value::Text(state.to_string())));
    for (name, value) in [
        (PROTON, Value::Number(3)),
        (SIDEBAR_SHOWN, Value::Flag(true)),
    ] {
        if !prefs.contains_key(name) {
            lines.insert(name.into(), Some(value));
        }
    }
    // Tabs at the side are a part of it.
    if is_vertical && flag(prefs, SIDEBAR) == Some(false) {
        lines.insert(SIDEBAR.into(), None);
    }
    Ok(lines)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prefs;
    use doma_firefox::look::Plan;
    use doma_firefox::{Changes, apply, changes};

    /// As Firefox 162 writes it, with the button of Doma Keys and one that somebody has removed.
    fn firefox() -> Prefs {
        let state = json!({"placements": {
            "widget-overflow-fixed-list": [], "unified-extensions-area": [],
            "nav-bar": ["sidebar-button", "back-button", "forward-button", "stop-reload-button", "customizableui-special-spring1",
                "urlbar-container", "customizableui-special-spring2", "downloads-button", DOMA_KEYS_BUTTON, "fxa-toolbar-menu-button",
                "reset-pbm-toolbar-button", "unified-extensions-button", SPACER],
            "toolbar-menubar": ["menubar-items"],
            "TabsToolbar": ["tabbrowser-tabs", "new-tab-button", "customizableui-special-spring3", "alltabs-button",
                "smartwindow-group-tabs-button", "ai-window-toggle"],
            "vertical-tabs": [], "PersonalToolbar": [IMPORT, "personal-bookmarks"]},
          "seen": ["developer-button", "screenshot-button", DOMA_KEYS_BUTTON, "downloads-button", "old_one-browser-action"],
          "dirtyAreaCache": ["nav-bar"], "currentVersion": 28, "newElementCount": 3, "later": true});
        Prefs::from([
            (STATE.into(), Value::Text(state.to_string())),
            (OWN_IMPORT.into(), Value::Flag(true)),
            (SIDEBAR_SHOWN.into(), Value::Flag(true)),
        ])
    }

    fn buttons(text: &str) -> Value {
        Value::List(text.split_whitespace().map(String::from).collect())
    }

    const OWN: &str = "back-button forward-button home-button stop-reload-button spring urlbar-container ublock0_raymondhill_net-browser-action \
        downloads-button unified-extensions-button";
    const BESIDE: &str = "sidebar-button back-button alltabs-button forward-button spring urlbar-container unified-extensions-button";

    fn rows() -> Settings {
        Settings::from([
            (Key::Toolbar(Row::NavBar), buttons(OWN)),
            (
                Key::Toolbar(Row::Tabs),
                buttons("tabbrowser-tabs new-tab-button spacer alltabs-button"),
            ),
            (
                Key::Toolbar(Row::Bookmarks),
                buttons("bookmarks-menu-button personal-bookmarks"),
            ),
            (Key::Toolbar(Row::Overflow), buttons("screenshot-button")),
            (
                Key::Toolbar(Row::Extensions),
                buttons("one-browser-action other-browser-action"),
            ),
            (Key::Toolbar(Row::NavBarWithVerticalTabs), buttons(BESIDE)),
            (Key::ToolbarVersion, Value::Number(28)),
            (
                Key::ToolbarKnown,
                buttons("fxa-toolbar-menu-button sidebar-button"),
            ),
        ])
    }

    /// Goes from what is there to these settings, and says what is there then.
    fn go(prefs: &Prefs, to: &Settings) -> Prefs {
        let mut now = read(prefs).settings;
        if is_vertical(prefs) {
            now.insert(Key::preference(VERTICAL_TABS), Value::Flag(true));
        }
        let wanted: Changes = changes(&now, to);
        let mut whole = now;
        apply(&mut whole, &wanted);
        let plan = Plan {
            changes: wanted,
            whole,
            ..Plan::default()
        };
        let wish = Wish {
            plan,
            ..Wish::default()
        };
        let mut lines = lines(prefs, &wish).unwrap();
        lines.extend(prefs::lines(&wish));
        let mut new = prefs.clone();
        for (name, value) in lines {
            match value {
                Some(value) => _ = new.insert(name, value),
                None => _ = new.remove(&name),
            }
        }
        new
    }

    fn vertical(mut settings: Settings) -> Settings {
        settings.insert(Key::preference(VERTICAL_TABS), Value::Flag(true));
        settings
    }

    fn state_of(prefs: &Prefs) -> Json {
        state(prefs).unwrap().unwrap()
    }

    #[test]
    fn a_firefox_that_nobody_has_touched_says_nothing() {
        assert_eq!(read(&firefox()), Known::default());
        assert_eq!(read(&Prefs::new()), Known::default());
    }

    #[test]
    fn what_was_wished_is_what_is_read() {
        for start in [Prefs::new(), firefox()] {
            let new = go(&start, &rows());
            let mut wanted = rows();
            if !start.is_empty() {
                // This one has seen more.
                let seen = "fxa-toolbar-menu-button old_one-browser-action sidebar-button";
                wanted.insert(Key::ToolbarKnown, buttons(seen));
            }
            assert_eq!(read(&new).settings, wanted);
            assert_eq!(go(&new, &wanted), new, "it changes for ever");
            let back = go(&new, &Settings::new());
            assert_eq!(read(&back), Known::default());
        }
    }

    #[test]
    fn only_what_is_meant_changes() {
        let mut one = Settings::new();
        one.insert(Key::Toolbar(Row::NavBar), buttons(OWN));
        let new = go(&firefox(), &one);
        let state = state_of(&new);
        let nav_bar = area(&state, "nav-bar").unwrap();
        assert_eq!(
            nav_bar[7..],
            [
                "downloads-button",
                DOMA_KEYS_BUTTON,
                "unified-extensions-button",
                SPACER
            ]
        );
        assert_eq!(nav_bar[4], "customizableui-special-spring4");
        assert_eq!(state["later"], true);
        assert_eq!(state["dirtyAreaCache"], json!(["nav-bar"]));
        let old = state_of(&firefox());
        for name in ["TabsToolbar", "PersonalToolbar", AT_THE_SIDE] {
            assert_eq!(state["placements"][name], old["placements"][name], "{name}");
        }
        // Firefox would put it back.
        let seen = json::texts(&state["seen"]).unwrap();
        assert!(seen.contains(&"sidebar-button".into()) && seen.contains(&SHOWN[0].into()));
        assert_eq!(new[PROTON], Value::Number(3));
    }

    #[test]
    fn the_rows_go_along_with_the_tabs() {
        for start in [Prefs::new(), firefox()] {
            // Only the switch.
            let side = go(&start, &vertical(Settings::new()));
            let state = state_of(&side);
            assert_eq!(area(&state, AT_THE_SIDE).unwrap(), ["tabbrowser-tabs"]);
            assert_eq!(area(&state, "TabsToolbar").unwrap(), [""; 0]);
            assert!(side.contains_key(TABS) && !side.contains_key(NAV_BAR));
            let known = read(&side);
            assert_eq!(known.settings, Settings::new());
            assert!(known.unknown.has(&Key::Toolbar(Row::NavBar)));
            let back = go(&side, &Settings::new());
            assert_eq!(read(&back), Known::default());
            assert!(!back.contains_key(TABS) && !back.contains_key(NAV_BAR));
        }
        // With a layout for both.
        let above = go(&firefox(), &rows());
        let side = go(&above, &vertical(rows()));
        let mut wanted = read(&above).settings;
        wanted.remove(&Key::Toolbar(Row::NavBar));
        let known = read(&side).settings;
        for row in Row::ALL.map(Key::Toolbar) {
            assert_eq!(known.get(&row), wanted.get(&row), "{row}");
        }
        let again = read(&go(&side, &rows())).settings;
        for row in Row::ALL.map(Key::Toolbar) {
            assert_eq!(again.get(&row), rows().get(&row), "{row}");
        }
    }

    #[test]
    fn a_click_on_vertical_tabs_and_back_is_none() {
        let mut one = Settings::new();
        one.insert(Key::Toolbar(Row::NavBar), buttons(OWN));
        let mut prefs = go(&firefox(), &one);
        // As Firefox has written it, for this very layout.
        let row =
            format!("{OWN} {SPACER} alltabs-button smartwindow-group-tabs-button ai-window-toggle");
        let Value::List(row) = buttons(&row.replace("spring", "customizableui-special-spring4"))
        else {
            unreachable!()
        };
        prefs.insert(NAV_BAR.into(), Value::Text(Json::from(row).to_string()));
        assert_eq!(
            read(&prefs).settings.len(),
            3,
            "the row and what is beside it"
        );
        // The same rows, by the switch alone: the buttons beside the tabs come along.
        let side = go(&prefs, &vertical(read(&prefs).settings));
        let nav_bar = read(&side).settings[&Key::Toolbar(Row::NavBarWithVerticalTabs)].clone();
        let Value::List(nav_bar) = nav_bar else {
            unreachable!()
        };
        assert_eq!(
            nav_bar[nav_bar.len() - 3..],
            [
                "alltabs-button",
                "smartwindow-group-tabs-button",
                "ai-window-toggle"
            ]
        );
    }

    /// Your changes would show a row of buttons that nobody has moved, beside the switch.
    #[test]
    fn the_switch_alone_says_nothing_about_buttons() {
        // As Firefox 162 has written it after the click. The buttons beside the tabs come behind the last one.
        let mut side = firefox();
        let mut state = state_of(&side);
        let areas = &mut state["placements"];
        let tabs = areas["TabsToolbar"].take();
        let nav_bar = areas["nav-bar"].as_array_mut().unwrap();
        for button in &tabs.as_array().unwrap()[3..] {
            nav_bar.push(button.clone());
        }
        let nav_bar = areas["nav-bar"].clone();
        areas["TabsToolbar"] = json!([]);
        areas[AT_THE_SIDE] = json!(["tabbrowser-tabs"]);
        side.insert(STATE.into(), Value::Text(state.to_string()));
        side.insert(TABS.into(), Value::Text(tabs.to_string()));
        side.insert(VERTICAL_TABS.into(), Value::Flag(true));
        assert_eq!(read(&side).settings, Settings::new());
        // Without one of them, it is a choice.
        state["placements"]["nav-bar"].as_array_mut().unwrap().pop();
        side.insert(STATE.into(), Value::Text(state.to_string()));
        let row = Key::Toolbar(Row::NavBarWithVerticalTabs);
        assert!(read(&side).settings.contains_key(&row));
        // Back again, Firefox keeps that row. It still is none when somebody moves a button in another one later.
        let mut above = firefox();
        above.insert(NAV_BAR.into(), Value::Text(nav_bar.to_string()));
        assert_eq!(read(&above).settings, Settings::new());
        let own = Settings::from([(Key::Toolbar(Row::NavBar), buttons(OWN))]);
        let moved = read(&go(&above, &own)).settings;
        assert!(moved.contains_key(&Key::Toolbar(Row::NavBar)) && !moved.contains_key(&row));
    }

    #[test]
    fn a_button_is_only_in_one_row() {
        let mut twice = rows();
        twice.insert(Key::Toolbar(Row::Overflow), buttons("home-button"));
        let plan = Plan {
            changes: twice
                .iter()
                .map(|(key, value)| (key.clone(), Some(value.clone())))
                .collect(),
            whole: twice,
            ..Plan::default()
        };
        let wish = Wish {
            plan,
            ..Wish::default()
        };
        assert_eq!(lines(&firefox(), &wish), Err(Trouble::NotTheSame));
    }

    #[test]
    fn a_damaged_layout_is_unknown_and_stays() {
        let good = state_of(&firefox());
        let with = |name: &str, value: Json| {
            let mut state = good.clone();
            state[name] = value;
            state.to_string()
        };
        for state in [
            "{nonsense".into(),
            "{}".into(),
            "[]".into(),
            with("placements", json!({"nav-bar": "x"})),
            with("placements", json!({"nav-bar": [1]})),
            with("placements", Json::Null),
            with("currentVersion", Json::Null),
            with("currentVersion", 0.into()),
            with("seen", 3.into()),
        ] {
            let prefs = Prefs::from([(STATE.into(), Value::Text(state.clone()))]);
            assert_eq!(read(&prefs), Known::unknown(Part::Toolbar), "{state}");
            assert!(lines(&prefs, &Wish::default()).is_err(), "{state}");
        }
        let prefs = Prefs::from([(NAV_BAR.into(), Value::Text("[3]".into()))]);
        assert_eq!(read(&prefs), Known::unknown(Part::Toolbar));
        // Without a button that Firefox would put back, it is no row that somebody else can have.
        let short = with("placements", json!({"nav-bar": ["back-button"]}));
        let known = read(&Prefs::from([(STATE.into(), Value::Text(short))]));
        assert!(known.unknown.has(&Key::Toolbar(Row::NavBar)));
    }

    #[test]
    fn no_byte_makes_it_fall_over() {
        let state = state_of(&firefox()).to_string();
        for at in 0..state.len() {
            for byte in (1..128).step_by(5) {
                let mut changed = state.clone().into_bytes();
                changed[at] = byte;
                let changed = String::from_utf8(changed).unwrap();
                let prefs = Prefs::from([(STATE.into(), Value::Text(changed))]);
                let _ = read(&prefs);
                let _ = lines(&prefs, &Wish::default());
            }
        }
    }
}
