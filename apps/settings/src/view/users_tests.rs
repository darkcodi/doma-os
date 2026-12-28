//! Clicks and keys through Users and Passwords, with an account that is made up. The real way of a password is in the tests of
//! `doma-lock`.

use super::tests::Screen;
use crate::pages::users::FindWays;
use crate::testing::{Fake, PROFILE};
use doma_lock::change::{Verdict, Ways};
use doma_lock::secret::Secret;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};

const PAGE: &str = "doma:settings/users";

/// The account of whoever sits here. The password is `amber`.
pub struct Account {
    pub password: String,
    /// What the next start would ask for.
    pub stored: String,
    /// The system takes no other one, and says why.
    pub refuses: Option<&'static str>,
    pub full: bool,
    /// The passwords of apps still open only with the old one.
    pub behind: bool,
    /// The disk waits until the test says so.
    gate: Option<Receiver<()>>,
}

impl Default for Account {
    fn default() -> Account {
        Account {
            password: "amber".into(),
            stored: "amber".into(),
            refuses: None,
            full: false,
            behind: false,
            gate: None,
        }
    }
}

#[derive(Clone, Default)]
pub struct Shared(Arc<Mutex<Account>>);

impl Shared {
    pub fn ways(&self) -> FindWays {
        let shared = self.clone();
        Arc::new(move || Ok(Box::new(shared.clone())))
    }

    pub fn with<T>(&self, run: impl FnOnce(&mut Account) -> T) -> T {
        run(&mut self.0.lock().unwrap())
    }

    /// From now on, the disk waits for this.
    fn hold(&self) -> Sender<()> {
        let (go, gate) = channel();
        self.with(|account| account.gate = Some(gate));
        go
    }
}

impl Ways for Shared {
    fn check(&mut self, password: &Secret) -> Verdict {
        match self.with(|account| account.password == password.expose()) {
            true => Verdict::Yes,
            false => Verdict::No,
        }
    }

    fn swap(&mut self, _: &Secret, new: &Secret) -> Result<(), String> {
        self.with(|account| match account.refuses {
            Some(why) => Err(why.into()),
            None => {
                account.password = new.expose().into();
                Ok(())
            }
        })
    }

    fn store(&mut self) -> Result<(), String> {
        if let Some(gate) = self.with(|account| account.gate.take()) {
            let _ = gate.recv();
        }
        self.with(|account| match account.full {
            true => Err("The disk is full.".into()),
            false => {
                account.stored.clone_from(&account.password);
                Ok(())
            }
        })
    }

    fn followed(&mut self) -> bool {
        self.with(|account| !account.behind)
    }
}

fn users(profile: &str, computers: &[&str]) -> Screen {
    Screen::at(Fake::with(profile, computers), PAGE)
}

fn with_account() -> String {
    format!(
        "{PROFILE}\n[account]\nname = \"ana\"\nfull-name = \"Ana Sommer\"\npicture = \"sailing-boat\"\n"
    )
}

fn ana() -> Screen {
    users(&with_account(), &["thinkpad"])
}

impl Screen {
    fn open_password(&mut self) {
        self.click("settings.users.password");
        assert!(self.app.node("settings.users.old").focused);
    }

    /// Types all three as a person does, and waits until the computer has answered.
    fn types(&mut self, old: &str, new: &str, again: &str) {
        for text in [old, new, again] {
            self.app.type_text(text);
            self.app.press("Tab");
        }
        self.app.click("settings.users.ok");
        self.app
            .wait_until("the end", |app| !app.has("settings.users.step"));
    }

    fn balloon(&self) -> Option<String> {
        self.app
            .has("settings.users.wrong")
            .then(|| self.name("settings.users.wrong"))
    }

    fn ended(&self) -> String {
        format!(
            "{} {}",
            self.name("settings.users.ended"),
            self.name("settings.users.ended.more")
        )
    }
}

#[test]
fn the_window_shows_who_sits_here() {
    let mut screen = ana();
    assert_eq!(screen.value("settings.users.name"), "Ana Sommer");
    assert_eq!(screen.name("settings.users.account"), "ana");
    assert_eq!(screen.name("settings.users.face"), "Sailing boat");
    assert_eq!(screen.name("settings.users.of"), "Password for Ana Sommer");
    for scale in [1.0, 1.5, 2.0] {
        screen.app.set_scale(scale);
        screen.picture(&format!("users-{scale}"));
    }
}

#[test]
fn a_name_counts_when_the_keyboard_leaves_the_field() {
    let mut screen = ana();
    screen.fill("settings.users.name", "  Ana Li ");
    assert!(!screen.profile().contains("Ana Li"));
    screen.press("Tab");
    assert!(screen.profile().contains("full-name = \"Ana Li\"\n"));
    assert_eq!(screen.name("settings.users.of"), "Password for Ana Li");

    // `Esc` takes back what was typed, and the window stays.
    screen.fill("settings.users.name", "Someone");
    screen.press("Escape");
    assert_eq!(screen.value("settings.users.name"), "Ana Li");

    // Without a name, it is the account.
    screen.fill("settings.users.name", " ");
    screen.press("Return");
    assert!(!screen.profile().contains("full-name"));
    assert_eq!(screen.name("settings.users.of"), "Password for ana");

    // A name that the list of accounts can't hold is refused, and the page says why.
    screen.fill("settings.users.name", "a:b");
    screen.press("Return");
    assert!(screen.app.has("settings.trouble"));
    assert!(!screen.profile().contains("a:b"));

    // What was typed counts, too, if the window closes.
    screen.fill("settings.users.name", "Ana");
    screen.app.close("users");
    screen.app.wait();
    assert!(screen.profile().contains("full-name = \"Ana\"\n"));
}

#[test]
fn an_account_that_the_profile_doesnt_have_gets_into_it() {
    let mut screen = users(PROFILE, &["thinkpad"]);
    assert_eq!(screen.name("settings.users.face"), "No picture");
    screen.picture("users-new");
    screen.fill("settings.users.name", "Ana");
    screen.press("Return");
    let profile = screen.profile();
    assert!(profile.contains("name = \"ana\"") && profile.contains("full-name = \"Ana\""));
}

#[test]
fn a_picture_is_chosen_with_the_mouse_and_with_the_keyboard() {
    let mut screen = ana();
    screen.click("settings.users.picture");
    assert!(
        screen
            .app
            .node("settings.users.picture.sailing-boat")
            .focused
    );
    for scale in [2.0, 1.5, 1.0] {
        screen.app.set_scale(scale);
        screen.picture(&format!("users-pictures-{scale}"));
    }
    screen.click("settings.users.picture.rocket");
    assert!(screen.profile().contains("picture = \"rocket\""));
    for (key, name) in [
        ("Down", "balloon"),
        ("Right", "balloon"),
        ("Left", "lighthouse"),
        ("Up", "flower"),
        ("Home", "sailing-boat"),
        ("Up", "sailing-boat"),
        ("Right", "cat"),
    ] {
        screen.press(key);
        let says = format!("picture = \"{name}\"");
        assert!(screen.profile().contains(&says), "{key}");
        let id = format!("settings.users.picture.{name}");
        assert!(screen.app.node(&id).focused, "{key}");
    }
    screen.press("Escape");
    assert!(!screen.app.has("settings.users.picture.cat"));
    assert_eq!(screen.name("settings.users.face"), "Cat");
}

#[test]
fn a_password_changes_and_the_window_says_when_it_lasts() {
    let mut screen = ana();
    screen.app.set_keyboard_layouts(&["English (US)", "German"]);
    screen.open_password();
    assert!(screen.app.node("settings.users.ok").disabled);
    screen.app.type_text("amber");
    screen.press("Tab");
    screen.app.type_text("correct horse");
    assert_eq!(screen.name("settings.users.good.words"), "Hard to guess");
    screen.press("Tab");
    screen.app.type_text("correct horse");
    screen.app.set_keyboard(true, 0);
    assert_eq!(screen.name("settings.users.caps-lock"), "Caps Lock is on");
    assert_eq!(screen.name("settings.users.keyboard"), "English (US)");
    // Nobody who asks for the controls of the window gets one, until the tick is there.
    let tree = |screen: &Screen| format!("{:?}", screen.app.tree());
    assert!(!tree(&screen).contains("horse") && !tree(&screen).contains("amber"));
    for scale in [2.0, 1.5, 1.0] {
        screen.app.set_scale(scale);
        screen.picture(&format!("users-password-{scale}"));
    }
    screen.click("settings.users.show");
    assert!(tree(&screen).contains("horse"));
    screen.picture("users-password-shown");
    screen.click("settings.users.show");
    assert!(!tree(&screen).contains("horse"));

    // Until the disk has it, both have to be remembered, and the window stays.
    let go = screen.account.hold();
    screen.app.click("settings.users.ok");
    screen.app.wait_until("the disk", |app| {
        app.has("settings.users.step")
            && app.node("settings.users.step").name.starts_with("Storing")
    });
    assert!(screen.name("settings.users.step").contains("remember both"));
    screen.picture("users-password-storing");
    screen.app.close("users.password");
    screen.app.close("users");
    assert!(screen.app.node("settings.users.cancel").disabled);
    assert_eq!(screen.account.with(|a| a.stored.clone()), "amber");
    go.send(()).unwrap();
    screen
        .app
        .wait_until("the end", |app| app.has("settings.users.ended"));
    assert_eq!(
        screen.ended(),
        "Your password is changed. Doma has tried it, and it signs you in. It is stored for the next start, too."
    );
    assert_eq!(screen.account.with(|a| a.stored.clone()), "correct horse");
    screen.picture("users-password-done");
    screen.press("Return");
    assert!(!screen.app.has("settings.users.ended"));
    assert!(!screen.profile().contains("horse"));
}

#[test]
fn what_is_wrong_says_so_below_its_field() {
    let mut screen = ana();
    screen.open_password();
    screen.types("ember", "correct horse", "correct horse");
    assert_eq!(
        screen.balloon().as_deref(),
        Some("The old password isn't right")
    );
    assert!(screen.app.node("settings.users.old").focused);
    for scale in [2.0, 1.5, 1.0] {
        screen.app.set_scale(scale);
        screen.picture(&format!("users-password-wrong-{scale}"));
    }
    assert_eq!(screen.account.with(|a| a.password.clone()), "amber");
    // Only the old one has to be typed again.
    screen.app.type_text("amber");
    assert_eq!(screen.balloon(), None);
    screen.app.press("Return");
    screen
        .app
        .wait_until("the end", |app| app.has("settings.users.ended"));
    assert_eq!(screen.account.with(|a| a.password.clone()), "correct horse");
    screen.press("Escape");

    screen.open_password();
    screen.types("correct horse", "blue boat", "blue baot");
    assert_eq!(screen.balloon().as_deref(), Some("That wasn't the same"));
    screen.picture("users-password-different");
    screen.press("Escape");
    // Nothing of it is there the next time.
    screen.open_password();
    assert!(screen.app.node("settings.users.ok").disabled);
}

#[test]
fn a_failure_says_which_password_counts() {
    let mut screen = ana();
    screen
        .account
        .with(|account| account.refuses = Some("You must choose a longer password."));
    screen.open_password();
    screen.types("amber", "ab", "ab");
    let said = screen.ended();
    assert!(
        said.contains("The old one counts.") && said.contains("longer password"),
        "{said}"
    );
    screen.picture("users-password-refused");
    screen.press("Return");

    screen
        .account
        .with(|account| (account.refuses, account.full) = (None, true));
    screen.open_password();
    screen.types("amber", "correct horse", "correct horse");
    let said = screen.ended();
    assert!(
        said.contains("only until the next restart") && said.contains("Remember both"),
        "{said}"
    );
    screen.picture("users-password-not-stored");
    screen.press("Return");

    screen
        .account
        .with(|account| (account.full, account.behind) = (false, true));
    screen.open_password();
    screen.types("correct horse", "blue boat", "blue boat");
    let said = screen.ended();
    assert!(said.contains("may still ask for the old one"), "{said}");
    screen.picture("users-password-behind");
}

#[test]
fn a_new_password_can_be_pasted_once_and_never_copied() {
    let mut screen = ana();
    *screen.app.clipboard() = "correct horse\n".into();
    screen.open_password();
    screen.app.type_text("amber");
    for balloon in [None, Some("Type this one")] {
        screen.press("Tab");
        screen.press("Ctrl+V");
        screen.app.settle();
        assert_eq!(screen.balloon().as_deref(), balloon);
    }
    screen.picture("users-password-pasted");
    // Whoever can't type it couldn't sign in either.
    assert!(screen.app.node("settings.users.ok").disabled);
    screen.app.type_text("correct horse");
    assert_eq!(screen.balloon(), None);
    screen.press("Ctrl+A");
    screen.press("Ctrl+C");
    assert_eq!(screen.app.clipboard(), "correct horse\n");
    screen.app.press("Return");
    screen
        .app
        .wait_until("the end", |app| app.has("settings.users.ended"));
    assert_eq!(screen.account.with(|a| a.password.clone()), "correct horse");
}

#[test]
fn the_name_can_be_another_one_on_this_computer() {
    let mut screen = users(&with_account(), &["desktop", "thinkpad"]);
    screen.choose("settings.scope.users", "settings.scope.here");
    screen.fill("settings.users.name", "Ana at work");
    screen.press("Return");
    assert!(!screen.profile().contains("Ana at work"));
    assert_eq!(screen.value("settings.users.name"), "Ana at work");
    screen.picture("users-only-here");
    screen.click("settings.same-as-others");
    assert_eq!(screen.value("settings.users.name"), "Ana Sommer");
}

// A photo.

/// What reads the pictures of these tests, started by them.
#[test]
fn reads_pictures() {
    doma_picture_reader::testing::reader();
}

/// A made-up photo as a camera would write it, and this wide.
fn photo_of_ana(screen: &Screen, width: u32) {
    let svg = include_str!("../../../../tests/fixtures/photo/home/Pictures/ana-at-the-sea.svg");
    let picture = doma_look::Picture::from_svg(svg, width, width * 2 / 3).unwrap();
    let rgb = image::RgbImage::from_fn(picture.width, picture.height, |x, y| {
        let [red, green, blue, _] = picture.pixels[(y * picture.width + x) as usize];
        image::Rgb([red, green, blue])
    });
    rgb.save(screen.home().join("Pictures/ana.jpg")).unwrap();
}

impl Screen {
    /// Opens the window with the pictures, and the one with the files.
    fn browse(&mut self) {
        doma_picture_reader::testing::read_here("view::users_tests::reads_pictures");
        if !self.app.has("settings.users.photo.browse") {
            self.click("settings.users.picture");
        }
        self.click("settings.users.photo.browse");
    }

    fn select_file(&mut self, name: &str) {
        self.click(&format!("settings.chooser.item.{name}"));
    }

    fn has_photo(&self) -> bool {
        let place = doma_profile::PHOTO;
        self.fake.world().profile.root().join(place).is_file()
    }
}

#[test]
fn a_photo_is_chosen_and_a_drawing_takes_it_out() {
    let mut screen = ana();
    photo_of_ana(&screen, 1800);
    screen.browse();
    assert_eq!(screen.value("settings.users.photo.preview"), "none");
    // It shows before it is taken.
    screen.select_file("ana.jpg");
    assert_eq!(screen.value("settings.users.photo.preview"), "shows");
    assert!(!screen.has_photo());
    screen.pictures("users-photo-files");

    // The last click.
    screen.click("settings.chooser.choose");
    assert!(!screen.app.has("settings.chooser.choose") && screen.has_photo());
    assert_eq!(screen.value("settings.users.photo"), "chosen");
    // The drawing stays in the settings, for an older Doma, and is no longer the chosen one.
    assert!(screen.profile().contains("picture = \"sailing-boat\""));
    let drawing = screen.app.node("settings.users.picture.sailing-boat");
    assert_ne!(drawing.checked, Some(true));
    screen.pictures("users-pictures-with-a-photo");
    screen.press("Escape");
    assert_eq!(screen.name("settings.users.face"), "Photo");
    screen.pictures("users-with-a-photo");

    // Another window finds it in the profile.
    let mut again = Screen::at(screen.fake.clone(), PAGE);
    assert_eq!(again.name("settings.users.face"), "Photo");
    // The same drawing as before is a choice, too.
    again.click("settings.users.picture");
    assert!(again.app.has("settings.users.photo.goes"));
    again.click("settings.users.picture.sailing-boat");
    assert!(!again.has_photo() && !again.app.has("settings.users.photo.goes"));
    assert_eq!(again.value("settings.users.photo"), "none");
    again.press("Escape");
    assert_eq!(again.name("settings.users.face"), "Sailing boat");
}

#[test]
fn a_photo_is_chosen_without_a_mouse_and_before_it_shows() {
    let mut screen = ana();
    std::fs::remove_file(screen.home().join("Pictures/family.jpg")).unwrap();
    photo_of_ana(&screen, 600);
    screen.browse();
    // Nobody has to wait for the small one beside the list.
    screen.app.press("Down");
    screen.press("Return");
    assert!(screen.has_photo() && !screen.app.has("settings.chooser.choose"));
}

#[test]
fn a_photo_that_cant_be_read_says_why_where_it_was_chosen() {
    let mut screen = ana();
    photo_of_ana(&screen, 60);
    screen.browse();
    // Ten bytes that are nothing.
    screen.select_file("family.jpg");
    let note = screen.name("settings.chooser.note");
    assert!(note.ends_with('.') && note.contains("picture"), "{note}");
    assert_eq!(screen.value("settings.users.photo.preview"), "none");
    screen.pictures("users-photo-broken");
    screen.click("settings.chooser.choose");
    assert_eq!(screen.name("settings.chooser.note"), note);
    // Another one is fine.
    screen.select_file("ana.jpg");
    assert!(!screen.app.has("settings.chooser.note"));
    assert_eq!(screen.value("settings.users.photo.preview"), "shows");
    screen.press("Escape");
    assert!(!screen.app.has("settings.chooser.choose") && !screen.has_photo());
}

#[test]
fn a_photo_can_be_only_on_this_computer() {
    let mut screen = users(&with_account(), &["desktop", "thinkpad"]);
    photo_of_ana(&screen, 300);
    screen.choose("settings.scope.users", "settings.scope.here");
    screen.browse();
    screen.select_file("ana.jpg");
    screen.click("settings.chooser.choose");
    let own = doma_profile::photo_place(Some("desktop"));
    let root = screen.fake.world().profile.root().to_owned();
    assert!(!screen.has_photo() && root.join(&own).is_file());
    screen.press("Escape");
    // The others get it, too.
    screen.choose("settings.scope.users", "settings.scope.all");
    assert!(screen.has_photo() && !root.join(&own).exists());
    assert_eq!(screen.name("settings.users.face"), "Photo");
}
