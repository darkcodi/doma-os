//! The real window, with no desktop or bus. Replies can arrive after a field has changed.

use super::*;
use crate::{APP, Outside, UpdatesApp};
use doma_bus::types::BuildAt;
use doma_software::{fake::FakeDoma, service::Services};
use doma_toolkit::{Harness, Sender};
use std::sync::{Arc, OnceLock};

struct Local {
    answers: FakeDoma,
    send: Arc<OnceLock<Sender<crate::Msg>>>,
}

impl Outside for Local {
    fn listen(&mut self, cx: &mut AppCx) {
        let _ = self.send.set(cx.sender());
        cx.sender().send(crate::Msg::Told(Told::Ready));
    }
    fn connected(&mut self, _: Services) {}
    fn ask(&mut self, ask: Ask, cx: &mut AppCx) {
        cx.sender()
            .send(crate::Msg::Told(self.answers.answer(&ask)));
    }
}

fn window(make: impl Fn() -> Source + 'static) -> (Harness<UpdatesApp>, impl Fn(Msg)) {
    window_with(FakeDoma::new(), make)
}

fn window_with(
    answers: FakeDoma,
    make: impl Fn() -> Source + 'static,
) -> (Harness<UpdatesApp>, impl Fn(Msg)) {
    let send = Arc::new(OnceLock::<Sender<crate::Msg>>::new());
    let reply = send.clone();
    let mut app = Harness::new(APP, move |start, cx| {
        let local = Local {
            answers: answers.clone(),
            send: send.clone(),
        };
        UpdatesApp::with_source(local, make(), start, cx)
    });
    app.wait();
    (app, move |msg| {
        reply.get().unwrap().send(crate::Msg::Source(Box::new(msg)))
    })
}

fn pending_folder() -> Msg {
    Msg::Current(
        0,
        Ok((
            Sources {
                build: "1.0".into(),
                official_build: true,
                build_revision: None,
                build_time: None,
                profile: None,
            },
            SourcePreparation {
                job: None,
                snapshot: Some("prepared".into()),
                build: Some("/home/ana/doma".into()),
            },
        )),
    )
}

#[test]
fn reopening_waits_for_the_prepared_source_before_checking_for_updates() {
    let mut answers = FakeDoma::new();
    answers.updates = Default::default();
    let (mut app, reply) = window_with(answers, || Source {
        rejoining: true,
        ..Source::default()
    });
    assert_eq!(app.node("updates.title").name, "Doma Update");
    assert!(app.node("updates.check").disabled);
    reply(pending_folder());
    app.wait();
    assert_eq!(app.node("updates.title").name, "Ready to activate");
}

#[test]
fn activation_discards_a_failed_check_of_the_previous_source() {
    use doma_software::service::{Kind, Trouble};

    let mut answers = FakeDoma::new();
    answers.updates = Default::default();
    answers.refuse.push_back((
        |ask| *ask == Ask::LookForUpdates,
        Trouble::new(Kind::Refused, "The previous source is unavailable."),
    ));
    let (mut app, reply) = window_with(answers, Source::default);
    assert_eq!(app.node("updates.title").name, "Doma can't say what is new");
    reply(pending_folder());
    app.wait();
    app.click("updates.source.activate");
    reply(Msg::Started(Ok("switch".into())));
    let job = Job {
        id: "switch".into(),
        kind: "activate".into(),
        state: JobState::Done,
        about: None,
        text: "Activated".into(),
        percent: Some(100),
        error: None,
        code: None,
        result: Some(serde_json::json!({"needs-restart": false})),
    };
    reply(Msg::Job("switch".into(), Ok(job)));
    app.wait();
    assert_eq!(app.node("updates.title").name, "Looking for updates");
}

fn opened() -> Opened {
    Opened {
        snapshot: "checked".into(),
        name: "desktop".into(),
        source: "/home/ana/doma".into(),
        revision: None,
        build: "A folder on this computer".into(),
        official_build: false,
        unchecked: None,
        computers: Vec::new(),
        differences: Vec::new(),
    }
}

fn checked_folder() -> Source {
    Source {
        running: Some("1.0".into()),
        editor: Editor::of("/home/ana/doma"),
        reviewed: Some(opened()),
        folder: Some(FolderPreview {
            behind: Some(3),
            current: Some("11111111".into()),
            latest: Some("22222222".into()),
            ..FolderPreview::default()
        }),
        ..Source::default()
    }
}

#[test]
fn the_folder_picker_and_version_list_stay_in_the_update_window() {
    let (mut app, _) = window(Source::default);
    app.click("updates.origin");
    app.click("updates.origin.folder");
    assert!(app.has("updates.folder") && !app.has("updates.repository"));
    app.click("updates.browse");
    assert_eq!(app.windows().len(), 1);
    assert!(app.has("choose.folder"));
    app.click(doma_about::ui::choose::CANCEL);
    app.click("updates.source.cancel");
    assert!(!app.has("updates.folder"));
    app.click("updates.versions");
    assert!(app.has("updates.versions.cancel"));
    app.click("updates.versions.cancel");
    app.click("updates.origin");
    app.click("updates.origin.fork-main");
    assert!(app.has("updates.repository") && app.has("updates.branch"));
    assert!(!app.has("updates.folder"));
    app.set_scale(1.5);
    app.resize("updates", 510.0, 380.0);
    assert!(app.node("updates.source.use").disabled);
}

#[test]
fn changing_or_cancelling_a_checked_source_invalidates_late_answers() {
    let (mut app, reply) = window(checked_folder);
    assert!(!app.node("updates.source.use").disabled);
    app.click("updates.folder");
    app.type_text("x");
    assert!(app.node("updates.source.use").disabled);
    app.click("updates.check");
    reply(Msg::Checked(0, Ok((opened(), None, None))));
    app.wait();
    assert!(app.node("updates.source.use").disabled);
    app.click("updates.source.cancel");
    assert!(!app.has("updates.source.use"));
    assert!(!app.has("updates.folder"));
}

#[test]
fn preparing_source_waits_for_activation_and_reopening_joins_it() {
    let (mut app, reply) = window(checked_folder);
    app.click("updates.source.use");
    assert!(app.node("updates.origin").disabled);
    reply(Msg::Started(Ok("job-42".into())));
    let job = Job {
        id: "job-42".into(),
        kind: "prepare-source".into(),
        state: JobState::Done,
        about: None,
        text: "Ready".into(),
        percent: Some(100),
        error: None,
        code: None,
        result: Some(serde_json::json!({"snapshot":"prepared"})),
    };
    reply(Msg::Job("job-42".into(), Ok(job)));
    app.wait();
    assert_eq!(app.node("updates.title").name, "Ready to activate");
    assert!(!app.node("updates.source.activate").disabled);
    assert!(!app.has("updates.install"));
    app.click("updates.close");
    let mut source = Source::default();
    source.resumed(
        "1.0".into(),
        SourcePreparation {
            job: None,
            snapshot: Some("prepared".into()),
            build: Some("/home/ana/doma".into()),
        },
    );
    assert_eq!(source.editor.folder, "/home/ana/doma");
    assert_eq!(source.prepared.as_deref(), Some("prepared"));
    assert_eq!(source.comparison_target(), "prepared");
    assert_eq!(checked_folder().comparison_target(), "/home/ana/doma");
    assert_eq!(
        source.presentation().action,
        Some(("updates.source.activate", "Activate"))
    );
}

#[test]
fn source_choices_preserve_pins_and_prefer_stable_releases() {
    let first = BuildAt {
        build: "2.0-rc1".into(),
        title: "2.0-rc1".into(),
        ..BuildAt::default()
    };
    let stable = BuildAt {
        build: "1.9".into(),
        title: "1.9".into(),
        ..BuildAt::default()
    };
    let offers = BuildsAt {
        releases: vec![first, stable],
        ..BuildsAt::default()
    };
    assert_eq!(Editor::default().target(&offers).as_deref(), Some("1.9"));
    let pin = format!("https://github.com/ana/doma#{}", "a".repeat(40));
    let mut editor = Editor::of(&pin);
    assert_eq!(editor.target(&offers), Some(pin));
    editor.pin = None;
    editor.branch = "work".into();
    assert_eq!(
        editor.target(&offers).as_deref(),
        Some("https://github.com/ana/doma#work")
    );
}
