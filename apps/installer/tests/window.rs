//! The window itself: clicked, typed into and looked at, without a compositor.
//!
//! `DOMA_PICTURES=/some/folder cargo test -p doma-installer-app --test window` leaves a picture of every state there.

use doma_installer_app::engine::*;
use doma_installer_app::fake::{self, FakeComputer, Script};
use doma_installer_app::ids;
use doma_installer_app::networks::Networks;
use doma_installer_app::view::{APP, Installer};
use doma_platform::network::Network;
use doma_toolkit::{Harness, WindowSpec};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

type App = Harness<Installer>;

fn quick(name: &str) -> Script {
    Script {
        pace: Duration::ZERO,
        ..fake::scenario(name).expect("a scenario")
    }
}

fn open(script: Script) -> (App, Arc<FakeComputer>) {
    open_with(
        script,
        Networks::new(|| async { Some(Arc::new(fake::networks()) as Arc<dyn Network>) }),
    )
}

fn open_with(script: Script, network: Networks) -> (App, Arc<FakeComputer>) {
    let computer = Arc::new(FakeComputer::new(script));
    let engine = computer.clone();
    let app = Harness::new(APP, move |start, cx| {
        Installer::new(engine.clone(), network.clone(), start, cx)
    });
    (app, computer)
}

fn look(app: &mut App, name: &str) {
    let windows: Vec<String> = app
        .windows()
        .iter()
        .map(|spec: &&WindowSpec| spec.key.clone())
        .collect();
    for window in windows {
        assert!(
            app.repaint(&window).1 <= 2,
            "{name}: something changed in {window} without being drawn"
        );
    }
    if let Some(folder) = std::env::var_os("DOMA_PICTURES") {
        app.save_picture(PathBuf::from(folder).join(format!("{name}.png")))
            .unwrap();
    }
}

fn fill(app: &mut App, id: &str, text: &str) {
    app.click(id);
    app.press("Ctrl+A");
    app.type_text(text);
}

fn passwords(app: &mut App) {
    fill(app, ids::ACCOUNT_PASSWORD, "ship ahoy");
    fill(app, ids::ACCOUNT_REPEAT, "ship ahoy");
}

fn to_the_disks(app: &mut App) {
    app.wait();
    app.click(ids::NEXT);
    app.click(ids::NEXT);
    if app.has(ids::ACCOUNT_FULL_NAME) {
        fill(app, ids::ACCOUNT_FULL_NAME, "Ana Lindqvist");
    }
    passwords(app);
    app.click(ids::NEXT);
    app.wait();
    app.click(ids::NEXT);
}

#[test]
fn a_whole_installation_by_mouse() {
    let (mut app, computer) = open(quick("offline"));
    app.wait();
    assert_eq!(app.node(ids::STATUS).name, "No disk has been changed.");
    look(&mut app, "01-desktop");
    app.click(ids::NEXT);
    look(&mut app, "02-computer");
    app.click(&ids::app("blender"));
    app.click(ids::NEXT);
    look(&mut app, "03-account");
    assert!(app.node(ids::NEXT).disabled);
    fill(&mut app, ids::ACCOUNT_FULL_NAME, "Ana Lindqvist");
    assert_eq!(app.node(ids::ACCOUNT_LOGIN).value.as_deref(), Some("ana"));
    passwords(&mut app);
    look(&mut app, "04-account-typed");
    app.click(ids::NEXT);
    app.wait();
    look(&mut app, "05-hardware");
    app.click(ids::NEXT);
    look(&mut app, "06-drive");
    app.click(ids::NEXT);
    look(&mut app, "07-disk");
    assert!(app.node(ids::NEXT).disabled);
    app.click(&ids::disk(0));
    app.wait();
    look(&mut app, "08-disk-plan");
    // The two bars say in words what they show.
    let now = app.node(ids::DISK_NOW).name;
    assert!(now.contains("Windows") && now.contains("Free"), "{now}");
    let afterwards = app.node(ids::DISK_PLAN).name;
    assert!(afterwards.contains("Doma") && !afterwards.contains("Windows"));
    app.click(ids::NEXT);
    look(&mut app, "09-confirm");
    assert!(app.node(ids::CONFIRM_INSTALL).disabled);
    fill(&mut app, ids::CONFIRM_PASSPHRASE, "hunter2");
    look(&mut app, "10-confirm-weak");
    fill(
        &mut app,
        ids::CONFIRM_PASSPHRASE,
        "correct horse battery staple",
    );
    fill(
        &mut app,
        ids::CONFIRM_REPEAT,
        "correct horse battery staple",
    );
    look(&mut app, "11-confirm-typed");
    app.click(ids::CONFIRM_INSTALL);
    look(&mut app, "12-question");
    assert!(
        app.node("installer.question.question")
            .name
            .contains("Samsung SSD 980")
    );
    assert!(computer.written.lock().unwrap().is_empty());
    app.click(ids::QUESTION_YES);
    app.wait();
    look(&mut app, "13-done");
    assert_eq!(app.node("installer.done").value.as_deref(), Some("done"));
    assert_eq!(
        *computer.written.lock().unwrap(),
        [fake::disks()[0].id.clone()]
    );
    assert!(!app.node(ids::CANCEL).disabled);
    app.click(ids::RESTART);
    app.wait();
    assert_eq!(
        computer.calls.lock().unwrap().last().map(String::as_str),
        Some("restart")
    );
}

#[test]
fn a_whole_installation_by_keyboard() {
    let (mut app, computer) = open(quick("offline"));
    app.wait();
    app.press("Return");
    app.press("Return"); // the name is filled in already
    app.type_text("Ana");
    app.press("Tab");
    app.press("Tab");
    app.type_text("ship ahoy");
    app.press("Tab");
    app.type_text("ship ahoy");
    app.press("Return");
    app.wait();
    app.press("Return");
    app.press("Return");
    // The list of disks has the keyboard.
    app.press("Down");
    app.wait();
    app.press("Return");
    app.type_text("correct horse battery staple");
    app.press("Tab");
    app.type_text("correct horse battery staple");
    app.press("Return");
    assert!(app.has(ids::QUESTION));
    // `Return` alone never erases anything.
    app.press("Return");
    assert!(!app.has(ids::QUESTION) && computer.written.lock().unwrap().is_empty());
    app.click(ids::CONFIRM_INSTALL);
    app.press("Shift+Tab");
    app.press("Space");
    app.wait();
    assert!(app.has("installer.done"));
}

#[test]
fn moving_to_a_new_laptop() {
    let (mut app, _) = open(quick("moving"));
    app.wait();
    look(&mut app, "20-files");
    assert!(app.node(ids::NEXT).disabled);
    fill(&mut app, ids::FILES_PASSPHRASE, "wrong");
    app.press("Return");
    app.wait();
    assert!(app.node(ids::FILES_PASSPHRASE).focused);
    app.click(ids::FILES_OPEN);
    app.wait();
    look(&mut app, "21-wrong-passphrase");
    assert!(
        app.node(ids::FILES_STATE)
            .name
            .contains("isn't the passphrase")
    );
    // The keyboard is where it was, although the button had it in the meantime.
    app.press("Ctrl+A");
    app.type_text(fake::FILES_PASSPHRASE);
    app.press("Return");
    app.wait();
    look(&mut app, "22-files-open");
    app.click(ids::NEXT);
    look(&mut app, "23-which-computer");
    app.click(&ids::computer("desktop"));
    look(&mut app, "24-known-computer");
    app.click(ids::NEXT);
    look(&mut app, "25-known-account");
    passwords(&mut app);
    app.click(ids::NEXT);
    app.wait();
    app.click(ids::NEXT);
    look(&mut app, "26-secrets");
    fill(&mut app, ids::SECRETS_KEY, "harbor lamp");
    app.press("Return");
    app.wait();
    look(&mut app, "26-wrong-key");
    app.press("Ctrl+A");
    app.type_text(fake::RECOVERY_KEY);
    app.press("Ctrl+A");
    app.press("Delete");
    assert!(app.node(ids::SECRETS_KEY).focused);
    app.click(ids::NEXT);
    app.click(&ids::disk(0));
    app.wait();
    app.click(ids::NEXT);
    app.click(ids::CONFIRM_ENCRYPT);
    app.wait();
    look(&mut app, "27-unencrypted");
    app.click(ids::CONFIRM_INSTALL);
    app.click(ids::QUESTION_YES);
    app.wait();
    look(&mut app, "28-done-with-code");
    assert_eq!(app.node(ids::CODE).value.as_deref(), Some("4821 0937 5566"));
    assert!(app.has(ids::NOTES));
}

#[test]
fn from_the_owners_repository() {
    let mut script = quick("repository");
    let unknown = Trouble::new(
        TroubleKind::UnknownKey,
        "codeberg.org doesn't know this key yet.",
        "Add it to your account there, then connect again.",
    );
    script.refuse.insert("versions", [unknown].into());
    let (mut app, _) = open(script);
    app.wait();
    app.click(ids::SOURCE_REPOSITORY);
    app.wait();
    look(&mut app, "30-own-desktop");
    app.click(ids::NEXT);
    app.wait_until("the networks", |app| app.has(ids::NETWORK_LIST));
    let atelier = |app: &App| {
        let list = app.node(ids::NETWORK_LIST);
        list.children
            .iter()
            .find(|row| row.name == "Atelier")
            .map(|row| row.id.clone())
            .expect("Atelier")
    };
    let id = atelier(&app);
    app.click(&id);
    look(&mut app, "31-network");
    fill(&mut app, ids::NETWORK_PASSWORD, "not this one");
    app.press("Return");
    app.wait();
    look(&mut app, "32-wrong-wifi-password");
    fill(&mut app, ids::NETWORK_PASSWORD, fake::WIFI_PASSWORD);
    app.click(ids::NETWORK_JOIN);
    app.wait_until("a connection", |app| {
        app.node(ids::NETWORK_STATE).value.as_deref() == Some("online")
    });
    look(&mut app, "33-connected");
    app.click(ids::NEXT);
    app.wait();
    look(&mut app, "34-repository");
    app.click(ids::REPOSITORY_COPY_KEY);
    assert_eq!(app.clipboard().as_str(), fake::GIT_KEY);
    fill(
        &mut app,
        ids::REPOSITORY_ADDRESS,
        "git@codeberg.org:studio/doma-profile.git",
    );
    app.press("Return");
    app.wait();
    look(&mut app, "35-unknown-key");
    assert!(
        app.node(ids::REPOSITORY_STATE)
            .name
            .contains("doesn't know this key")
    );
    app.click(ids::REPOSITORY_CONNECT);
    app.wait();
    look(&mut app, "36-versions");
    app.click(ids::NEXT);
    look(&mut app, "37-computer");
    app.click(ids::NEXT);
    passwords(&mut app);
    app.click(ids::NEXT);
    app.wait();
    app.click(ids::NEXT);
    look(&mut app, "38-push");
    app.click(ids::NEXT);
    app.click(&ids::disk(0));
    app.wait();
    app.click(ids::NEXT);
    look(&mut app, "39-confirm-push");
    assert!(
        app.node(ids::CONFIRM_PUSH)
            .name
            .contains("Add thinkpad-t460s")
    );
}

#[test]
fn what_stands_in_the_way() {
    let (mut app, _) = open(quick("secure-boot"));
    app.wait();
    look(&mut app, "40-notice");
    app.click(ids::NOTICE_SHOW);
    look(&mut app, "40-shown");
    assert!(app.has(&ids::hardware("secure-boot")));
    app.click(ids::BACK);
    app.click(ids::NEXT);
    app.click(ids::NEXT);
    fill(&mut app, ids::ACCOUNT_FULL_NAME, "Ana");
    passwords(&mut app);
    app.click(ids::NEXT);
    app.wait();
    look(&mut app, "41-secure-boot");
    assert_eq!(
        app.node(&ids::hardware("secure-boot")).value.as_deref(),
        Some("stops")
    );
    assert!(app.node(ids::NEXT).disabled);

    let (mut app, _) = open(quick("no-disk"));
    to_the_disks(&mut app);
    app.click(ids::NEXT);
    look(&mut app, "42-no-disk");
    app.click(&ids::disk(0));
    assert!(app.node(ids::NEXT).disabled);

    let (mut app, _) = open(quick("damaged"));
    to_the_disks(&mut app);
    look(&mut app, "43-damaged");
    app.click(ids::DRIVE_AGAIN);
    app.wait();
    assert_eq!(app.node(ids::DRIVE_STATE).value.as_deref(), Some("ready"));
}

fn to_the_end(app: &mut App) {
    to_the_disks(app);
    app.click(ids::NEXT);
    app.click(&ids::disk(0));
    app.wait();
    app.click(ids::NEXT);
    app.click(ids::CONFIRM_ENCRYPT);
    app.wait();
    app.click(ids::CONFIRM_INSTALL);
    app.click(ids::QUESTION_YES);
}

#[test]
fn a_failure_says_what_happened_to_the_disk() {
    let (mut app, _) = open(quick("broken"));
    to_the_end(&mut app);
    app.wait();
    look(&mut app, "50-failed");
    assert_eq!(
        app.node(ids::STATUS).name,
        "Samsung SSD 980 has been erased."
    );
    app.click(ids::DETAILS_SHOW);
    look(&mut app, "51-details");
    app.click(ids::DETAILS_COPY);
    assert!(app.clipboard().contains("Input/output error"));
    app.click(ids::OTHER_DISK);
    app.wait();
    look(&mut app, "52-another-disk");
    assert_eq!(app.node(ids::STATUS).value.as_deref(), Some("changed"));
}

#[test]
fn while_it_works_there_is_something_to_see() {
    let (mut app, computer) = open(quick("offline"));
    to_the_disks(&mut app);
    app.click(ids::NEXT);
    app.click(&ids::disk(0));
    app.wait();
    app.click(ids::NEXT);
    app.click(ids::CONFIRM_ENCRYPT);
    app.wait();
    computer.script.lock().unwrap().pace = Duration::from_millis(60);
    app.click(ids::CONFIRM_INSTALL);
    app.click(ids::QUESTION_YES);
    app.wait_until("the last step", |app| {
        app.node(ids::PROGRESS).value.as_deref() == Some("install")
    });
    app.wait_until("a part of it", |app| {
        app.node(ids::PROGRESS).name.contains("Blender")
    });
    look(&mut app, "60-working");
    let steps = app.node(ids::STEPS).children;
    let marks: Vec<_> = steps.iter().map(|step| step.value.as_deref()).collect();
    assert_eq!(marks, [Some("done"), Some("done"), Some("busy")]);
    app.click(ids::CANCEL);
    look(&mut app, "61-stop");
    app.click(ids::QUESTION_YES);
    app.wait();
    look(&mut app, "62-stopped");
    assert!(app.node(ids::PROGRESS).name.contains("You stopped"));
}

#[test]
fn long_names_fit() {
    let (mut app, _) = open(quick("long"));
    app.wait();
    look(&mut app, "70-long-desktop");
    app.click(ids::NEXT);
    look(&mut app, "71-long-apps");
    app.click(ids::NEXT);
    fill(&mut app, ids::ACCOUNT_FULL_NAME, &"Anastasia ".repeat(12));
    look(&mut app, "72-long-name");
    passwords(&mut app);
    app.click(ids::NEXT);
    app.wait();
    app.click(ids::NEXT);
    app.click(ids::NEXT);
    app.click(&ids::disk(0));
    app.wait();
    look(&mut app, "73-long-disks");
    app.click(ids::NEXT);
    look(&mut app, "74-long-confirm");
}

#[test]
fn passwords_are_nowhere_in_the_tree_or_the_saved_state() {
    let (mut app, _) = open(quick("offline"));
    app.wait();
    app.click(ids::NEXT);
    app.click(ids::NEXT);
    passwords(&mut app);
    let tree = format!("{:?}", app.tree());
    assert!(!tree.contains("ship ahoy"));
    assert!(!app.saved().to_string().contains("ship ahoy"));
    // A password can't be copied out of its field either.
    app.click(ids::ACCOUNT_PASSWORD);
    app.press("Ctrl+A");
    app.press("Ctrl+C");
    assert_eq!(app.clipboard().as_str(), "");
}

#[test]
fn a_restarted_window_goes_on() {
    let (mut app, _) = open(quick("offline"));
    app.wait();
    app.click(ids::NEXT);
    fill(&mut app, ids::COMPUTER_NAME, "studio");
    app.click(ids::NEXT);
    fill(&mut app, ids::ACCOUNT_FULL_NAME, "Ana");
    app.restart();
    app.wait();
    assert_eq!(
        app.node(ids::ACCOUNT_FULL_NAME).value.as_deref(),
        Some("Ana")
    );
    app.click(ids::BACK);
    assert_eq!(
        app.node(ids::COMPUTER_NAME).value.as_deref(),
        Some("studio")
    );
}

/// A repository without secrets gets a new version all the same, so the owner has to see it.
#[test]
fn a_push_is_never_hidden() {
    let mut script = quick("repository");
    script.repository.locked_secrets = false;
    let (mut app, _) = open(script);
    app.wait();
    app.click(ids::SOURCE_REPOSITORY);
    app.click(ids::NEXT);
    app.wait_until("the networks", |app| app.has(ids::NETWORK_LIST));
    let list = app.node(ids::NETWORK_LIST);
    let open_one = list.children.iter().find(|row| row.name == "Harbor Cafe");
    app.click(&open_one.expect("a network without a password").id.clone());
    app.click(ids::NETWORK_JOIN);
    app.wait_until("a connection", |app| !app.node(ids::NEXT).disabled);
    app.click(ids::NEXT);
    app.wait();
    fill(
        &mut app,
        ids::REPOSITORY_ADDRESS,
        "git@codeberg.org:a/b.git",
    );
    app.press("Return");
    app.wait();
    app.click(ids::NEXT);
    app.click(ids::NEXT);
    passwords(&mut app);
    app.click(ids::NEXT);
    app.wait();
    app.click(ids::NEXT);
    assert_eq!(app.node(ids::REPOSITORY_PUSH).checked, Some(true));
    app.click(ids::REPOSITORY_PUSH);
    app.click(ids::NEXT);
    app.click(&ids::disk(0));
    app.wait();
    app.click(ids::NEXT);
    assert!(app.has(ids::CONFIRM_SUMMARY) && !app.has(ids::CONFIRM_PUSH));
}

#[test]
fn the_window_waits_neither_for_the_network_nor_for_the_drive() {
    let never = Networks::new(std::future::pending);
    let (mut app, _) = open_with(quick("offline"), never);
    app.wait();
    // An installation from a full drive needs no network.
    to_the_disks(&mut app);
    assert!(app.has(ids::DRIVE_STATE));

    let mut script = quick("offline");
    let trouble = Trouble::new(
        TroubleKind::Other,
        "The part of the installer that does the work isn't running, and this sentence is longer than one line.",
        "Close the installer and open it again.",
    );
    script.refuse.insert("read_drive", [trouble].into());
    let nothing = Networks::new(|| async { None });
    let (mut app, _) = open_with(script, nothing);
    app.wait();
    look(&mut app, "80-no-drive");
    let words = app.node(ids::SOURCE_PROBLEM).name;
    assert!(words.contains("open it again"), "{words}");
    assert!(app.node(ids::NEXT).disabled);
    app.click(ids::SOURCE_AGAIN);
    app.wait();
    assert!(!app.has(ids::SOURCE_PROBLEM) && !app.node(ids::NEXT).disabled);
    app.click(ids::SOURCE_REPOSITORY);
    app.click(ids::NEXT);
    look(&mut app, "81-no-network-service");
    let state = app.node(ids::NETWORK_STATE).name;
    assert!(state.contains("isn't running"), "{state}");
}

#[test]
fn apps_are_unticked_with_the_keyboard() {
    let (mut app, _) = open(quick("long"));
    app.wait();
    app.click(ids::NEXT);
    // One step for all of them, and one to the buttons below.
    app.press("Tab");
    assert!(app.node(ids::COMPUTER_APPS).focused);
    for _ in 0..3 {
        app.press("Down");
    }
    let third = ids::app("package-3");
    assert_eq!(app.node(&third).checked, Some(true));
    app.press("Space");
    look(&mut app, "71-unticked");
    assert_eq!(app.node(&third).checked, Some(false));
    app.press("Space");
    assert_eq!(app.node(&third).checked, Some(true));
    // A click ticks too, and the arrow keys go on from there.
    app.click(&ids::app("package-1"));
    app.press("Down");
    app.press("Space");
    let ticked = |app: &App, n: u32| app.node(&ids::app(&format!("package-{n}"))).checked;
    assert_eq!(
        (ticked(&app, 1), ticked(&app, 2)),
        (Some(false), Some(false))
    );
    app.press("Tab");
    assert!(app.node(ids::BACK).focused);
    app.press("Shift+Tab");
    app.press("Return");
    assert!(app.has(ids::ACCOUNT_PASSWORD));
}

#[test]
fn a_window_that_was_closed_with_the_keyboard_opens_again() {
    let (mut app, _) = open(quick("offline"));
    app.wait();
    while !app.node(ids::CANCEL).focused {
        app.press("Tab");
    }
    let saved = app.saved();
    app.press("Return");
    assert!(app.has_quit());
    app.restart_with(saved);
    app.wait();
    app.press("Return");
    assert!(!app.has_quit(), "Cancel had the keyboard again");
    assert!(app.has(ids::COMPUTER_NAME));
}

#[test]
fn stopping_says_what_becomes_of_the_disk() {
    let (mut app, computer) = open(quick("offline"));
    to_the_disks(&mut app);
    app.click(ids::NEXT);
    app.click(&ids::disk(0));
    app.wait();
    app.click(ids::NEXT);
    app.click(ids::CONFIRM_ENCRYPT);
    app.wait();
    computer.script.lock().unwrap().pace = Duration::from_millis(400);
    app.click(ids::CONFIRM_INSTALL);
    app.click(ids::QUESTION_YES);
    app.click(ids::CANCEL);
    let words = app.node("installer.question.more").name;
    assert!(words.contains("Nothing has been written"), "{words}");
    // The question is still open when the disk is erased, and tells the truth again.
    app.wait_until("the disk", |app| {
        let words = app.node("installer.question.more").name;
        words.contains("The disk isn't complete")
    });
}

/// Whoever is about to click must not hit another network because the list has moved.
#[test]
fn the_networks_hold_still_under_the_pointer() {
    use doma_platform::network::Security;
    let network = Arc::new(fake::networks());
    let own = network.clone();
    let networks = Networks::new(move || {
        let own = own.clone();
        async move { Some(own as Arc<dyn Network>) }
    });
    let (mut app, _) = open_with(quick("repository"), networks);
    app.wait();
    app.click(ids::SOURCE_REPOSITORY);
    app.click(ids::NEXT);
    app.wait_until("the networks", |app| app.has(ids::NETWORK_LIST));
    let names = |app: &App| -> Vec<String> {
        let rows = app.node(ids::NETWORK_LIST).children.into_iter();
        rows.map(|row| row.name).collect()
    };
    let before = names(&app);
    let last = app
        .node(ids::NETWORK_LIST)
        .children
        .pop()
        .expect("a network");
    app.hover(&last.id);
    network.router("Phone", Security::Password, Some("correct horse"), 3);
    app.wait_until("the new one", |app| names(app).len() > before.len());
    let mut now = names(&app);
    assert_eq!(now.pop().as_deref(), Some("Phone"));
    assert_eq!(now, before);
    app.hover(ids::NEXT);
    assert_ne!(names(&app).last().map(String::as_str), Some("Phone"));
}
