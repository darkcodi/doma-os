//! Clicks and types through the window, with a profile service that is a fake.
//!
//! With `DOMA_PICTURES=<folder>`, every state that is worth a look is written there as a picture.

use crate::app::{APP, Settings};
use crate::desk::Desk;
use crate::folders::Folders;
use crate::gallery;
use crate::page::{AnyPage, Cx, Page};
use crate::pages::of_the_profile;
use crate::service::{Fault, News};
use crate::testing::{Fake, NOW, PROFILE};
use crate::words::Clock;
use doma_bus::types::{Asking, Cleared, Repository, Uncommitted};
use doma_look::LookPlace;
use doma_profile::{Activation, Difference};
use doma_screens::protocol::Node;
use doma_toolkit::{Harness, View, ViewCx, column, text};
use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use tempfile::TempDir;

/// Stands in for a page of somebody else, so that the list is as long as the real one.
struct Other(&'static str);

impl Page for Other {
    type Msg = ();
    fn key(&self) -> &'static str {
        self.0
    }
    fn show(&mut self, _: &Desk, _: &mut Cx<()>) {}
    fn message(&mut self, _: (), _: &Desk, _: &mut Cx<()>) {}
    fn view(&self, _: &Desk, _: &ViewCx) -> View {
        column([text(self.0)])
    }
}

struct Screen {
    app: Harness<Settings>,
    fake: Fake,
    home: TempDir,
}

impl Screen {
    fn new(fake: Fake) -> Screen {
        Screen::at(fake, "")
    }

    /// Opens Settings at a page, and waits until everything has been answered.
    fn at(fake: Fake, page: &str) -> Screen {
        let home = home();
        // Doma's own pictures come from the look. The profile starts without any.
        let folders = Folders {
            home: home.path().into(),
            profile: fake.world().profile.root().into(),
            cache: home.path().join(".cache/doma/wallpapers"),
        };
        let (service, address) = (fake.clone(), page.to_owned());
        let mut app = Harness::new(APP, move |mut start, cx| {
            if !address.is_empty() && start.saved.is_none() {
                start.args = vec![address.clone()];
            }
            let gallery = Arc::new(gallery::Look(LookPlace::built_in()));
            let mut pages: Vec<Box<dyn AnyPage>> = vec![
                Box::new(Other("wifi")),
                Box::new(Other("bluetooth")),
                Box::new(Other("displays")),
            ];
            pages.extend(of_the_profile(&folders, gallery));
            Settings::new(
                Arc::new(service.clone()),
                Clock::fixed(NOW),
                pages,
                start,
                cx,
            )
        });
        if !page.is_empty() {
            app.wait();
        }
        Screen { app, fake, home }
    }

    fn click(&mut self, id: &str) {
        self.app.click(id);
        self.app.wait();
    }

    /// Chooses a line in a drop-down.
    fn choose(&mut self, id: &str, line: &str) {
        self.app.click(id);
        self.app.click(line);
        self.app.wait();
    }

    fn press(&mut self, keys: &str) {
        self.app.press(keys);
        self.app.wait();
    }

    /// Replaces what is in a field.
    fn fill(&mut self, id: &str, text: &str) {
        self.app.click(id);
        self.app.press("Ctrl+A");
        self.app.type_text(text);
        self.app.settle();
    }

    fn name(&self, id: &str) -> String {
        self.app.node(id).name
    }

    fn value(&self, id: &str) -> String {
        self.app.node(id).value.unwrap_or_default()
    }

    fn profile(&self) -> String {
        self.fake.file("doma.toml")
    }

    /// Checks that nothing was forgotten to be drawn, and keeps a picture if somebody wants to look.
    fn picture(&mut self, name: &str) {
        let window = self.app.active_window().to_owned();
        let (_, largest) = self.app.repaint(&window);
        assert!(largest <= 2, "{name} is out of date by {largest}");
        if let Some(folder) = std::env::var_os("DOMA_PICTURES") {
            let path = PathBuf::from(folder).join(format!("{name}.png"));
            self.app.save_picture(path).unwrap();
        }
    }
}

/// The home folder of the mock, as far as Settings looks into it.
fn home() -> TempDir {
    let home = tempfile::tempdir().unwrap();
    let write = |path: &str, bytes: usize| {
        let path = home.path().join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, vec![7; bytes]).unwrap();
    };
    write("Documents/plan.txt", 90_000);
    write("Projects/film/script.txt", 40_000);
    write("Builds/app", 1_900_000);
    write("Renders/frame.png", 2_400_000);
    write("Scratch/idea.txt", 154_000);
    write("shopping.txt", 900);
    write("Pictures/family.jpg", 10);
    write(".ssh/id_studio.pub", 10);
    fs::write(
        home.path().join(".ssh/id_studio"),
        "-----BEGIN OPENSSH PRIVATE KEY-----\n",
    )
    .unwrap();
    home
}

/// The profile without the pictures that the fake puts into it.
fn fake() -> Fake {
    bare(Fake::new())
}

fn bare(fake: Fake) -> Fake {
    let assets = fake.world().profile.root().join("assets");
    for name in ["harbor", "meadow", "dunes"] {
        fs::remove_file(assets.join(format!("{name}.jpg"))).unwrap();
    }
    // Something that can be decoded, and looks like the mock.
    use crate::pages::appearance::Gallery;
    let look = gallery::Look(LookPlace::built_in());
    let small = look.small("default", 1280, 800).unwrap();
    let pixels = small.pixels.iter().flat_map(|[r, g, b, _]| [*r, *g, *b]);
    image::RgbImage::from_raw(1280, 800, pixels.collect())
        .unwrap()
        .save(assets.join("default.jpg"))
        .unwrap();
    fake
}

const PAGES: [&str; 9] = [
    "wifi",
    "bluetooth",
    "displays",
    "appearance",
    "shortcuts",
    "services",
    "storage",
    "computers",
    "git",
];

#[test]
fn every_page_opens_with_a_click_and_with_the_keyboard() {
    let mut screen = Screen::new(fake());
    for page in PAGES {
        screen.click(&format!("settings.page.{page}"));
        assert!(screen.app.node(&format!("settings.page.{page}")).selected);
        screen.picture(page);
    }
    screen.press("Up");
    assert!(screen.app.node("settings.page.computers").selected);
    screen.press("Home");
    assert!(screen.app.node("settings.page.wifi").selected);
    screen.press("S");
    screen.press("Alt+W");
    assert!(screen.app.has_quit());
}

#[test]
fn what_isnt_committed_is_a_click_away() {
    let fake = fake();
    let change = |id: &str| Uncommitted {
        id: id.into(),
        difference: Difference {
            key: id.into(),
            text: "Wallpaper: harbor.jpg".into(),
            activation: Activation::Live,
            sensitive: false,
            computers: Vec::new(),
        },
        files: Vec::new(),
        when: None,
    };
    let mut screen = Screen::at(fake, "doma:settings/displays");
    assert_eq!(screen.name("settings.committed"), "Everything is committed");
    screen.fake.world().status.uncommitted = vec![change("1"), change("2")];
    screen.fake.tell(News::Status);
    screen.app.wait();
    assert_eq!(
        screen.name("settings.changes"),
        "2 changes are not committed"
    );
    screen.picture("two-changes");
    screen.click("settings.changes");
    assert_eq!(screen.fake.sent("open"), ["changes "]);
}

#[test]
fn nothing_waits_for_the_profile() {
    let fake = fake();
    fake.hold("setup");
    fake.hold("status");
    let mut screen = Screen::new(fake);
    for page in &PAGES[3..] {
        screen.app.click(&format!("settings.page.{page}"));
        screen.picture(&format!("waiting-{page}"));
        assert!(!screen.app.has("settings.trouble"));
    }
    screen.fake.release("setup");
    screen.fake.release("status");
    screen.app.wait();
    assert_eq!(
        screen.value("settings.git.private"),
        "git@codeberg.org:studio/doma-profile.git"
    );
}

#[test]
fn without_the_profile_service_it_says_so_and_tries_again() {
    let fake = fake();
    fake.vanish();
    let mut screen = Screen::at(fake, "doma:settings/services");
    assert!(screen.name("settings.trouble").contains("can't be reached"));
    assert!(screen.app.node("settings.service.printing").disabled);
    screen.picture("gone");
    screen.fake.world_is_back();
    screen.click("settings.try-again");
    assert!(!screen.app.has("settings.trouble"));
    assert_eq!(
        screen.app.node("settings.service.printing").checked,
        Some(true)
    );
}

#[test]
fn a_wallpaper_changes_with_a_click() {
    let mut screen = Screen::at(fake(), "doma:settings/appearance");
    assert_eq!(
        screen.app.node("settings.wallpaper.default").checked,
        Some(true)
    );
    screen.click("settings.wallpaper.harbor");
    assert_eq!(
        screen.app.node("settings.wallpaper.harbor").checked,
        Some(true)
    );
    assert_eq!(
        screen.app.node("settings.wallpaper.default").checked,
        Some(false)
    );
    assert!(
        screen
            .profile()
            .contains(r#"wallpaper = { file = "assets/harbor.jpg", fit = "fill" }"#)
    );
    screen.choose("settings.wallpaper.fit", "settings.wallpaper.fit.tile");
    assert_eq!(screen.value("settings.wallpaper.fit"), "Repeat");
    assert!(screen.profile().contains(r#"fit = "tile""#));
    screen.picture("harbor");
}

#[test]
fn only_on_this_computer_says_so_and_can_be_taken_back() {
    let mut screen = Screen::at(fake(), "doma:settings/appearance");
    assert!(!screen.app.has("settings.same-as-others"));
    screen.choose("settings.scope.wall", "settings.scope.here");
    assert_eq!(screen.value("settings.scope.wall"), "Only on this computer");
    screen.click("settings.wallpaper.meadow");
    screen.picture("only-here");
    let own = screen.fake.file("hosts/desktop/doma.toml");
    assert!(own.contains("meadow.jpg"), "{own}");
    assert!(screen.profile().contains("default.jpg"));
    screen.click("settings.same-as-others");
    assert_eq!(screen.value("settings.scope.wall"), "For all my computers");
    assert_eq!(
        screen.app.node("settings.wallpaper.default").checked,
        Some(true)
    );
}

#[test]
fn with_one_computer_nothing_asks_where_a_setting_belongs() {
    let one = bare(Fake::with(PROFILE, &["desktop"]));
    let mut screen = Screen::at(one, "doma:settings/appearance");
    assert!(!screen.app.has("settings.scope.wall"));
    screen.click("settings.page.computers");
    assert!(!screen.app.has("settings.computer.auto-get"));
    screen.picture("one-computer");
}

#[test]
fn a_picture_of_ones_own() {
    let mut screen = Screen::at(fake(), "doma:settings/appearance");
    let pictures = screen.home.path().join("Pictures");
    let sea = image::RgbImage::from_pixel(320, 200, image::Rgb([60, 110, 140]));
    sea.save(pictures.join("family.jpg")).unwrap();
    fs::write(pictures.join("notes.png"), "Not a picture at all").unwrap();
    screen.click("settings.wallpaper.choose");
    screen.click("settings.chooser.item.notes.png");
    screen.press("Return");
    assert!(
        screen
            .name("settings.wallpaper.problem")
            .starts_with("“notes.png” isn't a picture")
    );
    screen.picture("no-picture");
    screen.click("settings.wallpaper.choose");
    assert_eq!(screen.app.active_window(), "appearance.chooser");
    assert!(screen.app.node("settings.chooser.choose").disabled);
    screen.click("settings.chooser.item.family.jpg");
    screen.picture("choose-a-picture");
    screen.press("Return");
    assert_eq!(screen.app.active_window(), "main");
    assert!(screen.profile().contains("assets/family.jpg"));
    assert_eq!(
        screen.app.node("settings.wallpaper.family").checked,
        Some(true)
    );
    screen.picture("five-pictures");
    screen.click("settings.wallpaper.choose");
    screen.press("Escape");
    assert_eq!(screen.app.active_window(), "main");
}

#[test]
fn a_new_shortcut_from_start_to_end() {
    let mut screen = Screen::at(fake(), "doma:settings/shortcuts");
    assert!(screen.app.node("settings.shortcut.remove").disabled);
    screen.click("settings.shortcut.add");
    assert!(screen.app.node("settings.shortcut.add").disabled);
    // The field has the keyboard already.
    screen.app.type_text("Super+B");
    assert_eq!(screen.value("settings.shortcut.keys"), "Super+B");
    assert!(screen.app.node("settings.shortcut.save").disabled);
    screen.choose("settings.shortcut.open", "settings.shortcut.open.firefox");
    screen.picture("new-shortcut");
    screen.click("settings.shortcut.save");
    assert!(!screen.app.has("settings.shortcut.keys"));
    assert_eq!(screen.value("settings.shortcut.0"), "Super+B");
    assert_eq!(screen.name("settings.shortcut.0"), "Super+B Opens Firefox");
    assert!(
        screen
            .profile()
            .contains("keys = \"Super+B\"\nopen = \"firefox\"")
    );
    // It is selected, so that it can go again.
    screen.click("settings.shortcut.remove");
    assert!(!screen.profile().contains("Super+B"));
}

#[test]
fn keys_that_are_taken_or_wrong_say_so() {
    let mut screen = Screen::at(fake(), "doma:settings/shortcuts/add");
    screen.app.type_text("Super+E");
    screen.choose("settings.shortcut.open", "settings.shortcut.open.firefox");
    assert_eq!(
        screen.name("settings.shortcut.note"),
        "Now opens Explorer. Saving replaces that."
    );
    screen.picture("taken-shortcut");
    // Pressing works like typing, and wins over what the keys usually do in a field.
    screen.app.click("settings.shortcut.keys");
    assert!(screen.app.wants_all_keys());
    screen.press("Ctrl+A");
    assert_eq!(screen.value("settings.shortcut.keys"), "Ctrl+A");
    screen.press("Super+Q");
    assert_eq!(
        screen.name("settings.shortcut.note"),
        "Now closes the window. Saving replaces that."
    );
    for _ in 0.."Super+Q".len() {
        screen.app.press("Backspace");
    }
    screen.app.type_text("Supr+E");
    screen.click("settings.shortcut.save");
    assert!(
        screen
            .name("settings.shortcut.note")
            .contains("Did you mean \"Super\"?")
    );
    screen.picture("wrong-shortcut");
    screen.click("settings.shortcut.cancel");
    assert!(!screen.app.has("settings.shortcut.keys"));
}

#[test]
fn a_service_is_switched_with_the_space_bar() {
    let mut screen = Screen::at(fake(), "doma:settings/services/tailscale");
    assert!(screen.app.node("settings.service.tailscale").focused);
    screen.press("Space");
    assert_eq!(
        screen.app.node("settings.service.tailscale").checked,
        Some(true)
    );
    assert!(screen.profile().contains("tailscale = true"));
    assert_eq!(screen.fake.sent("build").len(), 1);
}

#[test]
fn storage_shows_what_wont_last() {
    let fake = fake();
    fake.world().cleared = vec![Cleared {
        id: "1".into(),
        path: "~/old".into(),
        folder: true,
        size: 1_200_000,
        cleared: NOW.into(),
        until: NOW.into(),
    }];
    let mut screen = Screen::at(fake, "doma:settings/storage");
    assert_eq!(
        screen.value("settings.storage.temporary.shopping.txt"),
        "1 KB"
    );
    assert!(!screen.app.has("settings.storage.temporary.Documents"));
    assert_eq!(screen.name("settings.storage.size.away"), "1.2 MB");
    screen.choose("settings.storage.versions", "settings.storage.versions.30");
    assert_eq!(screen.value("settings.storage.versions"), "30 days");
    assert!(screen.profile().contains("versions-days = 30"));
    screen.picture("storage-30");
    screen
        .app
        .double_click("settings.storage.temporary.Scratch");
    screen.click("settings.storage.show-cleared");
    assert_eq!(
        screen.fake.sent("open"),
        [
            "explorer doma:explorer/show/~/Scratch",
            "explorer doma:explorer/cleared-away"
        ]
    );
}

#[test]
fn a_computer_gets_a_name_and_another_one_leaves() {
    let mut screen = Screen::at(fake(), "doma:settings/computers");
    // Without a new name, the button leads to the field.
    screen.click("settings.computer.rename");
    assert!(screen.app.node("settings.computer.name").focused);
    screen.fill("settings.computer.name", "My Studio");
    screen.click("settings.computer.rename");
    assert!(
        screen
            .name("settings.computer.problem")
            .contains("small letters")
    );
    screen.picture("wrong-name");
    screen.fill("settings.computer.name", "studio");
    screen.press("Return");
    assert!(screen.app.has("settings.computer.studio"));
    assert!(screen.app.node("settings.computer.remove").disabled);

    screen.click("settings.computer.thinkpad");
    screen.picture("thinkpad");
    screen.click("settings.computer.remove");
    assert_eq!(screen.app.active_window(), "computers.remove");
    screen.picture("remove");
    // Return is the careful answer.
    screen.press("Return");
    assert!(screen.app.has("settings.computer.thinkpad"));
    screen.click("settings.computer.remove");
    screen.click("settings.computer.remove.confirm");
    assert!(!screen.app.has("settings.computer.thinkpad"));
    assert!(
        screen
            .name("settings.computer.note")
            .starts_with("thinkpad is removed.")
    );
    screen.picture("removed");
}

#[test]
fn a_new_computer_is_let_in() {
    let fake = fake();
    fake.world().asking = vec![Asking {
        computer: "tablet".into(),
        code: "4821 0937 5512".into(),
    }];
    let mut screen = Screen::at(fake, "doma:settings/computers");
    assert_eq!(screen.value("settings.computer.code"), "4821 0937 5512");
    screen.picture("asking");
    screen.click("settings.computer.allow");
    assert!(!screen.app.has("settings.computer.code"));
    assert_eq!(screen.fake.sent("allow"), ["tablet 4821 0937 5512"]);
}

/// Reads the sheet of words, as a person does: by the numbers.
fn words(tree: &Node) -> String {
    fn names(node: &Node, all: &mut Vec<String>) {
        all.push(node.name.clone());
        node.children.iter().for_each(|child| names(child, all));
    }
    let mut all = Vec::new();
    names(tree, &mut all);
    let numbered = all.windows(2).filter_map(|pair| {
        let number: usize = pair[0].parse().ok()?;
        Some((number, pair[1].clone()))
    });
    let words: BTreeMap<usize, String> = numbered.collect();
    assert_eq!(words.len(), 24);
    words.into_values().collect::<Vec<_>>().join(" ")
}

#[test]
fn the_recovery_key_is_written_down_and_typed_back() {
    let mut screen = Screen::at(fake(), "doma:settings/computers");
    screen.click("settings.computer.recovery-key");
    screen.picture("recovery-start");
    screen.press("Return");
    let words = words(&screen.app.tree());
    screen.picture("recovery-words");
    screen.click("settings.recovery.next");
    screen.app.type_text("not a word of it");
    screen.press("Return");
    assert!(screen.app.has("settings.recovery.problem"));
    screen.picture("recovery-wrong");
    screen.fill("settings.recovery.typed", &words);
    screen.press("Return");
    assert_eq!(screen.name("settings.recovery.step"), "Done.");
    assert_eq!(screen.fake.sent("set_recovery_key"), [words]);
    screen.press("Return");
    assert_eq!(screen.app.active_window(), "main");
}

#[test]
fn passwords_of_a_removed_computer_are_listed_until_they_are_changed() {
    let fake = fake();
    fake.world().secrets = doma_bus::types::Secrets {
        notices: vec!["This computer can't open ~/.netrc yet.".into()],
        exposed: vec![doma_bus::types::Exposed {
            computer: "nas".into(),
            secrets: vec!["wifi-home".into(), "~/.aws/credentials".into()],
        }],
    };
    let mut screen = Screen::at(fake, "doma:settings/computers");
    assert!(screen.app.has("settings.computer.notice.0"));
    screen.picture("computers-exposed");
    screen.click("settings.computer.exposed.show");
    screen.picture("computers-exposed-list");
    screen.click("settings.computer.exposed.changed");
    assert_eq!(screen.fake.sent("secrets_replaced"), ["nas"]);
    assert!(!screen.app.has("settings.computer.exposed.show"));
}

#[test]
fn an_address_is_saved_with_return_and_checked() {
    let fake = fake();
    fake.world().repositories.insert(
        "https://example.org/open.git".into(),
        Repository {
            reachable: true,
            open_to_strangers: true,
            unsure: false,
            error: None,
        },
    );
    let mut screen = Screen::at(fake, "doma:settings/git");
    assert_eq!(screen.value("settings.git.private.standing"), "only-you");
    screen.fill("settings.git.private", "https://example.org/open.git");
    screen.press("Return");
    assert_eq!(screen.value("settings.git.private.standing"), "strangers");
    screen.picture("strangers");
    screen.fill("settings.git.private", "codeberg");
    screen.press("Return");
    assert!(
        screen
            .name("settings.git.private.standing")
            .contains("codeberg")
    );
    screen.picture("wrong-address");
    screen.press("Escape");
    assert_eq!(
        screen.value("settings.git.private"),
        "https://example.org/open.git"
    );
}

#[test]
fn an_address_is_saved_when_the_keyboard_leaves_the_field() {
    type Leaves = fn(&mut Screen);
    let ways: [Leaves; 3] = [
        |screen| screen.press("Tab"),
        |screen| screen.click("settings.page.services"),
        |screen| screen.app.close("main"),
    ];
    for leaves in ways {
        let mut screen = Screen::at(fake(), "doma:settings/git");
        screen.fill("settings.git.private", "https://example.org/two.git");
        screen.picture("git-not-saved");
        assert!(!screen.profile().contains("two.git"));
        leaves(&mut screen);
        screen.app.wait_until("the address is saved", |_| {
            screen.fake.file("doma.toml").contains("two.git")
        });
    }
}

#[test]
fn the_window_closes_at_once_if_nothing_is_open() {
    let mut screen = Screen::at(fake(), "doma:settings/git");
    screen.app.close("main");
    assert!(screen.app.has_quit());
}

#[test]
fn what_is_only_here_says_so_in_its_line() {
    let mut screen = Screen::at(fake(), "doma:settings/services");
    screen.choose("settings.scope.svc", "settings.scope.here");
    screen.click("settings.service.ssh");
    screen.choose("settings.scope.svc", "settings.scope.all");
    screen.click("settings.service.tailscale");
    assert_eq!(
        screen.name("settings.service.ssh.only-here"),
        "Only on this computer"
    );
    assert!(!screen.app.has("settings.service.tailscale.only-here"));
    assert!(screen.profile().contains("tailscale = true"));
    screen.picture("services-only-here");
    screen.click("settings.page.shortcuts");
    screen.choose("settings.scope.cut", "settings.scope.here");
    screen.click("settings.shortcut.0");
    screen.click("settings.shortcut.remove");
    screen.click("settings.shortcut.add");
    screen.app.press("Super+B");
    screen.choose("settings.shortcut.open", "settings.shortcut.open.firefox");
    screen.click("settings.shortcut.save");
    screen.choose("settings.scope.cut", "settings.scope.all");
    screen.picture("shortcuts-only-here");
    screen.click("settings.same-as-others");
    assert!(!screen.app.has("settings.same-as-others"));
    screen.picture("shortcuts-same-again");
}

#[test]
fn the_key_is_copied_or_another_one_chosen() {
    let mut screen = Screen::at(fake(), "doma:settings/git");
    assert_eq!(screen.name("settings.git.key"), "Made by Doma, 30 November");
    screen.click("settings.git.copy-key");
    assert_eq!(screen.name("settings.git.copy-key"), "Copied");
    assert_eq!(*screen.app.clipboard(), crate::testing::PUBLIC_KEY);
    screen.click("settings.git.choose-key");
    screen.app.double_click("settings.chooser.item.id_studio");
    screen.app.wait();
    assert_eq!(screen.name("settings.git.key"), "~/.ssh/id_studio");
    screen.click("settings.git.choose-key");
    screen.picture("choose-a-key");
    screen.click("settings.git.doma-key");
    assert!(screen.name("settings.git.key").starts_with("Made by Doma"));
}

#[test]
fn without_a_key_all_of_the_words_show() {
    let fake = fake();
    fake.world().git.key = None;
    let mut screen = Screen::at(fake, "doma:settings/git");
    assert_eq!(screen.name("settings.git.key"), "Doma makes one for you");
    screen.picture("no-key");
}

#[test]
fn a_change_during_a_visit_asks_first() {
    let fake = fake();
    fake.visit("Firefox and printing");
    let mut screen = Screen::at(fake, "doma:settings/services");
    screen.click("settings.service.printing");
    assert_eq!(screen.app.active_window(), "keep-first");
    screen.picture("keep-first");
    screen.press("Escape");
    assert_eq!(
        screen.app.node("settings.service.printing").checked,
        Some(true)
    );
    screen.click("settings.service.printing");
    screen.press("Return");
    assert_eq!(screen.app.active_window(), "main");
    assert_eq!(
        screen.app.node("settings.service.printing").checked,
        Some(false)
    );
    assert!(screen.profile().contains("printing = false"));
}

#[test]
fn a_refusal_shows_below_the_page_until_something_works() {
    let mut screen = Screen::at(fake(), "doma:settings/services");
    screen.fake.fail(
        "apply",
        Fault::new("Nothing was changed, because the profile has a problem. doma.toml:7: unknown key \"wallpapper\" in [appearance]. Did you mean \"wallpaper\"?"),
    );
    screen.click("settings.service.printing");
    assert!(screen.name("settings.trouble").contains("wallpapper"));
    assert_eq!(
        screen.app.node("settings.service.printing").checked,
        Some(true)
    );
    screen.picture("refused");
    screen.click("settings.service.printing");
    assert!(!screen.app.has("settings.trouble"));
}

#[test]
fn very_long_things_stay_in_their_places() {
    let long = "a-computer-whose-owner-likes-very-long-and-telling-names-indeed";
    let profile = format!(
        "{PROFILE}\n[[shortcut]]\nkeys = \"Ctrl+Alt+Shift+Super+Page_Down\"\nrun = \"{}\"\n",
        "some-program --with-an-option ".repeat(20).trim()
    );
    let fake = bare(Fake::with(&profile, &["desktop", long]));
    fake.world().computers[1].different = vec![
        "Wallpaper: a picture with a name that goes on and on until nobody reads it any more.jpg"
            .into(),
        "Blender is only here".into(),
        "One display, at 125%".into(),
    ];
    fake.world().computers[1].about =
        "Lenovo ThinkPad T460s with a dock and a second battery".into();
    if let Some(key) = &mut fake.world().git.key {
        key.made_by_doma = false;
        key.path = format!("~/.ssh/{}", "a-key-with-a-long-name-".repeat(6));
    }
    let mut screen = Screen::at(fake, "doma:settings/shortcuts");
    fs::write(
        screen
            .home
            .path()
            .join(format!("{}.txt", "long name ".repeat(20))),
        "x",
    )
    .unwrap();
    screen.picture("long-shortcuts");
    screen.click("settings.page.computers");
    screen.click(&format!("settings.computer.{long}"));
    screen.picture("long-computers");
    screen.click("settings.page.git");
    screen.picture("long-git");
    screen.click("settings.page.storage");
    screen.picture("long-storage");
}

#[test]
fn a_small_and_a_large_window_and_small_pixels() {
    let mut screen = Screen::at(fake(), "doma:settings/appearance");
    screen.app.resize("main", 560.0, 420.0);
    for page in &PAGES[3..] {
        screen.click(&format!("settings.page.{page}"));
        screen.picture(&format!("small-{page}"));
    }
    screen.app.resize("main", 1000.0, 700.0);
    for page in &PAGES[3..] {
        screen.click(&format!("settings.page.{page}"));
        screen.picture(&format!("large-{page}"));
    }
    screen.app.resize("main", 630.0, 476.0);
    // Moved to another display while a page is open that never asks how large the window is, and while one is that does.
    screen.app.set_scale(1.5);
    screen.click("settings.page.appearance");
    assert!(screen.app.node("settings.page.appearance").selected);
    screen.picture("sharp-appearance");
    screen.app.set_scale(1.0);
    screen.click("settings.page.computers");
    assert!(screen.app.node("settings.page.computers").selected);
}

#[test]
fn a_restart_brings_back_the_page_and_the_form() {
    let mut screen = Screen::at(fake(), "doma:settings/shortcuts/add");
    screen.app.type_text("Super+B");
    screen.app.restart();
    screen.app.wait();
    assert!(screen.app.node("settings.page.shortcuts").selected);
    assert_eq!(screen.value("settings.shortcut.keys"), "Super+B");
}

#[test]
fn at_rest_nothing_is_drawn() {
    let mut screen = Screen::at(fake(), "doma:settings/services");
    let before = screen.app.counts().frames;
    screen.fake.tell(News::Status);
    screen.fake.tell(News::Changed);
    screen.app.wait();
    screen.app.settle();
    assert_eq!(screen.app.counts().frames, before, "nothing is different");
}
