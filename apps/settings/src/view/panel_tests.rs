//! Clicks and types through Control Panel itself: the groups of icons, the search, and the window around a page.

use super::tests::Screen;
use crate::app::MAIN;
use crate::panel::{GROUPS, ITEMS, Opens};
use crate::service::Fault;
use crate::testing::Fake;
use crate::view::panel::{ADDRESS, LIST};

fn open(address: &str) -> Screen {
    let mut screen = Screen::at(Fake::new(), address);
    screen.app.wait();
    screen
}

impl Screen {
    fn keys(&self) -> Vec<String> {
        let windows = self.app.windows();
        windows.iter().map(|window| window.key.clone()).collect()
    }
}

#[test]
fn classic_view_opens_with_all_six_groups() {
    let mut screen = open("");
    assert_eq!(screen.app.windows()[0].title, "Control Panel");
    screen.picture("panel");
    assert!(!screen.app.has("settings.view.category"));
    for (at, (name, _)) in GROUPS.iter().enumerate() {
        assert_eq!(screen.name(&format!("settings.pages.group.{at}")), *name);
    }
    screen.click("settings.page.time");
    assert_eq!(screen.keys(), [MAIN]);
    screen.press("Return");
    assert_eq!(screen.keys(), [MAIN, "time"]);
    screen.click("settings.sheet.1");
    screen.click("settings.sheet.close");
    screen.press("Return");
    assert!(screen.app.node("settings.sheet.0").selected);
}

#[test]
fn each_group_has_one_row_and_all_of_them_show() {
    let mut screen = open("");
    for scale in [1.0, 1.25, 1.5, 1.75, 2.0] {
        screen.app.set_scale(scale);
        let list = screen.app.node(LIST).bounds;
        for (name, keys) in GROUPS {
            let item = |key: &&str| ITEMS.iter().find(|item| item.key == *key).unwrap();
            let places = keys
                .iter()
                .map(|key| screen.app.node(&item(key).id()).bounds);
            let places: Vec<_> = places.collect();
            let row = places[0].y;
            assert!(places.iter().all(|at| at.y == row), "{name} at {scale}");
            let end = places
                .iter()
                .map(|at| at.y + at.height)
                .max_by(f64::total_cmp);
            assert!(end <= Some(list.y + list.height), "{name} at {scale}");
        }
    }
}

#[test]
fn every_icon_opens_a_window_of_its_own() {
    let mut screen = open("");
    for item in ITEMS {
        screen.app.activate_window(MAIN);
        // The last group is below the lower edge of the window.
        let is_low = GROUPS[GROUPS.len() - 1].1.contains(&item.key);
        let way = if is_low { 10_000.0 } else { -10_000.0 };
        screen.app.scroll(LIST, way);
        screen.app.double_click(&item.id());
        screen.app.wait();
        match item.opens {
            Opens::Page(page) | Opens::Place(page, _) => {
                assert_eq!(screen.keys(), [MAIN, page], "{}", item.name);
                screen.picture(&format!("sheet-{}", item.key));
                screen.press("Escape");
            }
            Opens::AppAt(app, address) => {
                assert_eq!(*screen.opened().last().unwrap(), format!("{app} {address}"));
            }
            Opens::App(app) => {
                assert_eq!(*screen.opened().last().unwrap(), format!("{app} "));
            }
        }
        assert_eq!(screen.keys(), [MAIN], "{}", item.name);
    }
    screen.press("Alt+W");
    assert!(screen.app.has_quit());
}

#[test]
fn the_icons_show_in_four_ways_and_with_the_keyboard() {
    let mut screen = open("");
    screen.click("settings.page.git");
    for view in ["details", "list", "small-icons", "large-icons"] {
        screen.click("settings.views");
        screen.click(&format!("settings.view.{view}"));
        screen.picture(&format!("classic-{view}"));
        assert!(screen.app.node("settings.page.git").selected, "{view}");
    }
    assert!(screen.app.node("settings.pages").focused);
    screen.press("Home");
    screen.press("G");
    assert!(screen.app.node("settings.page.git").selected);
    screen.press("Return");
    assert_eq!(screen.keys(), [MAIN, "git"]);
    screen.app.right_click("settings.sheet.close");
    screen.press("Escape");
    // As small as it gets.
    screen.app.resize(MAIN, 404.0, 200.0);
    screen.picture("classic-small");
    screen.press("Alt+F");
    screen.picture("search-small");
}

#[test]
fn an_address_opens_only_its_page() {
    let mut screen = open("doma:settings/time/zone");
    assert_eq!(screen.keys(), ["time"]);
    assert!(screen.app.node("settings.sheet.1").selected);
    assert!(!screen.app.has("settings.time.automatic"));
    screen.click("settings.sheet.0");
    assert!(screen.app.has("settings.time.automatic"));
    // It is still there in another version of Doma.
    screen.app.restart();
    screen.app.wait();
    assert_eq!(screen.keys(), ["time"]);
    screen.app.close("time");
    assert!(screen.app.has_quit());
}

#[test]
fn profile_preferences_choose_the_view_without_changing_the_selection() {
    use serde_json::json;

    let mut screen = open("");
    screen.click("settings.page.git");
    screen.click("settings.views");
    screen.click("settings.view.details");
    assert_eq!(
        screen.app.preferences(),
        json!({"shape": "details", "show-each-battery": true})
    );
    let mut saved = screen.app.saved();
    let window = &mut saved["app"]["window"];
    assert!(window.get("shape").is_none());
    assert_eq!(window["selected"], "git");
    window["shape"] = json!("large");
    screen.app.restart_with(saved);
    screen.app.wait();
    assert!(!screen.app.has("settings.pages.group.0"));
    assert!(screen.app.node("settings.page.git").selected);
    screen.app.set_preferences(json!({"shape": "list"}));
    screen.click("settings.views");
    assert_eq!(screen.app.node("settings.view.list").checked, Some(true));
    screen.press("Escape");
    screen.app.set_preferences(json!({}));
    assert!(screen.app.has("settings.pages.group.0"));
    assert!(screen.app.node("settings.page.git").selected);
}

#[test]
fn what_was_open_comes_back_after_a_restart_and_only_the_view_after_closing() {
    let mut screen = open("");
    screen.go("git");
    screen.go("storage");
    screen.app.activate_window(MAIN);
    screen.click("settings.views");
    screen.click("settings.view.details");
    screen.app.restart();
    screen.app.wait();
    assert_eq!(screen.keys(), [MAIN, "git", "storage"]);
    for window in ["git", "storage", MAIN] {
        screen.app.close(window);
        screen.app.wait();
    }
    assert!(screen.app.has_quit());
    screen.app.restart();
    screen.app.wait();
    assert_eq!(screen.keys(), [MAIN]);
    assert!(screen.app.has("settings.page.git"));
    assert!(!screen.app.has("settings.pages.group.0"));
    screen.click("settings.views");
    assert_eq!(screen.app.node("settings.view.details").checked, Some(true));
}

#[test]
fn a_search_finds_places_and_opens_them() {
    let mut screen = open("");
    screen.press("Alt+F");
    assert!(screen.app.node("settings.search.words").focused);
    screen.app.type_text("time zone");
    screen.app.wait();
    screen.picture("found");
    assert!(screen.app.node("settings.found.0").selected);
    screen.press("Return");
    assert_eq!(screen.keys(), [MAIN, "time"]);
    assert!(screen.app.has("settings.time.zones"));
    screen.press("Escape");
    screen.app.activate_window(MAIN);
    // The words of people who don't know what a window is called.
    for (words, name) in [
        ("screensaver", "Display Properties"),
        ("slideshow", "Display Properties"),
        ("close lid", "Power Options"),
        ("charging", "Power Options"),
        ("low battery", "Power Options"),
        ("battery saver", "Power Options"),
        ("turn off screen", "Power Options"),
    ] {
        screen.fill("settings.search.words", words);
        assert!(screen.name("settings.found.0").contains(name), "{words}");
    }
    screen.fill("settings.search.words", "nothing of this kind");
    screen.picture("found-nothing");
    screen.click("settings.search.close");
    assert!(screen.app.has("settings.page.time"));
}

#[test]
fn an_address_that_is_typed_leads_there() {
    let mut screen = open("");
    let go = |screen: &mut Screen, address: &str| {
        screen.app.activate_window(MAIN);
        screen.fill("settings.address", address);
        screen.press("Return");
    };
    go(&mut screen, "options");
    screen.click("settings.found.1");
    go(&mut screen, "programs");
    assert_eq!(screen.value("settings.search.words"), "programs");
    assert!(screen.app.node("settings.found.0").selected);
    screen.press("Alt+Left");
    assert!(screen.app.has("settings.page.display"));
    go(&mut screen, "Control Panel/wi-fi");
    go(&mut screen, "~/Projects");
    assert_eq!(screen.keys(), [MAIN, "wifi"]);
    assert_eq!(screen.opened(), ["explorer ~/Projects"]);
}

#[test]
fn an_app_that_doesnt_open_is_told_where_the_click_was() {
    let mut screen = open("");
    screen
        .fake
        .fail("open", Fault::new("Doma Update isn't part of this build."));
    screen.app.double_click("settings.item.updates");
    screen.app.wait();
    assert_eq!(
        screen.app.node("settings.trouble").name,
        "Doma Update isn't part of this build."
    );
    screen.picture("classic-trouble");
}

#[test]
fn the_address_knows_the_pages() {
    let mut screen = open("");
    screen.press("F4");
    screen.press("Ctrl+A");
    screen.app.type_text("blue");
    let list = |screen: &Screen| -> Vec<String> {
        let items = screen.app.open_menu().into_iter();
        items.map(|item| item.text).collect()
    };
    let fits = list(&screen);
    assert_eq!(fits, ["Bluetooth"]);
    screen.press("Tab");
    assert_eq!(screen.app.node(ADDRESS).value.as_deref(), Some("Bluetooth"));
    screen.press("Return");
    assert_eq!(screen.keys(), [MAIN, "bluetooth"]);
}
