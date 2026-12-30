//! Clicks through Starts by Itself, with a list that exists only here.

use super::tests::Screen;
use crate::testing::Fake;

const PAGE: &str = "doma:settings/starts";
const AWAY: &str = "settings.starts.away";
const ALLOWED: &str = "settings.starts.allowed";

#[test]
fn it_shows_at_every_scale() {
    let mut screen = Screen::at(Fake::new(), PAGE);
    assert_eq!(screen.app.active_window(), "starts");
    screen.click(&format!("{AWAY}.0"));
    screen.pictures("starts");
    screen.click("settings.sheet.1");
    screen.pictures("starts-allowed");
    screen.starts.list().away.clear();
    let mut screen = Screen::at(Fake::new(), PAGE);
    screen.starts.list().trouble = true;
    screen.pictures("starts-other");
}

#[test]
fn a_click_allows_and_another_one_takes_it_back() {
    let mut screen = Screen::at(Fake::new(), PAGE);
    assert!(screen.app.node("settings.starts.allow").disabled);
    screen.click(&format!("{AWAY}.0"));
    assert!(
        screen
            .name("settings.starts.path")
            .ends_with("/nix-update.service")
    );
    screen.click("settings.starts.allow");
    assert_eq!(screen.starts.list().away.len(), 1);
    assert_eq!(screen.name(&format!("{AWAY}.0")), "~/.bashrc");

    screen.click("settings.sheet.1");
    screen.click(&format!("{ALLOWED}.2"));
    screen.click("settings.starts.put-away");
    let list = screen.starts.list();
    assert_eq!((list.away.len(), list.allowed.len()), (2, 2));
}

#[test]
fn turning_it_off_goes_into_the_profile() {
    let mut screen = Screen::at(Fake::new(), PAGE);
    screen.click("settings.starts.on");
    let profile = screen.fake.world().profile.setup(None).unwrap();
    assert!(!profile.security.nothing_by_itself);
}

#[test]
fn the_file_shows_in_explorer() {
    let mut screen = Screen::at(Fake::new(), PAGE);
    screen.click(&format!("{AWAY}.0"));
    screen.click("settings.starts.show");
    let file = "doma:explorer/show/~/.local/state/doma/put-away/1-nix-update.service";
    let opened = ("open", format!("explorer {file}"));
    assert!(screen.fake.world().calls.contains(&opened));
}
