//! Clicks and types through the windows of the pages, with a profile service that is a fake. What is around the pages is in
//! `panel_tests.rs`.
//!
//! With `DOMA_PICTURES=<folder>`, every state that is worth a look is written there as a picture.

use crate::app::{APP, ControlPanel, MAIN};
use crate::desk::Desk;
use crate::faces::Faces;
use crate::folders::Folders;
use crate::gallery;
use crate::page::{AnyPage, Cx, Page};
use crate::pages::app::Properties;
use crate::pages::default_apps::{DefaultApps, fake::Apps};
use crate::pages::devices::tests::system::{Computer, Kept};
use crate::pages::display::Display;
use crate::pages::keyboard::Keyboard;
use crate::pages::mouse::Mouse;
use crate::pages::of_the_profile;
use crate::pages::permissions::Permissions;
use crate::pages::power::Power;
use crate::pages::protected::ProtectedFiles;
use crate::pages::sound::Sounds;
use crate::pages::starts::{Starts, fake::Fake as Planted};
use crate::pages::tailscale::Tailscale;
use crate::pages::time::DateAndTime;
use crate::pages::users::Users;
use crate::service::{Fault, News};
use crate::testing::{Fake, NOW, PROFILE};
use crate::words::Clock;
use doma_bus::types::{Cleared, Repository, Uncommitted};
use doma_lock::person::Person;
use doma_look::{Look, LookPlace};
use doma_permission_windows::fake::Fake as Answers;
use doma_platform::power::{FakePower, FakePowerControl};
use doma_platform::region::{FakeRegion, Region as _};
use doma_platform::tailscale::{
    Exit, FakeTailscale, Offer, Status, Tailscale as _, TailscaleState,
};
use doma_profile::{Activation, Difference};
use doma_protected_windows::fake::Fake as Protected;
use doma_screens::protocol::Node;
use doma_taskbar::installed::Places;
use doma_toolkit::{Harness, View, ViewCx, column, text};
use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tempfile::TempDir;

/// Stands in for a page of somebody else, so that none is missing.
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

pub struct Screen {
    pub app: Harness<ControlPanel>,
    pub fake: Fake,
    home: TempDir,
    /// The clock of the computer.
    region: Arc<FakeRegion>,
    tailscale: Arc<FakeTailscale>,
    /// Without a battery at first.
    pub power: Arc<FakePower>,
    pub power_control: Arc<FakePowerControl>,
    kept: Arc<Mutex<Kept>>,
    pub account: super::users_tests::Shared,
    /// What was put away.
    pub starts: Planted,
    /// What apps may do.
    pub answers: Answers,
    /// Which apps are installed.
    pub apps: Apps,
    /// Which files are protected.
    pub protected: Protected,
}

impl Screen {
    /// Opens Control Panel itself.
    pub fn new(fake: Fake) -> Screen {
        Screen::at(fake, "")
    }

    /// Opens only the page with this address, and waits until everything has been answered.
    pub fn at(fake: Fake, address: &str) -> Screen {
        Screen::with(fake, address, FakeTailscale::new())
    }

    fn with(fake: Fake, page: &str, tailscale: FakeTailscale) -> Screen {
        let computer = Computer {
            tailscale: Arc::new(tailscale),
            ..Computer::default()
        };
        Screen::on(fake, page, computer)
    }

    /// The same on a certain computer.
    pub fn on(fake: Fake, page: &str, computer: Computer) -> Screen {
        let home = home();
        let (power, power_control) = (computer.power.clone(), computer.power_control.clone());
        let (region, tailscale) = (computer.region.clone(), computer.tailscale.clone());
        let kept = computer.kept.clone();
        let account = super::users_tests::Shared::default();
        let answers = Answers::seen_from(noon());
        let own = answers.clone();
        let starts = Planted::as_after_a_start();
        let planted = starts.clone();
        let installed = Apps::default();
        let apps = installed.clone();
        let protected = Protected::default();
        let guard = protected.clone();
        let ways = account.ways();
        let system = Arc::new(computer);
        // Doma's own pictures come from the look. The profile starts without any.
        let folders = Folders {
            home: home.path().into(),
            profile: fake.world().profile.root().into(),
        };
        let (service, address) = (fake.clone(), page.to_owned());
        let mut app = Harness::new(APP, move |mut start, cx| {
            if !address.is_empty() && start.saved.is_none() {
                start.args = vec![address.clone()];
            }
            let gallery = Arc::new(gallery::Look(LookPlace::built_in()));
            let mut pages: Vec<Box<dyn AnyPage>> =
                vec![Box::new(Other("wifi")), Box::new(Other("bluetooth"))];
            let tailscale = Tailscale::new(system.clone());
            pages.push(Box::new(tailscale));
            pages.push(Box::new(crate::pages::tray_icons::TrayIcons::default()));
            pages.push(Box::new(Display::new(
                folders.clone(),
                gallery,
                system.clone(),
            )));
            pages.push(Box::new(Keyboard::new(system.clone())));
            pages.push(Box::new(Mouse::new(system.clone())));
            pages.push(Box::new(Power::new(system.clone())));
            pages.push(Box::new(Sounds::new(folders.clone(), system.clone())));
            pages.push(Box::new(Sounds::volume_control(
                folders.clone(),
                system.clone(),
            )));
            pages.push(Box::new(DateAndTime::new(system.clone())));
            let me = Person::new("ana", None);
            pages.push(Box::new(Users::new(me, ways.clone(), folders.clone())));
            let system = folders.home.join("system");
            let faces = || Faces::new(Places::default()).with_system(&system);
            let answers = Arc::new(own.clone());
            pages.push(Box::new(Permissions::new(
                answers.clone(),
                faces(),
                folders.clone(),
            )));
            let programs = Arc::new(super::program_tests::MadeUp);
            let properties = Properties::new(answers, faces(), folders.clone());
            pages.push(Box::new(properties.with_programs(programs)));
            pages.push(Box::new(DefaultApps::new(Arc::new(apps.clone()))));
            pages.push(Box::new(Starts::new(Arc::new(planted.clone()))));
            let apps = super::protected_tests::apps(&folders.home);
            let guard = Arc::new(guard.clone());
            pages.push(Box::new(ProtectedFiles::new(guard, apps, folders.clone())));
            pages.extend(of_the_profile(
                &folders,
                std::sync::Arc::new(crate::testing::Always::default()),
            ));
            ControlPanel::new(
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
        Screen {
            app,
            fake,
            home,
            region,
            tailscale,
            power,
            power_control,
            kept,
            account,
            answers,
            starts,
            apps: installed,
            protected,
        }
    }

    pub fn click(&mut self, id: &str) {
        self.app.click(id);
        self.app.wait();
    }

    /// Opens a page as a person does, with its icon in Control Panel.
    pub fn go(&mut self, page: &str) {
        self.app.activate_window(MAIN);
        self.app.double_click(&format!("settings.page.{page}"));
    }

    /// Chooses a line in a drop-down.
    pub fn choose(&mut self, id: &str, line: &str) {
        self.app.click(id);
        self.app.click(line);
        self.app.wait();
    }

    pub fn press(&mut self, keys: &str) {
        self.app.press(keys);
        self.app.wait();
    }

    /// Replaces what is in a field.
    pub fn fill(&mut self, id: &str, text: &str) {
        self.app.click(id);
        self.app.press("Ctrl+A");
        self.app.type_text(text);
        self.app.settle();
    }

    pub fn home(&self) -> PathBuf {
        self.home.path().into()
    }

    pub fn name(&self, id: &str) -> String {
        self.app.node(id).name
    }

    pub fn value(&self, id: &str) -> String {
        self.app.node(id).value.unwrap_or_default()
    }

    /// The apps that were opened, with what they should show.
    pub fn opened(&self) -> Vec<String> {
        self.fake.sent("open")
    }

    pub fn profile(&self) -> String {
        self.fake.file("doma.toml")
    }

    /// At every scale that a laptop has. The layout review looks at them, too.
    pub fn pictures(&mut self, name: &str) {
        for scale in [1.0, 2.0, 1.5] {
            self.app.set_scale(scale);
            self.picture_within(&format!("{name}-{scale}"), room(scale));
        }
    }

    /// Checks that nothing was forgotten to be drawn, and keeps a picture if somebody wants to look. Whoever looks at one scale
    /// only gets the least room that there is at any.
    pub fn picture(&mut self, name: &str) {
        self.picture_within(name, room(2.0));
    }

    fn picture_within(&mut self, name: &str, room: f32) {
        let window = self.app.active_window().to_owned();
        let (_, largest) = self.app.repaint(&window);
        assert!(largest <= 2, "{name} is out of date by {largest}");
        let (_, height) = self.app.size_of(&window);
        assert!(
            window == MAIN || height <= room,
            "{name} is {height} high, and {room} are there"
        );
        if let Some(folder) = std::env::var_os("DOMA_PICTURES") {
            let path = PathBuf::from(folder).join(format!("{name}.png"));
            self.app.save_picture(path).unwrap();
        }
    }
}

/// How high a page can be between its title and the taskbar, on the lowest usual display for which the compositor chooses this
/// scale by itself. It leaves at least 960 × 540 (`scale` in `compositor/src/backend/drm/layout.rs`), so 1600 × 900 gets 150% at
/// most, and nothing below 1920 × 1080 gets 200%.
pub fn room(scale: f32) -> f32 {
    let pixels = match scale {
        ..=1.25 => 720.0,
        ..=1.5 => 900.0,
        _ => 1080.0,
    };
    let size = &Look::built_in().size;
    let frame = 2.0 * size.window.frame + size.window.title + size.window.title_below;
    let around = ((size.taskbar.height + frame) * scale).ceil();
    ((pixels - around) / scale).floor()
}

#[test]
fn a_laptop_at_200_percent_has_the_least_room() {
    let rooms = [1.0, 1.25, 1.5, 1.75, 2.0].map(room);
    assert_eq!(rooms, [653.0, 508.0, 532.0, 549.0, 473.0]);
}

/// The clock of the harness, so that times read as in the approved pictures.
fn noon() -> i64 {
    let now: jiff::Timestamp = "2026-12-24T14:05:00Z".parse().unwrap();
    now.as_second()
}

/// The home folder of the mock, as far as Control Panel looks into it.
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
    write("system/steam.desktop", 10);
    fs::write(
        home.path().join(".ssh/id_studio"),
        "-----BEGIN OPENSSH PRIVATE KEY-----\n",
    )
    .unwrap();
    home
}

/// The pages that aren't somebody else's in here.
const PAGES: [&str; 15] = [
    "default-apps",
    "protected-files",
    "permissions",
    "keyboard",
    "region",
    "tailscale",
    "display",
    "mouse",
    "power",
    "sound",
    "time",
    "shortcuts",
    "storage",
    "users",
    "git",
];

#[test]
fn what_isnt_committed_is_a_click_away() {
    let fake = Fake::new();
    let change = |id: &str| Uncommitted {
        id: id.into(),
        difference: Difference {
            key: id.into(),
            text: "Wallpaper: Harbor".into(),
            activation: Activation::Live,
            sensitive: false,
            computers: Vec::new(),
        },
        files: Vec::new(),
        when: None,
    };
    let mut screen = Screen::at(fake, "doma:settings/bluetooth");
    assert!(!screen.app.has("settings.changes"));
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
    let fake = Fake::new();
    fake.hold("setup");
    fake.hold("status");
    let mut screen = Screen::new(fake);
    for page in PAGES {
        screen.go(page);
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
    let fake = Fake::new();
    fake.vanish();
    let mut screen = Screen::at(fake, "doma:settings/keyboard/num-lock");
    assert!(screen.name("settings.trouble").contains("can't be reached"));
    assert!(screen.app.node("settings.keyboard.num-lock").disabled);
    screen.picture("gone");
    screen.fake.world_is_back();
    screen.click("settings.try-again");
    assert!(!screen.app.has("settings.trouble"));
    assert_eq!(
        screen.app.node("settings.keyboard.num-lock").checked,
        Some(false)
    );
}

#[test]
fn a_wallpaper_changes_with_a_click() {
    let mut screen = Screen::at(Fake::new(), "doma:settings/appearance");
    assert_eq!(
        screen.app.node("settings.wallpaper.plain").checked,
        Some(true)
    );
    screen.click("settings.wallpaper.harbor");
    assert_eq!(
        screen.app.node("settings.wallpaper.harbor").checked,
        Some(true)
    );
    assert_eq!(
        screen.app.node("settings.wallpaper.plain").checked,
        Some(false)
    );
    assert!(
        screen
            .profile()
            .contains(r#"wallpaper = { file = "doma:harbor" }"#)
    );
    // It is drawn for each display and always fills it.
    assert!(screen.app.node("settings.wallpaper.fit").disabled);
    screen.picture("harbor");
}

#[test]
fn a_picture_of_ones_own() {
    doma_picture_reader::testing::read_here("gallery::tests::reads_pictures");
    let mut screen = Screen::at(Fake::new(), "doma:settings/appearance");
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
    assert_eq!(screen.app.active_window(), "display.chooser");
    assert!(screen.app.node("settings.chooser.choose").disabled);
    screen.click("settings.chooser.item.family.jpg");
    screen.picture("choose-a-picture");
    screen.press("Return");
    assert_eq!(screen.app.active_window(), "display");
    assert!(screen.profile().contains("assets/family.jpg"));
    assert_eq!(
        screen.app.node("settings.wallpaper.family").checked,
        Some(true)
    );
    screen.choose("settings.wallpaper.fit", "settings.wallpaper.fit.tile");
    assert_eq!(screen.value("settings.wallpaper.fit"), "Repeat");
    assert!(screen.profile().contains(r#"fit = "tile""#));
    screen.picture("five-pictures");
    screen.click("settings.wallpaper.choose");
    screen.press("Escape");
    assert_eq!(screen.app.active_window(), "display");
}

#[test]
fn a_new_shortcut_from_start_to_end() {
    let mut screen = Screen::at(Fake::new(), "doma:settings/shortcuts");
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
    let mut screen = Screen::at(Fake::new(), "doma:settings/shortcuts/add");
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
fn storage_shows_what_wont_last() {
    let fake = Fake::new();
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
    screen
        .app
        .double_click("settings.storage.temporary.Scratch");
    screen.click("settings.sheet.1");
    screen.choose("settings.storage.versions", "settings.storage.versions.30");
    assert_eq!(screen.value("settings.storage.versions"), "30 days");
    assert!(screen.profile().contains("versions-days = 30"));
    screen.picture("storage-30");
    screen.click("settings.storage.show-cleared");
    assert_eq!(
        screen.fake.sent("open"),
        [
            "explorer doma:explorer/show/~/Scratch",
            "explorer doma:explorer/cleared-away"
        ]
    );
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
fn replacing_a_recovery_key_shows_the_public_id_and_defaults_to_cancel() {
    let mut screen = Screen::at(Fake::new(), "doma:settings/users");
    assert_eq!(
        screen.name("settings.users.key-id"),
        "Public key ID:  7C42  9B16  D830"
    );
    assert_eq!(
        screen.name("settings.users.recovery-key"),
        "Replace Recovery Key…"
    );
    screen.picture("recovery-configured");
    screen.click("settings.users.recovery-key");
    assert_eq!(
        screen.name("settings.recovery.step"),
        "Replace recovery key 7C42 9B16 D830?"
    );
    screen.picture("recovery-replace");
    screen.press("Return");
    assert_eq!(screen.app.active_window(), "users");
    assert!(screen.fake.sent("set_recovery_key").is_empty());
    assert!(screen.name("settings.users.key-id").contains("7C42"));
}

#[test]
fn the_recovery_key_is_written_down_and_typed_back() {
    let fake = Fake::new();
    fake.world().access = doma_bus::types::Access::NotSetUp;
    let mut screen = Screen::at(fake, "doma:settings/users");
    assert!(!screen.app.has("settings.users.key-id"));
    screen.click("settings.users.recovery-key");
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
    assert_eq!(screen.app.active_window(), "users");
    assert!(screen.name("settings.users.key-id").contains("9A74"));
}
#[test]
fn recovery_copy_survives_a_focus_change_and_one_paste_confirms_the_key() {
    let mut screen = Screen::at(Fake::new(), "doma:settings/users");
    screen.click("settings.users.recovery-key");
    screen.click("settings.recovery.next");
    let expected = words(&screen.app.tree());
    screen.click("settings.recovery.copy");
    screen.app.leave_window("users.recovery");
    assert!(screen.app.clipboard() == &expected);
    screen.app.activate_window("users.recovery");
    screen.click("settings.recovery.next");
    assert!(screen.app.clipboard().is_empty());
    assert!(!screen.app.has("settings.recovery.copy"));
    // Paste back what was saved in the password manager.
    screen
        .app
        .others_copy(doma_toolkit::Carried::text(&expected));
    screen.press("Ctrl+V");
    screen.press("Return");
    assert_eq!(screen.name("settings.recovery.step"), "Done.");
    assert!(screen.fake.sent("set_recovery_key") == [expected]);
}

#[test]
fn recovery_copy_is_withdrawn_on_lock_and_cancel_but_a_later_copy_stays() {
    use doma_desktop::{LockState, ToCompositor, ToProgram, Topic};
    let mut screen = Screen::at(Fake::new(), "doma:settings/users");
    assert!(
        screen.app.told_desktop.iter().any(
            |line| matches!(line, ToCompositor::Watch { what } if what.contains(&Topic::Lock))
        )
    );
    for replaced in [false, true] {
        screen.click("settings.users.recovery-key");
        screen.click("settings.recovery.next");
        screen.click("settings.recovery.copy");
        assert!(!screen.app.clipboard().is_empty());
        if replaced {
            screen.app.others_copy(doma_toolkit::Carried::text("newer"));
        }
        let remaining = if replaced { "newer" } else { "" };
        screen.app.from_desktop(&ToProgram::Lock {
            state: LockState::Covered,
        });
        assert!(screen.app.clipboard() == remaining);
        screen.app.from_desktop(&ToProgram::Lock {
            state: LockState::Open,
        });
        screen.click("settings.recovery.copy");
        if replaced {
            screen.app.others_copy(doma_toolkit::Carried::text("newer"));
        }
        screen.press("Escape");
        assert!(screen.app.clipboard() == remaining);
    }
}

#[test]
fn the_copied_recovery_key_leaves_the_clipboard_after_a_minute() {
    const MINUTE: Duration = Duration::from_secs(60);
    let mut screen = Screen::at(Fake::new(), "doma:settings/users");
    screen.click("settings.users.recovery-key");
    screen.click("settings.recovery.next");
    let expected = words(&screen.app.tree());
    screen.click("settings.recovery.copy");
    screen.app.pass(MINUTE / 2);
    assert!(screen.app.clipboard() == &expected);
    // A second click starts the minute again.
    screen.click("settings.recovery.copy");
    screen.app.pass(MINUTE * 3 / 4);
    assert!(screen.app.clipboard() == &expected);
    screen.app.pass(MINUTE / 4);
    assert!(screen.app.clipboard().is_empty());
    // They still show, for whoever writes them down, and can be copied once more.
    assert!(words(&screen.app.tree()) == expected);
    screen.click("settings.recovery.copy");
    assert!(screen.app.clipboard() == &expected);
    screen.app.others_copy(doma_toolkit::Carried::text("newer"));
    screen.app.pass(MINUTE);
    assert_eq!(screen.app.clipboard(), "newer");
}

#[test]
fn the_copied_recovery_key_goes_with_its_window() {
    type Leaves = fn(&mut Screen);
    let ways: [Leaves; 3] = [
        |screen| screen.app.close("users.recovery"),
        |screen| screen.app.close("users"),
        |screen| screen.click("settings.recovery.next"),
    ];
    for leaves in ways {
        let mut screen = Screen::at(Fake::new(), "doma:settings/users");
        screen.click("settings.users.recovery-key");
        screen.click("settings.recovery.next");
        screen.click("settings.recovery.copy");
        assert!(!screen.app.clipboard().is_empty());
        leaves(&mut screen);
        assert!(screen.app.clipboard().is_empty());
    }
}

#[test]
fn an_address_is_saved_with_return_and_checked() {
    let fake = Fake::new();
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
        |screen| screen.click("settings.sheet.close"),
        |screen| screen.app.close("git"),
    ];
    for leaves in ways {
        let mut screen = Screen::at(Fake::new(), "doma:settings/git");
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
    let mut screen = Screen::at(Fake::new(), "doma:settings/git");
    screen.app.close("git");
    assert!(screen.app.has_quit());
}

#[test]
fn the_key_is_copied_or_another_one_chosen() {
    let mut screen = Screen::at(Fake::new(), "doma:settings/git");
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
    let fake = Fake::new();
    fake.world().git.key = None;
    let mut screen = Screen::at(fake, "doma:settings/git");
    assert_eq!(screen.name("settings.git.key"), "Doma makes one for you");
    screen.picture("no-key");
}

#[test]
fn a_change_during_a_visit_asks_first() {
    let fake = Fake::new();
    fake.visit("Firefox and printing");
    let mut screen = Screen::at(fake, "doma:settings/keyboard/num-lock");
    screen.click("settings.keyboard.num-lock");
    assert_eq!(screen.app.active_window(), "keep-first");
    screen.picture("keep-first");
    screen.press("Escape");
    assert_eq!(
        screen.app.node("settings.keyboard.num-lock").checked,
        Some(false)
    );
    screen.click("settings.keyboard.num-lock");
    screen.press("Return");
    assert_eq!(screen.app.active_window(), "keyboard");
    assert_eq!(
        screen.app.node("settings.keyboard.num-lock").checked,
        Some(true)
    );
    assert!(screen.profile().contains("num-lock = true"));
}

#[test]
fn a_refusal_shows_below_the_page_until_something_works() {
    let mut screen = Screen::at(Fake::new(), "doma:settings/keyboard/num-lock");
    screen.fake.fail(
        "apply",
        Fault::new("Nothing was changed, because the profile has a problem. doma.toml:7: unknown key \"wallpapper\" in [appearance]. Did you mean \"wallpaper\"?"),
    );
    screen.click("settings.keyboard.num-lock");
    assert!(screen.name("settings.trouble").contains("wallpapper"));
    assert_eq!(
        screen.app.node("settings.keyboard.num-lock").checked,
        Some(false)
    );
    screen.picture("refused");
    screen.click("settings.keyboard.num-lock");
    assert!(!screen.app.has("settings.trouble"));
}

#[test]
fn very_long_things_stay_in_their_places() {
    let profile = format!(
        "{PROFILE}\n[[shortcut]]\nkeys = \"Ctrl+Alt+Shift+Super+Page_Down\"\nrun = \"{}\"\n",
        "some-program --with-an-option ".repeat(20).trim()
    );
    let fake = Fake::with(&profile, &["desktop"]);
    if let Some(key) = &mut fake.world().git.key {
        key.made_by_doma = false;
        key.path = format!("~/.ssh/{}", "a-key-with-a-long-name-".repeat(6));
    }
    let mut screen = Screen::new(fake);
    fs::write(
        screen
            .home
            .path()
            .join(format!("{}.txt", "long name ".repeat(20))),
        "x",
    )
    .unwrap();
    for page in ["shortcuts", "git", "storage"] {
        screen.go(page);
        screen.app.wait();
        // Each picture also looks for mistakes in the layout, at every scale.
        screen.picture(&format!("long-{page}"));
    }
}

#[test]
fn a_page_moves_to_a_display_with_small_pixels() {
    let mut screen = Screen::new(Fake::new());
    for page in PAGES {
        screen.app.set_scale(1.0);
        screen.go(page);
        screen.app.wait();
        screen.app.set_scale(1.5);
        screen.picture(&format!("sharp-{page}"));
    }
}

#[test]
fn a_restart_brings_back_the_page_and_the_form() {
    let mut screen = Screen::at(Fake::new(), "doma:settings/shortcuts/add");
    screen.app.type_text("Super+B");
    screen.app.restart();
    screen.app.wait();
    assert_eq!(screen.value("settings.shortcut.keys"), "Super+B");
}

#[test]
fn at_rest_nothing_is_drawn() {
    let mut screen = Screen::at(Fake::new(), "doma:settings/keyboard/num-lock");
    let before = screen.app.counts().frames;
    screen.fake.tell(News::Status);
    screen.fake.tell(News::Changed);
    screen.app.wait();
    screen.app.settle();
    assert_eq!(screen.app.counts().frames, before, "nothing is different");
}

/// The five time zones of the pretended computer.
fn time_zones() -> Screen {
    let mut screen = Screen::at(Fake::new(), "doma:settings/time/zone");
    screen
        .app
        .wait_until("the time zones", |app| app.has("settings.time.zone"));
    screen
}

/// The clock, in Berlin.
fn time() -> Screen {
    let mut screen = time_zones();
    screen.fill("settings.time.find", "berlin");
    screen.press("Return");
    screen.click("settings.sheet.0");
    screen
}

impl Screen {
    /// Not from the internet any more, and the computer has followed.
    fn by_hand(&mut self) {
        self.click("settings.time.automatic");
        assert!(self.profile().contains("automatic-time = false"));
        self.set_automatic(false);
    }

    /// What the session manager does.
    fn set_automatic(&mut self, on: bool) {
        let done = tokio::runtime::Builder::new_current_thread().build();
        let region = self.region.clone();
        done.unwrap().block_on(region.set_automatic(on)).unwrap();
        let role = if on { "label" } else { "text-input" };
        self.app.wait_until("the page to follow", |app| {
            app.node("settings.time.clock").role == role
        });
    }

    /// What the clock says, on the other tab.
    fn clock(&mut self) -> String {
        self.click("settings.sheet.0");
        let time = self.value("settings.time.clock");
        self.click("settings.sheet.1");
        time
    }

    fn clock_was_set(&self) -> Vec<String> {
        let calls = self.region.script().calls();
        let set = calls.iter().filter_map(|c| c.strip_prefix("set-time "));
        set.map(str::to_owned).collect()
    }
}

#[test]
fn a_time_zone_is_found_and_counts_with_return() {
    let mut screen = time_zones();
    assert!(screen.app.node("settings.time.find").focused);
    screen.app.type_text("new y");
    screen.app.settle();
    assert!(screen.app.has("settings.time.zone.America/New_York"));
    assert!(!screen.app.has("settings.time.zone.Asia/Tokyo"));
    screen.press("Return");
    assert!(
        screen
            .profile()
            .contains(r#"time-zone = "America/New_York""#)
    );
    let row = screen.app.node("settings.time.zone.America/New_York");
    assert!(row.selected);
    assert!(
        screen
            .name("settings.time.zone-now")
            .starts_with("New York, ")
    );
    screen.press("Escape");
    assert_eq!(screen.value("settings.time.find"), "");
    assert_eq!(screen.clock(), "08:05");
    screen.click("settings.time.find");
    screen.press("Down");
    assert!(screen.app.node("settings.time.zone").focused);
    // From the field into the list, where nothing is chosen yet.
    screen.fill("settings.time.find", "berl");
    screen.press("Down");
    screen.press("Return");
    assert_eq!(screen.clock(), "14:05");
    screen.click("settings.time.find");
    screen.press("Escape");
    screen.click("settings.time.zone.Asia/Tokyo");
    assert_eq!(screen.clock(), "22:05");
    assert!(screen.fake.sent("build").is_empty());
    screen.fill("settings.time.find", "atlantis");
    assert_eq!(
        screen.name("settings.time.nothing"),
        "Nothing is called “atlantis”"
    );
    screen.picture("time-nothing");
}

#[test]
fn the_clock_is_set_by_hand_with_the_keyboard() {
    let mut screen = time();
    screen.by_hand();
    screen.fill("settings.time.clock", "noon");
    screen.press("Return");
    assert_eq!(
        screen.name("settings.time.clock-problem"),
        "Write it like 14:05"
    );
    screen.picture("time-wrong");
    screen.press("Escape");
    assert_eq!(screen.value("settings.time.clock"), "14:05");
    screen.fill("settings.time.clock", "9");
    // The keyboard goes elsewhere, which is as good as Return.
    screen.press("Tab");
    assert_eq!(screen.clock_was_set(), ["2026-12-24T08:00:00Z"]);
    // Summer time, in the list too.
    screen.choose("settings.time.month", "settings.time.month.july");
    screen.click("settings.time.day.2026-07-03");
    assert_eq!(screen.clock_was_set()[1..], ["2026-07-03T07:00:00Z"]);
    screen.click("settings.sheet.1");
    screen.app.wait_until("the difference of that day", |app| {
        let berlin = app.node("settings.time.zone.Europe/Berlin").value;
        berlin.as_deref() == Some("UTC+2")
    });
    screen.click("settings.sheet.0");
    screen.set_automatic(true);
    assert!(screen.app.node("settings.time.day.2026-07-03").disabled);
}

#[test]
fn a_day_in_the_calendar_and_the_round_clock() {
    let mut screen = time();
    screen.picture("time");
    assert!(screen.app.node("settings.time.day.2026-12-25").disabled);
    screen.by_hand();
    screen.picture("time-by-hand");
    screen.click("settings.time.day.2026-12-25");
    assert_eq!(screen.clock_was_set(), ["2026-12-25T13:05:00Z"]);
    assert!(screen.app.node("settings.time.day.2026-12-25").selected);
    screen.press("PageDown");
    screen.press("Right");
    assert!(screen.app.node("settings.time.day.2027-01-26").focused);
    assert_eq!(screen.value("settings.time.month"), "January");
    screen.picture("time-january");
    assert_eq!(screen.clock_was_set().len(), 1);
    screen.press("Space");
    assert_eq!(screen.clock_was_set()[1..], ["2027-01-26T13:05:00Z"]);
    screen.choose("settings.time.month", "settings.time.month.march");
    assert!(screen.app.has("settings.time.day.2027-03-31"));
    screen.fill("settings.time.clock", "18:20");
    screen.press("Return");
    assert_eq!(screen.clock_was_set()[2..], ["2027-01-26T17:20:00Z"]);
    assert_eq!(screen.name("settings.time.dial"), "18:20");
}

#[test]
fn the_list_of_time_zones_has_room_at_every_scale() {
    let mut screen = time_zones();
    for scale in [1.0, 1.25, 1.5, 2.0] {
        screen.app.set_scale(scale);
        screen.picture(&format!("time-zones-{scale}"));
        let list = screen.app.node("settings.time.zone").bounds;
        assert!(list.height >= 140.0, "{scale}: {list:?}");
    }
}

/// The page Tailscale, and whether it is on in the profile.
fn tailscale(tailscale: FakeTailscale, on: bool) -> Screen {
    let profile = PROFILE.replace("[services]\n", &format!("[services]\ntailscale = {on}\n"));
    let fake = Fake::with(&profile, &["desktop", "thinkpad"]);
    Screen::with(fake, "doma:settings/tailscale", tailscale)
}

#[test]
fn tailscale_is_complete_in_every_state() {
    use doma_bus::types::{Pending, PendingState};
    let pending = |state| Pending {
        difference: Difference {
            key: "services.tailscale".into(),
            text: "Tailscale on".into(),
            activation: Activation::Rebuild,
            sensitive: false,
            computers: vec![],
        },
        state,
        snapshot: None,
        error: None,
        log: None,
    };
    let with = |state: &str| {
        let network = match state {
            "off" | "not-active" | "silent" => FakeTailscale::absent(),
            "signed-out" | "own-server" | "browser" | "approval" => FakeTailscale::signed_out(),
            _ => FakeTailscale::new(),
        };
        let change = |change: fn(&mut TailscaleState)| network.change(change);
        match state {
            "approval" => change(|state| state.status = Status::Approval),
            "expired" => network.expire(),
            "disconnected" => change(|state| state.status = Status::Off),
            "alone" => change(|state| state.devices.clear()),
            "exit-gone" => network.online("n-harbor", false),
            "long" => change(|state| {
                for device in &mut state.devices {
                    device.name = format!(
                        "{}-with-a-name-that-goes-on-and-on-and-on-and-on",
                        device.name
                    );
                }
            }),
            _ => {}
        }
        tailscale(network, state != "off")
    };
    for state in [
        "connected",
        "off",
        "not-active",
        "silent",
        "signed-out",
        "own-server",
        "browser",
        "approval",
        "expired",
        "disconnected",
        "alone",
        "exit",
        "exit-gone",
        "offer",
        "offer-for-nobody",
        "long",
    ] {
        let mut screen = with(state);
        match state {
            "not-active" => {
                screen.fake.world().status.pending = vec![pending(PendingState::Built)];
                screen.fake.tell(News::Status);
                screen.app.wait();
            }
            "silent" => screen.app.pass(Duration::from_secs(11)),
            "own-server" => screen.click("settings.tailscale.own-server"),
            "long" => {
                let id = "settings.tailscale.device.harbor-with-a-name-that-goes-on-and-on-and-on-and-on";
                screen.click(id);
            }
            "browser" => screen.click("settings.tailscale.sign-in"),
            "offer" => {
                screen.click("settings.sheet.1");
                screen.click("settings.tailscale.offer");
            }
            "offer-for-nobody" => {
                screen.click("settings.sheet.1");
                screen.tailscale.change(|state| {
                    state.offer = Offer::Yes;
                    state.incoming = false;
                });
                screen.app.wait();
            }
            "exit" | "exit-gone" => {
                let tailscale = screen.tailscale.clone();
                tailscale.change(|state| {
                    state.exit = Some(Exit {
                        id: "n-harbor".into(),
                        name: "harbor".into(),
                        works: false,
                    });
                });
                screen.app.wait();
                screen.click("settings.tailscale.device.harbor");
            }
            _ => {}
        }
        // Each picture also looks for mistakes in the layout, at every scale.
        screen.picture(&format!("tailscale-{state}"));
    }
}

#[test]
fn tailscale_from_signing_in_to_signing_out() {
    let mut screen = tailscale(FakeTailscale::signed_out(), true);
    // The button with the dark frame gets the key.
    screen.press("Return");
    assert_eq!(screen.kept.lock().unwrap().pages.len(), 1);
    let address = screen.value("settings.tailscale.page");
    assert!(address.starts_with("https://"), "{address}");
    screen.click("settings.tailscale.copy-page");
    assert_eq!(*screen.app.clipboard(), address);
    screen.tailscale.signed_in();
    screen.app.wait_until("the devices", |app| {
        app.has("settings.tailscale.device.desktop")
    });

    screen.click("settings.tailscale.disconnect");
    assert!(!screen.app.has("settings.tailscale.device.desktop"));
    assert!(screen.app.node("settings.tailscale.connect").focused);
    screen.press("Space");
    assert!(screen.app.node("settings.tailscale.disconnect").focused);
    screen.click("settings.sheet.1");
    screen.click("settings.tailscale.offer");
    screen.click("settings.tailscale.offer.allow");
    let pages = screen.kept.lock().unwrap().pages.clone();
    assert_eq!(
        pages.last().unwrap(),
        "https://login.tailscale.com/admin/machines"
    );
    screen.click("settings.sheet.0");
    screen.click("settings.tailscale.sign-out");
    screen.app.settle();
    // Whoever only presses Return stays.
    screen.press("Return");
    assert!(screen.app.has("settings.tailscale.device.desktop"));
    screen.click("settings.tailscale.sign-out");
    screen.click("settings.tailscale.question.yes");
    assert!(screen.app.has("settings.tailscale.sign-in"));
}

#[test]
fn a_device_of_tailscale_with_the_keyboard_and_with_a_right_click() {
    let mut screen = tailscale(FakeTailscale::new(), true);
    screen.click("settings.tailscale.device.desktop");
    screen.press("Return");
    assert_eq!(screen.fake.sent("open").len(), 1, "a terminal");
    screen.press("Right");
    screen.press("Down");
    let harbor = "settings.tailscale.device.harbor";
    screen.app.right_click(harbor);
    screen.click("settings.tailscale.copy-address.menu");
    assert_eq!(screen.app.clipboard(), "100.92.14.5");
    screen.app.right_click(harbor);
    screen.click("settings.tailscale.use-exit-node.menu");
    let used = |screen: &Screen| screen.tailscale.state().borrow().exit.clone();
    assert_eq!(used(&screen).unwrap().name, "harbor");
    screen.click("settings.sheet.1");
    assert!(screen.app.node("settings.tailscale.offer").disabled);
    screen.click("settings.sheet.0");
    screen.click("settings.tailscale.use-exit-node");
    assert_eq!(used(&screen), None);
    // One that leaves the network has no icon any more, but still a way out.
    screen.app.right_click(harbor);
    screen.click("settings.tailscale.use-exit-node.menu");
    let gone = |state: &mut TailscaleState| state.devices.retain(|one| one.name != "harbor");
    screen.tailscale.change(gone);
    screen.app.wait_until("the way out", |app| {
        app.has("settings.tailscale.no-exit-node")
    });
    screen.picture("tailscale-exit-lost");
    screen.click("settings.tailscale.no-exit-node");
    assert_eq!(used(&screen), None);
    screen.click("settings.sheet.1");
    screen.click("settings.tailscale.incoming");
    assert!(screen.profile().contains("tailscale-incoming = false"));
}

#[test]
fn automatic_changes_are_independent_and_start_on() {
    let mut screen = Screen::at(Fake::new(), "doma:settings/git");
    screen.click("settings.sheet.1");
    screen.pictures("automatic-changes");
    screen.click("changes.auto-commit");
    let setup = || screen.fake.world().profile.setup(None).unwrap().changes;
    assert!(!setup().auto_commit && setup().auto_push && !setup().automatic);
    screen.click("changes.auto-push");
    screen.click("changes.auto-commit");
    let choices = screen.fake.world().profile.setup(None).unwrap().changes;
    assert!(choices.auto_commit && !choices.auto_push && !choices.automatic);
}

#[test]
fn git_author_changes_together_and_leaves_the_ssh_key_alone() {
    let mut screen = Screen::at(Fake::new(), "doma:settings/git");
    let key = screen.name("settings.git.key");
    screen.click("settings.git.author");
    screen.fill("author.name", "Mira Vale");
    screen.fill("author.email", "mira@example.org");
    screen.click("author.cancel");
    assert!(screen.fake.world().author.missing());
    screen.click("settings.git.author");
    screen.fill("author.name", "Mira Vale");
    screen.fill("author.email", "12345678+miravale@users.noreply.github.com");
    screen.click("author.save");
    assert_eq!(screen.name("settings.git.name"), "Mira Vale");
    assert_eq!(
        screen.name("settings.git.email"),
        "12345678+miravale@users.noreply.github.com"
    );
    screen.picture("git-author-settings");
    screen.click("settings.git.author");
    assert_eq!(screen.value("author.name"), "Mira Vale");
    screen.fill("author.email", "mira@example.org");
    screen.click("author.save");
    assert_eq!(screen.name("settings.git.email"), "mira@example.org");
    assert_eq!(screen.name("settings.git.key"), key);
    assert!(screen.fake.sent("choose_git_key").is_empty());
}
