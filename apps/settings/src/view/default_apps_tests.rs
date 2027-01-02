//! Clicks through Default Programs, and looks at the profile that comes out.

use super::tests::Screen;
use crate::pages::default_apps::fake::app;
use crate::testing::{Fake, PROFILE};
use std::collections::BTreeMap;

const PAGE: &str = "doma:settings/default-apps";
const FILES: &str = "doma:settings/default-apps/files";
const WEB: &str = "settings.default-apps.web";
const PICTURES: &str = "settings.default-apps.pictures";
const TEXT: &str = "settings.default-apps.text";
const CHANGE: &str = "settings.default-apps.change";
const LIST: &str = "settings.default-apps.files";

fn with(rest: &str) -> Fake {
    Fake::with(&format!("{PROFILE}\n{rest}"), &["desktop"])
}

fn chosen(screen: &Screen) -> BTreeMap<String, String> {
    screen.fake.world().profile.setup(None).unwrap().open_with
}

fn all(app: &str, kinds: &[&str]) -> BTreeMap<String, String> {
    let line = |kind: &&str| ((*kind).to_owned(), app.to_owned());
    kinds.iter().map(line).collect()
}

#[test]
fn it_shows_at_every_scale() {
    let mut screen = Screen::at(Fake::new(), PAGE);
    assert_eq!(screen.app.active_window(), "default-apps");
    screen.pictures("default-apps");
    screen.click("settings.sheet.1");
    screen.click(&format!("{LIST}.0"));
    screen.pictures("default-apps-files");
    screen.click(CHANGE);
    screen.pictures("default-apps-open-with");
}

#[test]
fn it_shows_who_gets_what_without_a_choice() {
    let screen = Screen::at(Fake::new(), PAGE);
    let of = |key: &str| screen.value(&format!("settings.default-apps.{key}"));
    // ChatGPT can open web addresses, too.
    assert_eq!(of("web"), "Firefox");
    assert_eq!(of("mail"), "Mail");
    assert_eq!(of("pictures"), "Picture Viewer");
    assert_eq!(of("text"), "Notepad");
    assert_eq!(of("music"), "None");
    assert_eq!(of("videos"), "None");
    assert_eq!(of("pdf"), "Firefox");
    assert!(chosen(&screen).is_empty());
}

#[test]
fn a_browser_gets_addresses_and_pages_together() {
    let mut screen = Screen::at(Fake::new(), PAGE);
    screen.choose(WEB, "settings.default-apps.web.0");
    let kinds = [
        "x-scheme-handler/http",
        "x-scheme-handler/https",
        "text/html",
        "application/xhtml+xml",
    ];
    assert_eq!(chosen(&screen), all("chromium", &kinds));
    assert_eq!(screen.value(WEB), "Chromium");
    // Real browsers are first, and then what can only open addresses.
    screen.app.click(WEB);
    let names = [0, 1, 2].map(|at| screen.name(&format!("{WEB}.{at}")));
    assert_eq!(names, ["Chromium", "Firefox", "ChatGPT"]);
}

/// GIMP says nothing about WebP, so that stays with Picture Viewer. It is still the choice for pictures.
#[test]
fn an_app_gets_only_what_it_can_open() {
    let mut screen = Screen::at(Fake::new(), PAGE);
    screen.choose(PICTURES, &format!("{PICTURES}.0"));
    assert_eq!(chosen(&screen), all("gimp", &["image/jpeg", "image/png"]));
    assert_eq!(screen.value(PICTURES), "GIMP");
}

#[test]
fn several_apps_and_one_that_is_gone_say_so() {
    let fake = with(
        "[open-with]\n\"text/html\" = \"chromium\"\n\"image/png\" = \"gimp\"\n\
         \"text/plain\" = \"kate\"\n\"text/markdown\" = \"kate\"\n\"text/x-log\" = \"kate\"",
    );
    let screen = Screen::at(fake, PAGE);
    assert_eq!(screen.value(WEB), "Several programs");
    assert_eq!(screen.value(PICTURES), "Several programs");
    assert_eq!(screen.value(TEXT), "kate, not installed");
}

#[test]
fn the_question_can_be_turned_off() {
    let mut screen = Screen::at(Fake::new(), "doma:settings/default-apps/ask");
    screen.click("settings.default-apps.ask");
    let profile = screen.fake.world().profile.setup(None).unwrap();
    assert!(!profile.security.default_apps);
}

#[test]
fn a_new_app_shows_while_the_window_is_open() {
    let mut screen = Screen::at(Fake::new(), PAGE);
    // Nobody waits for the kinds that only the other tab has.
    assert_eq!(screen.apps.asked().len(), 1);
    screen.apps.change(|installed, opens| {
        let player = app("vlc", "VLC", "app", &["audio/mpeg"]);
        installed.apps.push(player);
        opens.insert("audio/mpeg".into(), "vlc".into());
    });
    screen.app.wait_until("the new app", |app| {
        app.node("settings.default-apps.music").value.as_deref() == Some("VLC")
    });
}

#[test]
fn files_and_links_have_a_line_for_each_kind() {
    let fake = with("[open-with]\n\"application/x-odd\" = \"gone\"");
    let mut screen = Screen::at(fake, FILES);
    assert_eq!(screen.apps.asked().len(), 2);
    let names = [0, 1, 2, 3].map(|at| screen.name(&format!("{LIST}.{at}")));
    assert_eq!(
        names,
        [
            "Web addresses",
            "E-mail addresses",
            "Claude links",
            "Telegram links"
        ]
    );
    // Both kinds of web addresses are one line, and change together.
    screen.click(&format!("{LIST}.0"));
    screen.click(CHANGE);
    assert_eq!(screen.app.active_window(), "default-apps.open-with");
    assert!(!screen.app.has("open-with.app."), "nothing to take back");
    // An app that doesn't know addresses can't open any.
    assert!(!screen.app.has("open-with.app.gimp"));
    screen.click("open-with.app.chromium");
    screen.click("open-with.ok");
    let http = ["x-scheme-handler/http", "x-scheme-handler/https"];
    let mut expected = all("chromium", &http);
    expected.insert("application/x-odd".into(), "gone".into());
    assert_eq!(chosen(&screen), expected);

    // And back.
    screen.app.double_click(&format!("{LIST}.0"));
    screen.click("open-with.app.");
    screen.click("open-with.ok");
    assert_eq!(chosen(&screen), all("gone", &["application/x-odd"]));
}

#[test]
fn a_file_can_open_with_any_app_that_takes_files() {
    let mut screen = Screen::at(Fake::new(), FILES);
    screen.click(&format!("{LIST}.0"));
    screen.app.type_text("PNG");
    screen.app.wait();
    screen.click(CHANGE);
    screen.click("open-with.app.gimp");
    screen.click("open-with.ok");
    assert_eq!(chosen(&screen), all("gimp", &["image/png"]));
    screen.click(CHANGE);
    assert!(screen.app.has("open-with.app.notepad"));
    assert!(!screen.app.has("open-with.app.claude"));
    screen.click("open-with.cancel");
    screen.click(CHANGE);
    screen.click("open-with.software");
    assert_eq!(screen.opened(), ["software "]);
}

/// A desktop file is the text of a stranger, and the profile may name a kind that nobody has.
#[test]
fn odd_kinds_and_names_do_no_harm() {
    let screen = Screen::at(Fake::new(), FILES);
    screen.apps.change(|installed, _| {
        let odd = [
            "x-scheme-handler/a b",
            "../x/y",
            "image/PNG",
            "x-content/audio-cdda",
            "image/x-old",
        ];
        installed.apps = vec![app("odd", "Odd", "app", &odd)];
        installed.aliases = ["image/x-old".to_owned()].into();
    });
    let mut screen = screen;
    screen
        .app
        .wait_until("an empty list", |app| !app.has(&format!("{LIST}.0")));
}
