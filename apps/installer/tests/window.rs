//! The window itself: clicked, typed into and looked at, without a compositor.
//!
//! `DOMA_PICTURES=/some/folder cargo test -p doma-installer-app --test window` leaves a picture of every state there.

use doma_installer_app::engine::*;
use doma_installer_app::fake::{self, FakeComputer, Script};
use doma_installer_app::ids;
use doma_installer_app::view::{APP, Installer};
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
    let computer = Arc::new(FakeComputer::new(script));
    let engine = computer.clone();
    let network = Arc::new(fake::networks());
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
    app.click(ids::FILES_OPEN);
    app.wait();
    look(&mut app, "21-wrong-passphrase");
    assert!(
        app.node(ids::FILES_STATE)
            .name
            .contains("isn't the passphrase")
    );
    fill(&mut app, ids::FILES_PASSPHRASE, fake::FILES_PASSPHRASE);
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
}

#[test]
fn what_stands_in_the_way() {
    let (mut app, _) = open(quick("secure-boot"));
    app.wait();
    look(&mut app, "40-notice");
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
    look(&mut app, "60-working");
    app.click(ids::CANCEL);
    look(&mut app, "61-stop");
    app.click(ids::QUESTION_YES);
    app.wait();
    look(&mut app, "62-stopped");
    assert!(app.node(ids::PROGRESS).name.contains("You stopped"));
}

#[test]
fn long_names_and_small_windows() {
    let (mut app, _) = open(quick("long"));
    app.wait();
    app.resize("main", 620.0, 460.0);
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
    look(&mut app, "74-small-confirm");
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
    fill(&mut app, ids::COMPUTER_NAME, "workshop");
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
        Some("workshop")
    );
}
