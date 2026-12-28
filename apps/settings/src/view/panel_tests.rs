//! Clicks and types through Control Panel itself: the categories, the icons, the search, and the window around a page.

use super::tests::Screen;
use crate::app::MAIN;
use crate::panel::{CATEGORIES, ITEMS, Opens};
use crate::service::Fault;
use crate::testing::Fake;
use crate::view::panel::ADDRESS;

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

    fn classic(&mut self) {
        self.click("settings.view.classic");
    }
}

#[test]
fn it_begins_with_categories_which_lead_to_tasks() {
    let mut screen = open("");
    assert_eq!(screen.app.windows()[0].title, "Control Panel");
    screen.picture("panel");
    for category in CATEGORIES {
        screen.click(&format!("settings.category.{}", category.key));
        assert_eq!(screen.app.windows()[0].title, category.name);
        screen.picture(&format!("panel-{}", category.key));
        screen.press("Alt+Left");
    }
    // The picture of a category leads there, too.
    screen.click("settings.category.time.icon");
    screen.click("settings.task.1");
    assert_eq!(screen.keys(), [MAIN, "time"]);
    assert!(screen.app.node("settings.sheet.1").selected);
    assert!(screen.app.node("settings.time.find").focused);
    screen.click("settings.sheet.close");
    // The next time, it begins with its first tab again.
    screen.click("settings.task.0");
    assert!(screen.app.node("settings.sheet.0").selected);
    screen.press("Alt+W");
    screen.press("Backspace");
    assert!(screen.app.has("settings.category.time"));
}

#[test]
fn every_icon_opens_a_window_of_its_own() {
    let mut screen = open("");
    screen.classic();
    screen.picture("classic");
    // High enough for all of them. In a new window, the last ones are below its edge.
    screen.app.resize(MAIN, 752.0, 700.0);
    for item in ITEMS {
        screen.app.activate_window(MAIN);
        screen.app.double_click(&item.id());
        screen.app.wait();
        match item.opens {
            Opens::Page(page) | Opens::Place(page, _) => {
                assert_eq!(screen.keys(), [MAIN, page], "{}", item.name);
                screen.picture(&format!("sheet-{}", item.key));
                screen.press("Escape");
            }
            Opens::App(app) | Opens::Tab(app, _) => {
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
    screen.classic();
    for view in ["details", "list", "small-icons", "large-icons"] {
        screen.click("settings.views");
        screen.click(&format!("settings.view.{view}"));
        screen.picture(&format!("classic-{view}"));
    }
    assert!(screen.app.node("settings.pages").focused);
    screen.press("G");
    assert!(screen.app.node("settings.page.git").selected);
    screen.press("Return");
    assert_eq!(screen.keys(), [MAIN, "git"]);
    screen.app.right_click("settings.sheet.close");
    screen.press("Escape");
    // As small as it gets.
    screen.app.resize(MAIN, 404.0, 200.0);
    screen.picture("classic-small");
    screen.click("settings.back");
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
fn what_was_open_comes_back_after_a_restart_and_only_the_view_after_closing() {
    let mut screen = open("");
    screen.classic();
    screen.go("git");
    screen.go("storage");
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
    assert!(screen.app.has("settings.page.git"), "still in Classic View");
    screen.click("settings.view.category");
    assert!(screen.app.has("settings.category.time"));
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
    assert!(screen.app.has("settings.category.time"));
}

#[test]
fn an_address_that_is_typed_leads_there() {
    let mut screen = open("");
    let go = |screen: &mut Screen, address: &str| {
        screen.app.activate_window(MAIN);
        screen.fill("settings.address", address);
        screen.press("Return");
    };
    go(&mut screen, "programs");
    assert_eq!(screen.value("settings.address"), "Control Panel/Programs");
    go(&mut screen, "Control Panel/wi-fi");
    go(&mut screen, "~/Projects");
    assert_eq!(screen.keys(), [MAIN, "wifi"]);
    assert_eq!(screen.opened(), ["explorer ~/Projects"]);
}

#[test]
fn an_app_that_doesnt_open_is_told_where_the_click_was() {
    let mut screen = open("");
    screen.classic();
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
