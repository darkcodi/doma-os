//! Clicks and keys through App Permissions and the properties of apps, with a permission service that exists only here.

use super::tests::Screen;
use crate::testing::Fake;
use doma_permissions::{App, Kind, Level, May};

const PAGE: &str = "doma:settings/permissions";
const LIST: &str = "settings.permissions.list";

fn open(address: &str) -> Screen {
    Screen::at(Fake::new(), address)
}

impl Screen {
    /// The names of the lines that are in sight.
    fn lines(&self, list: &str) -> Vec<String> {
        let ids = (0..40).map(|at| format!("{list}.{at}"));
        let there = ids.filter(|id| self.app.has(id));
        there.map(|id| self.name(&id)).collect()
    }
}

#[test]
fn every_kind_of_answer_shows_at_every_scale() {
    let mut screen = open(PAGE);
    assert_eq!(screen.app.active_window(), "permissions");
    assert!(screen.lines(LIST)[0].contains("ads.example.com, Blender"));
    screen.pictures("permissions-internet");
    for (at, kind) in [
        "folders",
        "programs",
        "home",
        "screen",
        "camera",
        "microphone",
        "clipboard",
    ]
    .into_iter()
    .enumerate()
    {
        screen.click(&format!("settings.permissions.what.{}", at + 1));
        if kind == "folders" {
            screen.click(&format!("{LIST}.2"));
        }
        screen.pictures(&format!("permissions-{kind}"));
    }
}

#[test]
fn only_apps_that_arent_isolated_leave_nothing_to_add() {
    let mut screen = open(PAGE);
    assert!(!screen.app.node("settings.permissions.add").disabled);
    for app in screen.answers.world().apps.values_mut() {
        *app = App {
            app: app.app.clone(),
            name: app.name.clone(),
            decided: true,
            everything: true,
            ..App::default()
        };
    }
    screen.answers.tell();
    screen.app.wait();
    assert!(screen.app.node("settings.permissions.add").disabled);
    screen.pictures("permissions-from-before");
    screen.click(&format!("{LIST}.0"));
    assert!(!screen.app.node("settings.permissions.change").disabled);
}

#[test]
fn the_camera_is_off_with_one_click() {
    let mut screen = open("doma:settings/permissions/camera");
    screen.click("settings.permissions.off");
    assert!(screen.answers.world().everywhere.camera_off);
    assert_eq!(
        screen.app.node("settings.permissions.off").checked,
        Some(true)
    );
}

#[test]
fn a_folder_is_typed_and_shows_who_can_reach_it() {
    let mut screen = open("doma:settings/permissions/folders");
    screen.fill("settings.permissions.search", "secret");
    screen.app.wait();
    let who = [
        "Secret, Blender",
        "Secret, KeePassXC",
        "Secret, Telegram",
        "Everything, Steam",
    ];
    assert_eq!(screen.lines(LIST), who);
    screen.picture("permissions-search");
    screen.fill("settings.permissions.search", "github");
    screen.app.wait();
    let note = screen.name("settings.permissions.note");
    assert!(
        note.ends_with("There is something under Internet."),
        "{note}"
    );
    screen.pictures("permissions-nothing");
    // Esc takes the words away first, and closes the window then.
    screen.press("Escape");
    assert!(screen.lines(LIST).len() > 5);
}

#[test]
fn a_line_is_added_and_changed_and_goes() {
    let mut screen = open(PAGE);
    screen.click("settings.permissions.add");
    assert!(screen.app.node("settings.permissions.ok").disabled);
    screen.choose("settings.permissions.app", "settings.permissions.app.1");
    screen.fill("settings.permissions.typed", "not an address");
    screen.click("settings.permissions.ok");
    screen.pictures("permissions-add");
    screen.fill("settings.permissions.typed", "*.gimp.org");
    screen.press("Return");
    assert_eq!(screen.app.active_window(), "permissions");
    assert_eq!(screen.answers.world().apps["gimp"].addresses.len(), 1);
    let at = screen.lines(LIST);
    let at = at
        .iter()
        .position(|line| line == "*.gimp.org, GIMP")
        .unwrap();
    screen.click(&format!("{LIST}.{at}"));
    screen.click("settings.permissions.change");
    screen.pictures("permissions-change");
    screen.click("settings.permissions.answer.1");
    screen.click("settings.permissions.ok");
    assert!(!screen.answers.world().apps["gimp"].addresses[0].allow);
    screen.click("settings.permissions.remove");
    assert!(screen.answers.world().apps["gimp"].addresses.is_empty());
}

#[test]
fn a_folder_is_chosen_for_an_app() {
    let mut screen = open("doma:settings/permissions/folders");
    screen.click("settings.permissions.add");
    screen.choose("settings.permissions.app", "settings.permissions.app.1");
    screen.pictures("permissions-add-folder");
    screen.click("settings.permissions.choose-folder");
    screen.click("settings.chooser.item.Documents");
    screen.pictures("permissions-choose-folder");
    screen.click("settings.chooser.choose");
    assert_eq!(screen.name("settings.permissions.place"), "~/Documents");
    screen.click("settings.permissions.ok");
    let gimp = screen.answers.world().apps["gimp"].clone();
    let rule = gimp.file_rule("~/Documents").unwrap();
    assert_eq!((rule.may, rule.is_folder), (May::Read, true));
}

#[test]
fn a_running_app_asks_for_a_new_start() {
    let mut screen = open(PAGE);
    let lines = screen.lines(LIST);
    let at = lines.iter().position(|line| line == "github.com, Blender");
    screen.click(&format!("{LIST}.{}", at.unwrap()));
    screen.click("settings.permissions.remove");
    assert_eq!(screen.app.active_window(), "permissions.restart");
    screen.pictures("permissions-restart");
    screen.click("settings.permissions.restart.now");
    assert_eq!(screen.answers.world().restarted, ["blender"]);
}

#[test]
fn a_double_click_opens_the_properties_of_the_app() {
    let mut screen = open(PAGE);
    screen.app.double_click(&format!("{LIST}.0"));
    screen.app.wait();
    assert_eq!(screen.app.active_window(), "app.of:blender");
    assert!(screen.app.node("settings.app.1").selected);
    screen.click("settings.app.cancel");
    assert_eq!(screen.app.windows().len(), 1);
}

#[test]
fn each_list_has_a_window_and_ok_decides_about_all_of_them() {
    let mut screen = open("doma:settings/app/blender?permissions");
    assert_eq!(screen.app.windows().len(), 1);
    assert!(screen.app.node("settings.app.apply").disabled);
    assert_eq!(
        screen.name("settings.app.open.internet.lines"),
        "4 addresses"
    );
    screen.pictures("app-permissions");
    screen.click("settings.app.open.internet");
    assert_eq!(screen.app.active_window(), "app.list:blender");
    screen.click("settings.app.list.2");
    screen.pictures("app-internet");
    screen.fill("settings.app.address", "a b");
    screen.click("settings.app.dont-allow");
    screen.pictures("app-internet-problem");
    screen.fill("settings.app.address", "example.com");
    screen.click("settings.app.dont-allow");
    // Closing it loses nothing and applies nothing.
    screen.click("settings.app.done");
    assert_eq!(screen.app.active_window(), "app.of:blender");
    assert_eq!(
        screen.name("settings.app.open.internet.lines"),
        "5 addresses"
    );
    assert!(screen.answers.world().changed.is_empty());
    assert!(!screen.app.node("settings.app.apply").disabled);
    screen.click("settings.app.open.folders");
    screen.click("settings.app.list.1");
    screen.pictures("app-folders");
    screen.click("settings.app.change");
    screen.pictures("app-change");
    for left in ["app.list:blender", "app.of:blender"] {
        screen.press("Escape");
        assert_eq!(screen.app.active_window(), left);
    }
    // Neither does Cancel.
    screen.press("Escape");
    assert!(screen.app.has_quit());
    assert!(screen.answers.world().changed.is_empty());

    let mut screen = open("doma:settings/app/kdenlive?programs");
    assert_eq!(screen.app.active_window(), "app.list:kdenlive");
    screen.click("settings.app.list.3");
    screen.pictures("app-programs");
    screen.click("settings.app.dont-allow");
    screen.click("settings.app.done");
    assert!(screen.answers.world().changed.is_empty());
    screen.click("settings.app.ok");
    let kdenlive = screen.answers.world().apps["kdenlive"].clone();
    let melt = kdenlive.programs.iter().find(|line| line.program == "melt");
    assert_eq!(melt.unwrap().answer, Some(Level::No));
    assert!(screen.app.has_quit());
}

#[test]
fn everything_is_allowed_and_forgotten_with_one_click() {
    let mut screen = open("doma:settings/app/gimp?permissions");
    screen.choose("settings.app.level.camera", "settings.app.level.camera.2");
    screen.click("settings.app.everything");
    assert!(!screen.app.node("settings.app.level.camera").disabled);
    assert_eq!(screen.value("settings.app.level.home"), "Yes");
    screen.pictures("app-everything");
    assert!(!screen.answers.world().apps["gimp"].everything);
    screen.click("settings.app.apply");
    let gimp = screen.answers.world().apps["gimp"].clone();
    assert!(!gimp.everything && gimp.decided);
    assert_eq!(gimp.levels, Kind::ALL.map(|kind| (kind, Level::Yes)).into());
    assert!(!gimp.files.is_empty());
    screen.click("settings.app.forget");
    screen.pictures("app-forgotten");
    screen.click("settings.app.ok");
    let gimp = screen.answers.world().apps["gimp"].clone();
    assert!(!gimp.everything && !gimp.decided && gimp.files.is_empty());
    assert_eq!(gimp.level(Kind::Camera), Level::No);
}

#[test]
fn an_app_from_before_says_what_happens_to_its_things() {
    let mut screen = open("doma:settings/app/gimp?permissions");
    let from_before = App {
        app: "gimp".into(),
        name: "GIMP".into(),
        decided: true,
        everything: true,
        ..App::default()
    };
    let apps = [("gimp".to_owned(), from_before)];
    screen.answers.world().apps.extend(apps);
    screen.answers.tell();
    screen.app.wait();
    let note = "settings.app.note";
    assert!(screen.name(note).contains("may do everything"));
    screen.click("settings.app.everything");
    let said = screen.name(note);
    assert!(said.contains("a home folder of its own"), "{said}");
    assert!(said.contains("kept in yours stays there"), "{said}");
    assert!(
        said.contains("won't bring those files or sign-ins back"),
        "{said}"
    );
    screen.pictures("app-from-before");
    // Nothing counts before Apply.
    assert!(screen.answers.world().apps["gimp"].everything);
    screen.click("settings.app.apply");
    let gimp = screen.answers.world().apps["gimp"].clone();
    assert!(!gimp.everything && !gimp.decided);
    assert_eq!(
        screen.name(note),
        "The next time it opens, Doma asks what it may do."
    );

    // Allowing the listed actions cannot switch it back to the owner's home.
    screen.answers.world().apps.get_mut("gimp").unwrap().decided = true;
    screen.answers.tell();
    screen.app.wait();
    screen.click("settings.app.everything");
    assert!(!screen.app.has(note));
    screen.click("settings.app.apply");
    let gimp = screen.answers.world().apps["gimp"].clone();
    assert!(!gimp.everything && gimp.decided);
}

#[test]
fn an_app_of_the_system_cant_be_isolated() {
    let mut screen = open("doma:settings/app/steam?internet");
    // Neither the answers nor the lists of it mean anything.
    assert_eq!(screen.app.windows().len(), 1);
    assert!(!screen.app.has("settings.app.open.internet"));
    assert_eq!(screen.value("settings.app.level.internet"), "Yes");
    assert!(screen.app.node("settings.app.level.internet").disabled);
    assert!(!screen.app.has("settings.app.everything"));
    let said = screen.name("settings.app.note");
    assert!(said.contains("a part of the system"), "{said}");
    screen.pictures("app-of-the-system");
}

#[test]
fn a_file_is_given_before_the_app_asks() {
    let mut screen = open("doma:settings/app/gimp?folders");
    screen.click("settings.app.add-file");
    screen.click("settings.chooser.item.shopping.txt");
    screen.press("Return");
    assert_eq!(screen.app.active_window(), "app.small:gimp");
    screen.click("settings.app.line.answer.1");
    screen.click("settings.app.line.ok");
    assert_eq!(
        screen.lines("settings.app.list"),
        ["Pictures", "shopping.txt"]
    );
    screen.click("settings.app.done");
    screen.click("settings.app.ok");
    let gimp = screen.answers.world().apps["gimp"].clone();
    assert_eq!(
        gimp.file_rule("~/shopping.txt").unwrap().may,
        May::ReadAndChange
    );
}

#[test]
fn return_adds_the_address_and_closes_nothing() {
    let mut screen = open("doma:settings/app/gimp?internet");
    screen.fill("settings.app.address", "https://www.gimp.org/news");
    screen.press("Return");
    assert_eq!(screen.lines("settings.app.list"), ["www.gimp.org"]);
    assert_eq!(screen.value("settings.app.address"), "");
    // Now it closes the list, and then it is OK.
    screen.press("Return");
    assert_eq!(screen.app.active_window(), "app.of:gimp");
    screen.press("Return");
    assert!(screen.app.has_quit());
    assert!(screen.answers.world().apps["gimp"].addresses[0].allow);
}

#[test]
fn two_apps_have_two_windows() {
    let mut screen = open("doma:settings/app/gimp");
    screen.app.call(&["doma:settings/app/blender?folders"]);
    screen.app.wait();
    // Those of a list are one more.
    assert_eq!(screen.app.windows().len(), 3);
    assert_eq!(screen.app.active_window(), "app.list:blender");
    screen.app.restart();
    screen.app.wait();
    assert_eq!(screen.app.windows().len(), 3);
}

#[test]
fn without_the_service_there_is_one_sentence() {
    let mut screen = open(PAGE);
    screen.answers.world().gone = true;
    screen.answers.tell();
    screen.app.wait();
    let note = screen.name("settings.permissions.note");
    assert!(note.contains("can't be read right now"));
    assert!(screen.app.node("settings.permissions.add").disabled);
    screen.pictures("permissions-gone");
}

/// The layout review looks at each of these, too.
#[test]
fn names_from_strangers_break_no_window() {
    use doma_permission_windows::fake::{address, app, folder, program};
    let long = "An app with a name\nthat never \u{202e}ends ".repeat(40);
    let site = format!("{}org", "very-long.".repeat(20));
    let path = format!("~/{}", "folder\u{7}/".repeat(60));
    let hostile = doma_permissions::App {
        addresses: vec![address(&site, true, Some(i64::MAX))],
        files: vec![folder(&path, May::ReadAndChange, None)],
        programs: vec![program(
            &"p".repeat(255),
            doma_permissions::From::App,
            Some(Level::Ask),
            Some(-1),
        )],
        ..app("download.stranger.0123456789ab", &long, "../../etc/passwd")
    };
    let mut screen = open(PAGE);
    let id = hostile.app.clone();
    screen.answers.world().apps = [(id.clone(), hostile)].into();
    screen.answers.world().running.insert(id.clone());
    screen.answers.tell();
    screen.app.wait();
    for kind in ["1", "2", "5", "0"] {
        screen.click(&format!("settings.permissions.what.{kind}"));
        screen.pictures(&format!("strange-{kind}"));
    }
    screen.click(&format!("{LIST}.0"));
    screen.click("settings.permissions.change");
    screen.pictures("strange-change");
    screen.press("Escape");
    screen.click("settings.permissions.remove");
    assert_eq!(screen.app.active_window(), "permissions.restart");
    screen.pictures("strange-restart");
    screen.press("Escape");
    screen.app.call(&[&format!("doma:settings/app/{id}")]);
    screen.app.wait();
    for tab in ["0", "1"] {
        screen.click(&format!("settings.app.{tab}"));
        screen.pictures(&format!("strange-app-{tab}"));
    }
    for (list, has_line) in [("internet", false), ("folders", true), ("programs", true)] {
        screen.click(&format!("settings.app.open.{list}"));
        screen.pictures(&format!("strange-app-{list}"));
        // The address is gone, and the other two have a line.
        assert_eq!(screen.app.has("settings.app.list.0"), has_line);
        screen.press("Escape");
    }
}
