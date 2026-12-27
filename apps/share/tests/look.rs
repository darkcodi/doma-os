//! Share as a person sees it: clicks and keys through the real layout, against a service that answers when told.
//!
//! `DOMA_PICTURES=folder cargo test -p doma-share --test look` writes a picture of every state.

use doma_bus::types::{Drive, JobState};
use doma_share::app::{APP, ShareApp};
use doma_share::ask::{Ask, Code, Failure, News};
use doma_share::fake::{Fake, StandIn, file, warning};
use doma_share::link::{Back, Link};
use doma_toolkit::Harness;

type App = Harness<ShareApp>;

fn start(fake: Fake, silent: bool) -> (App, StandIn) {
    let service = StandIn::new(fake);
    service.be_silent(silent);
    let theirs = service.clone();
    let app = Harness::new(APP, move |start, cx| {
        let link = Link::to_a_stand_in(theirs.clone(), cx, |back: Back| back);
        ShareApp::with(link, start, cx)
    });
    (app, service)
}

fn open(fake: Fake) -> (App, StandIn) {
    let (mut app, service) = start(fake, false);
    app.wait();
    (app, service)
}

fn picture(app: &mut App, name: &str) {
    if let Some(folder) = std::env::var_os("DOMA_PICTURES") {
        let path = std::path::Path::new(&folder).join(format!("{name}.png"));
        app.save_picture(path).unwrap();
    }
}

fn click(app: &mut App, id: &str) {
    app.click(id);
    app.wait();
}

/// From the first page to the list.
fn go_to_list(app: &mut App) {
    click(app, "share.next");
    assert!(app.has("share.list") || app.has("share.trouble"));
}

fn shares(service: &StandIn) -> usize {
    let is_share = |a: &&Ask| matches!(a, Ask::Share(_));
    service.with(|f| f.done.iter().filter(is_share).count())
}

#[test]
fn it_looks_like_the_design() {
    let (mut app, _) = open(Fake::default());
    picture(&mut app, "share");
    assert!(app.node("share.back").disabled);
    go_to_list(&mut app);
    picture(&mut app, "share-list");
    assert!(app.has("share.leave-out.trailer") && app.has("share.leave-out.env"));
    let status = app.node("share.status").name;
    assert_eq!(status, "Goes to codeberg.org/studio/my-desktop");
    click(&mut app, "share.back");
    assert!(app.has("share.form.repo"));
    app.press("Escape");
    assert!(app.has_quit(), "nothing was handed over");
}

#[test]
fn the_window_is_there_before_any_answer() {
    let (mut app, _) = start(Fake::default(), true);
    assert!(app.has("share.form.repo"));
    app.click("share.next");
    picture(&mut app, "share-loading");
    assert!(app.node("share.publish").disabled);
}

#[test]
fn leaving_out_publishing_and_copying_the_link() {
    let (mut app, service) = open(Fake::default());
    go_to_list(&mut app);
    click(&mut app, "share.leave-out.trailer");
    assert_eq!(app.node("share.leave-out.trailer").name, "Put back");
    picture(&mut app, "share-left-out");
    click(&mut app, "share.publish");
    assert_eq!(shares(&service), 1);
    service.job(|job| {
        job.text = "Sending 311 files".into();
        job.percent = Some(40);
    });
    app.wait();
    assert_eq!(app.node("share.status").name, "Sending 311 files");
    picture(&mut app, "share-publishing");
    let link = "https://codeberg.org/studio/my-desktop/src/commit/9f31";
    service.finish(serde_json::json!({ "link": link }));
    app.wait();
    picture(&mut app, "share-published");
    click(&mut app, "share.copy-link");
    assert_eq!(app.clipboard().as_str(), link);
    assert_eq!(app.node("share.copy-link").name, "Copied");
    click(&mut app, "share.finish");
    assert!(app.has_quit());
}

#[test]
fn everything_works_by_keyboard() {
    let (mut app, service) = open(Fake::default());
    app.press("Return");
    // Into the list, down to the folder, and open it.
    app.invoke("share", "share.list", "focus", None).unwrap();
    app.press("End");
    app.press("Return");
    app.wait();
    assert!(app.node("share.unfold.~/Projects").expanded == Some(true));
    picture(&mut app, "share-unfolded");
    // To the first warning, which `Return` leaves out.
    app.press("Home");
    app.press("Return");
    app.wait();
    assert_eq!(app.node("share.leave-out.trailer").name, "Put back");
    assert_eq!(shares(&service), 0);
}

#[test]
fn a_folder_opens_with_its_box_too() {
    let (mut app, _) = open(Fake::default());
    go_to_list(&mut app);
    click(&mut app, "share.unfold.~/Projects");
    assert_eq!(app.node("share.unfold.~/Projects").expanded, Some(true));
    assert!(app.repaint("share").1 <= 2, "nothing was forgotten");
}

#[test]
fn saving_a_bundle() {
    let (mut app, service) = open(Fake::default());
    click(&mut app, "share.form.bundle");
    go_to_list(&mut app);
    picture(&mut app, "share-bundle");
    click(&mut app, "share.next");
    picture(&mut app, "share-save");
    click(&mut app, "share.elsewhere");
    picture(&mut app, "share-chooser");
    app.press("Escape");
    app.wait();
    click(&mut app, "share.save");
    assert_eq!(shares(&service), 1);
    let path = "~/Documents/my-desktop.doma";
    service.finish(serde_json::json!({ "path": path }));
    app.wait();
    picture(&mut app, "share-saved");
    click(&mut app, "share.show");
    let show = Ask::Show {
        app: "explorer".into(),
        what: vec![path.into()],
    };
    assert!(service.with(|f| f.done.contains(&show)));
}

#[test]
fn the_setup_alone() {
    let (mut app, _) = open(Fake::default());
    click(&mut app, "share.form.toml");
    go_to_list(&mut app);
    picture(&mut app, "share-toml");
    assert!(!app.has("share.leave-out.env"));
}

#[test]
fn writing_to_a_drive_asks_first() {
    let mut fake = Fake::default();
    fake.drives.push(Drive {
        id: "usb-old".into(),
        model: "Old stick".into(),
        size: 2_000_000_000,
    });
    let (mut app, service) = open(fake);
    click(&mut app, "share.form.image");
    go_to_list(&mut app);
    click(&mut app, "share.next");
    picture(&mut app, "share-image");
    click(&mut app, "share.next");
    assert!(app.node("share.drive.usb-old").disabled, "too small");
    assert!(app.node("share.next").disabled, "nothing is chosen");
    click(&mut app, "share.drive.usb-Kingston_DataTraveler_01");
    picture(&mut app, "share-drives");
    click(&mut app, "share.next");
    picture(&mut app, "share-erase");
    // The first answer that comes to hand does no harm.
    app.press("Return");
    app.wait();
    assert_eq!(shares(&service), 0);
    click(&mut app, "share.next");
    click(&mut app, "alert.erase-and-write");
    assert_eq!(shares(&service), 1);
}

#[test]
fn other_files_with_a_passphrase() {
    let (mut app, _) = open(Fake::default());
    click(&mut app, "share.form.bundle");
    go_to_list(&mut app);
    click(&mut app, "share.other-files");
    app.double_click("choose.item.studio-notes.txt");
    app.wait();
    picture(&mut app, "share-other-files");
    assert!(app.node("alert.done").disabled);
    click(&mut app, "share.encrypt");
    click(&mut app, "alert.done");
    assert!(app.has("share.item.~/studio-notes.txt"));
}

#[test]
fn a_failure_is_readable() {
    let (mut app, service) = open(Fake::default());
    go_to_list(&mut app);
    click(&mut app, "share.publish");
    service.fail(
        "not-reachable",
        "codeberg.org doesn’t know the key of this computer. Add it there, or choose another one in Control Panel.",
    );
    app.wait();
    picture(&mut app, "share-failed");
    assert!(!app.node("share.publish").disabled);
}

#[test]
fn without_a_list_there_is_a_reason() {
    let mut fake = Fake::default();
    let text = "Doma can’t read your profile. doma.toml:7: unknown key \"wallpapper\" in [appearance]. Did you mean \
                \"wallpaper\"?";
    fake.refuse
        .push(("Review", Failure::new(Code::Refused, text)));
    let (mut app, _) = open(fake);
    go_to_list(&mut app);
    picture(&mut app, "share-no-list");
    assert!(app.node("share.publish").disabled);
    click(&mut app, "share.try-again");
    assert!(!app.node("share.publish").disabled);
}

#[test]
fn very_long_names_and_very_many_files_fit() {
    let mut fake = Fake::default();
    let long = "a-very-long-name-that-somebody-gave-to-a-film-".repeat(5);
    fake.files
        .push(file(&format!("~/Projects/film/{long}.mp4"), 900_000_000));
    fake.files
        .extend((0..20_000).map(|n| file(&format!("~/Projects/frames/frame-{n:05}.png"), 90_000)));
    fake.setup.git.public = Some(format!("https://example.org/{long}/{long}.git"));
    let (mut app, _) = open(fake);
    go_to_list(&mut app);
    click(&mut app, "share.unfold.~/Projects");
    picture(&mut app, "share-long");
    let rows = app.node("share.list").children.len();
    assert!(rows < 60, "{rows} rows were made");
}

/// What the service says about a file can be long, and all of it shows.
#[test]
fn long_warnings_are_readable() {
    let long = "The command \"/home/ana/Projects/film/bin/export --quality best --to /srv/film\" contains \"ana\", the name of your account.";
    let history = "This is the history of a Git repository, and history is never shared.";
    let fake = Fake {
        warnings: vec![
            warning("name", "doma.toml", long),
            warning("stays-behind", "~/Projects/film/.git", history),
            warning("own-picture", "assets/harbor.jpg", ""),
        ],
        ..Fake::default()
    };
    let (mut app, _) = open(fake);
    go_to_list(&mut app);
    picture(&mut app, "share-warnings");
    let warning = app.node("share.warning.name.doma.toml");
    // The icon, and the lines beside it.
    let mut parts = warning
        .children
        .iter()
        .flat_map(|part| std::iter::once(part).chain(&part.children));
    let lines: Vec<&str> = parts.by_ref().map(|part| part.name.as_str()).collect();
    assert!(lines.concat().contains(long), "{lines:?}");
    assert!(!app.has("share.leave-out.git"), "it stays behind already");
    assert!(app.has("share.leave-out.env"));
}

#[test]
fn the_choices_are_there_after_a_restart() {
    let (mut app, service) = open(Fake::default());
    click(&mut app, "share.form.bundle");
    go_to_list(&mut app);
    click(&mut app, "share.leave-out.env");
    click(&mut app, "share.next");
    click(&mut app, "share.save");
    app.restart();
    app.wait();
    // The service went on while the window was closed.
    service.finish(serde_json::json!({ "path": "~/Documents/my-desktop.doma" }));
    app.wait();
    assert_eq!(
        app.node("share.status").name,
        "Saved as Documents/my-desktop.doma"
    );
    click(&mut app, "share.back");
    assert_eq!(app.node("share.leave-out.env").name, "Put back");
    click(&mut app, "share.back");
    assert_eq!(app.node("share.form.bundle").checked, Some(true));
}

#[test]
fn a_service_that_comes_and_goes() {
    let (mut app, service) = open(Fake::default());
    go_to_list(&mut app);
    click(&mut app, "share.publish");
    service.job(|job| job.state = JobState::Running);
    service.tell(News::Gone);
    app.wait();
    picture(&mut app, "share-gone");
    service.with(|f| f.jobs.clear());
    service.tell(News::Back);
    app.wait();
    assert!(app.node("share.status").name.contains("Publish again"));
    assert!(!app.node("share.publish").disabled);
}
