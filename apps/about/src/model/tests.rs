//! The promises of docs/SHARING.md, "From someone else's setup to your own", and docs/SECURITY.md, "Rules".

use super::*;
use doma_bus::types::{Pending, PendingState};
use doma_share::fake::{Fake, MIRA, difference, file, mira};

struct Desk {
    about: About,
    fake: Fake,
    waiting: Vec<Asked>,
}

impl Desk {
    fn new() -> Desk {
        let mut desk = Desk::slow(Fake::default(), None);
        desk.settle();
        desk
    }
    fn slow(fake: Fake, saved: Option<Saved>) -> Desk {
        Desk {
            about: About::new(saved, None),
            fake,
            waiting: Vec::new(),
        }
    }
    fn act(&mut self, act: Act) {
        self.about.act(act);
        self.settle();
    }
    fn collect(&mut self) {
        self.waiting.append(&mut self.about.take_asks());
    }
    fn settle(&mut self) {
        loop {
            self.collect();
            if self.waiting.is_empty() {
                return;
            }
            let asked = self.waiting.remove(0);
            let reply = self.fake.answer(&asked.ask);
            self.about.answer(asked.ticket, reply);
        }
    }
    fn news(&mut self, news: News) {
        self.about.news(news);
        self.settle();
    }
    fn open(&mut self, address: &str) {
        self.act(Act::ChangeProfile);
        self.act(Act::Address(address.into()));
        self.act(Act::Go);
    }
    fn press(&mut self, id: &str) {
        let question = self.about.question().expect("a question").clone();
        let words = self.about.words(&question);
        let at = words.buttons.iter().position(|b| b.id == id);
        self.act(Act::Answer(
            at.unwrap_or_else(|| panic!("no {id} in {words:?}")),
        ));
    }
    fn words(&self) -> Words {
        self.about.words(self.about.question().expect("a question"))
    }
    fn desktop(&self) -> &Desktop {
        self.about.desktops().last().expect("a desktop")
    }
    fn step(&self) -> &SourceStep {
        &self.about.dialog().expect("the dialog").step
    }
    fn did(&self, what: impl Fn(&Ask) -> bool) -> usize {
        self.fake.done.iter().filter(|a| what(a)).count()
    }
    fn run_preview(&mut self) {
        self.open(MIRA);
        self.act(Act::Try(1));
        let job = self.fake.move_on(|job| {
            job.result = Some(serde_json::json!({ "display": "/run/preview.sock" }));
        });
        self.news(News::Job(job));
        assert!(self.desktop().is_running());
    }
}

// Which build and which profile run

#[test]
fn shows_what_is_running() {
    let desk = Desk::new();
    let about = &desk.about;
    assert_eq!(about.version(), "1.0");
    assert_eq!(
        about.build(),
        ("Official release 1.0".into(), "4f1c9e2".into())
    );
    let profile = ("Set up my animation studio".into(), "176c0b7".into());
    assert_eq!(about.profile(), profile);
    assert_eq!(about.computer(), Some("desktop"));
    assert_eq!(about.next_build(), None);
}

/// GitHub hands out the commits of a fork under the address of the original, so its lock file can say 1.0.
#[test]
fn a_fork_that_is_called_like_a_release_isnt_one() {
    let mut desk = Desk::new();
    desk.about.sources = Load::Ready(Sources {
        build: "1.0".into(),
        official_build: false,
        build_revision: Some("2".repeat(40)),
        profile: None,
    });
    let build = ("Doma 1.0, not an official release".into(), "2222222".into());
    assert_eq!(desk.about.build(), build);
    assert_eq!(desk.about.version(), "Not an official release");
}

#[test]
fn an_older_service_still_says_which_build_runs() {
    for later in [false, true] {
        let mut fake = Fake::default();
        fake.refuse
            .push(("Sources", Failure::new(Code::Unknown, "Too old.")));
        let mut desk = Desk::slow(fake, None);
        desk.collect();
        if later {
            desk.waiting.reverse();
        }
        desk.settle();
        assert_eq!(desk.about.build().0, "Official release 1.0");
        assert!(desk.about.trouble().is_none());
    }
}

#[test]
fn a_fork_becomes_a_change_that_is_built_and_waits_for_a_click() {
    let mut desk = Desk::new();
    desk.act(Act::ChangeBuild);
    let dialog = desk.about.dialog().unwrap();
    assert_eq!(
        (dialog.address.as_str(), dialog.hint()),
        ("Official release 1.0", "")
    );
    desk.act(Act::Address("codeberg.org/mira/doma".into()));
    assert!(desk.about.dialog().unwrap().hint().contains("full rights"));
    desk.act(Act::Go);
    assert_eq!(desk.about.dialog(), None);
    let change = Change::Set {
        key: "build".into(),
        value: "https://codeberg.org/mira/doma".into(),
        computers: Computers::All,
    };
    assert_eq!(desk.fake.done, [Ask::Apply(vec![change]), Ask::Build]);

    let pending = |state, snapshot: Option<&str>| Pending {
        difference: difference("build", "Doma from codeberg.org/mira/doma", true),
        state,
        snapshot: snapshot.map(String::from),
        error: None,
        log: None,
    };
    desk.fake.setup.build = "https://codeberg.org/mira/doma".into();
    desk.fake.status.pending = vec![pending(PendingState::Building, None)];
    desk.news(News::Changed);
    let job = desk.fake.move_on(|job| job.percent = Some(40));
    desk.news(News::Job(job));
    let next = desk.about.next_build().unwrap();
    assert_eq!(next.text, "Building codeberg.org/mira/doma");
    assert_eq!((next.percent, next.can_activate), (Some(40), false));
    desk.act(Act::Activate);
    assert_eq!(desk.did(|a| matches!(a, Ask::Activate(_))), 0);

    desk.fake.status.pending = vec![pending(PendingState::Built, Some("sha256-77"))];
    desk.news(News::StatusChanged);
    assert!(desk.about.next_build().unwrap().can_activate);
    desk.act(Act::Activate);
    assert_eq!(
        desk.fake.done.last(),
        Some(&Ask::Activate("sha256-77".into()))
    );
}

#[test]
fn a_build_can_be_written_in_many_ways() {
    use BuildChoice::*;
    for (text, choice) in [
        ("Official release 1.1", Release("1.1".into())),
        (" 1.0.2 ", Release("1.0.2".into())),
        ("v1.2", Release("1.2".into())),
        ("~/src/doma", Folder("~/src/doma".into())),
        (
            "https://example.org/doma#main",
            Address("https://example.org/doma#main".into()),
        ),
        (
            "codeberg.org/mira/doma",
            Address("https://codeberg.org/mira/doma".into()),
        ),
        (
            "git@codeberg.org:mira/doma.git",
            Address("ssh://git@codeberg.org/mira/doma.git".into()),
        ),
    ] {
        assert_eq!(build_choice(text), Ok(choice), "{text}");
    }
    for text in ["", "newest", "ext::sh -c id", "Doma"] {
        assert!(build_choice(text).is_err(), "{text}");
    }
}

#[test]
fn a_folder_with_edits_goes_through_all_three_steps() {
    let mut desk = Desk::new();
    desk.fake.opened.insert(String::new(), mira());
    desk.act(Act::ChangeBuild);
    desk.act(Act::Address("~/src/doma".into()));
    desk.about.act(Act::Go);
    let asked = desk.about.take_asks();
    assert_eq!(
        asked[0].ask,
        Ask::Open {
            source: String::new(),
            computer: String::new(),
            build: Some("~/src/doma".into())
        }
    );
}

#[test]
fn the_build_that_runs_already_is_no_change() {
    let mut desk = Desk::new();
    desk.act(Act::ChangeBuild);
    desk.act(Act::Go);
    assert!(matches!(desk.step(), SourceStep::Failed(f) if f.text.contains("is running")));
    assert!(desk.fake.done.is_empty());
}

// Open

#[test]
fn opening_shows_the_differences_and_does_nothing_else() {
    let mut desk = Desk::new();
    desk.open(MIRA);
    assert_eq!(desk.about.dialog(), None);
    assert_eq!(desk.desktop().whose.desktop(), "Mira’s desktop");
    assert!(desk.desktop().review);
    assert!(desk.fake.done.is_empty(), "nothing was started or changed");
    let picture = "/snapshots/sha256-9d1c/assets/meadow.jpg";
    assert_eq!(
        desk.about.take_effects(),
        [Effect::Picture(1, picture.into())]
    );
    assert!(desk.desktop().picture.is_loading());
    desk.act(Act::Pictured(1, false));
    assert!(desk.desktop().picture.failure().is_some());
}

#[test]
fn with_several_computers_doma_asks_which_one() {
    let mut desk = Desk::new();
    let several = Opened {
        computers: vec!["attic".into(), "studio".into()],
        ..mira()
    };
    desk.fake.opened.insert(MIRA.into(), several);
    desk.open(MIRA);
    assert!(
        matches!(desk.step(), SourceStep::Which { computers, chosen: None } if computers.len() == 2)
    );
    assert!(!desk.about.dialog().unwrap().can_go());
    desk.act(Act::Computer("elsewhere".into()));
    assert!(!desk.about.dialog().unwrap().can_go());
    desk.act(Act::Computer("studio".into()));
    desk.about.act(Act::Go);
    let asked = desk.about.take_asks();
    assert!(matches!(&asked[0].ask, Ask::Open { computer, .. } if computer == "studio"));
    desk.about
        .answer(asked[0].ticket, Ok(Answer::Opened(Box::new(mira()))));
    assert_eq!(desk.desktop().opened.snapshot, "sha256-9d1c");
}

#[test]
fn an_address_that_leads_nowhere_can_be_corrected() {
    let mut desk = Desk::new();
    desk.open("https://example.org/x");
    let text = "There is nothing at https://example.org/x.";
    assert!(matches!(desk.step(), SourceStep::Failed(f) if f.text == text));
    desk.act(Act::Address(MIRA.into()));
    assert_eq!(*desk.step(), SourceStep::Typing);
    desk.act(Act::Go);
    assert_eq!(desk.about.desktops().len(), 1);
}

#[test]
fn a_late_answer_to_an_earlier_address_opens_nothing() {
    let mut desk = Desk::new();
    desk.act(Act::ChangeProfile);
    desk.act(Act::Address(MIRA.into()));
    desk.about.act(Act::Go);
    desk.collect();
    let late = desk.waiting.remove(0);
    desk.act(Act::Address("https://example.org/other".into()));
    let reply = desk.fake.answer(&late.ask);
    desk.about.answer(late.ticket, reply);
    assert!(desk.about.desktops().is_empty());

    desk.act(Act::Address(MIRA.into()));
    desk.about.act(Act::Go);
    desk.collect();
    let late = desk.waiting.remove(0);
    desk.act(Act::CloseSource);
    desk.about
        .answer(late.ticket, Ok(Answer::Opened(Box::new(mira()))));
    assert!(desk.about.desktops().is_empty(), "the dialog was closed");
}

#[test]
fn a_file_is_chosen_or_dropped() {
    let mut desk = Desk::new();
    desk.act(Act::ChangeProfile);
    desk.act(Act::Browse);
    desk.act(Act::Chooser(chooser::Act::Open("studio-notes.txt".into())));
    assert_eq!(desk.about.dialog().unwrap().address, "~/studio-notes.txt");
    assert_eq!(desk.about.question(), None);
    desk.fake.opened.insert("~/friend.doma".into(), mira());
    desk.act(Act::Drop("~/friend.doma".into()));
    assert_eq!(desk.about.desktops().len(), 1);
}

#[test]
fn another_program_can_ask_for_the_window_to_open_a_profile() {
    let about = About::new(None, Some(String::new()));
    assert!(!about.is_about_open());
    assert_eq!(about.dialog().unwrap().kind, Kind::Profile);
    let mut about = about;
    about.take_asks();
    about.act(Act::CloseSource);
    assert!(about.is_over());
}

/// docs/SECURITY.md, "Sensitive settings": a build isn't official because it is called like one.
#[test]
fn a_build_is_checked_beside_the_review_and_nothing_waits_for_it() {
    let build = |text: &str| doma_share::fake::difference("build", text, true);
    let mut unchecked = mira();
    unchecked.official_build = false;
    unchecked.unchecked = Some(Unchecked::NotYet);
    unchecked
        .differences
        .insert(0, build("Doma 1.0. Not checked"));
    let mut desk = Desk::new();
    desk.fake.opened.insert(MIRA.into(), unchecked.clone());
    desk.act(Act::ChangeProfile);
    desk.act(Act::Address(MIRA.into()));
    desk.about.act(Act::Go);
    let open = desk.about.take_asks().remove(0);
    let opened = Ok(Answer::Opened(Box::new(unchecked)));
    desk.about.answer(open.ticket, opened);
    let check = desk.about.take_asks().remove(0);
    assert_eq!(check.ask, Ask::CheckBuild("sha256-9d1c".into()));
    let first = |desk: &Desk| review::lines(&desk.desktop().opened, review::For::Use).remove(1);
    let review::Line::Sensitive { text, meaning } = first(&desk) else {
        panic!("{:?}", first(&desk))
    };
    assert_eq!(text, "Doma 1.0. Not checked");
    assert!(meaning.starts_with("If it isn’t one"), "{meaning}");

    // The answer isn't there yet, and the desktop starts anyway.
    desk.about.act(Act::Try(1));
    let asked = desk.about.take_asks();
    assert!(asked.iter().any(|a| matches!(a.ask, Ask::TryDesktop(_))));
    let checked = Ok(Answer::Opened(Box::new(mira())));
    desk.about.answer(check.ticket, checked);
    assert!(desk.desktop().opened.official_build);
    assert!(desk.desktop().preview.is_some());
    let line = first(&desk);
    assert!(matches!(line, review::Line::Sensitive { text, .. } if text.starts_with("Super")));
}

#[test]
fn it_can_run_on_the_build_that_is_here() {
    let mut desk = Desk::new();
    let fork = "https://codeberg.org/mira/doma";
    let with_fork = Opened {
        build: fork.into(),
        official_build: false,
        ..mira()
    };
    let with_mine = Opened {
        snapshot: "sha256-mine".into(),
        ..mira()
    };
    desk.fake.opened.insert(MIRA.into(), with_fork);
    desk.fake.opened.insert("sha256-9d1c".into(), with_mine);
    desk.open(MIRA);
    assert!(desk.about.has_two_builds(desk.desktop()));
    desk.about.act(Act::RunOn(1, Build::Mine));
    assert!(desk.desktop().changing);
    desk.about.act(Act::Try(1));
    assert!(desk.desktop().preview.is_none(), "not while it changes");
    desk.settle();
    assert_eq!(desk.desktop().opened.snapshot, "sha256-mine");
    assert_eq!(desk.desktop().made_with, fork);

    // It doesn't work with the other one, so the screen still shows what is there.
    desk.fake.opened.clear();
    desk.act(Act::RunOn(1, Build::Theirs));
    assert_eq!(desk.desktop().on, Build::Mine);
    assert_eq!(desk.desktop().opened.snapshot, "sha256-mine");
    assert!(desk.desktop().trouble.is_some());
}

// Try

#[test]
fn a_try_starts_with_a_click_and_shows_how_far_it_is() {
    let mut desk = Desk::new();
    desk.open(MIRA);
    desk.act(Act::Try(1));
    assert_eq!(desk.fake.done, [Ask::TryDesktop("sha256-9d1c".into())]);
    assert!(!desk.desktop().review);
    let job = desk.fake.move_on(|job| {
        job.text = "Downloading Ardour".into();
        job.percent = Some(30);
    });
    desk.news(News::Job(job));
    let state = &desk.desktop().preview.as_ref().unwrap().state;
    let text = "Downloading Ardour".into();
    assert_eq!(
        *state,
        PreviewState::Starting {
            text,
            percent: Some(30)
        }
    );
    // Nothing was made in there yet, so closing asks nothing.
    desk.act(Act::ClosePreview(1));
    assert!(desk.about.desktops().is_empty());
    assert_eq!(desk.fake.done.last(), Some(&Ask::Cancel("job-1".into())));
}

#[test]
fn a_preview_that_cant_start_leads_back_to_the_review() {
    let mut desk = Desk::new();
    desk.open(MIRA);
    desk.act(Act::Try(1));
    let job = desk.fake.fail("build-failed", "Ardour couldn’t be built.");
    desk.news(News::Job(job));
    let desktop = desk.desktop();
    assert!(desktop.review && desktop.preview.is_none());
    assert_eq!(
        desktop.trouble.as_ref().unwrap().text,
        "Ardour couldn’t be built."
    );
}

#[test]
fn closing_a_preview_lists_the_files_made_inside() {
    let mut desk = Desk::new();
    desk.run_preview();
    desk.fake.inside = vec![file("~/notes.txt", 100)];
    desk.act(Act::ClosePreview(1));
    let words = desk.words();
    assert_eq!(words.text, "You made 1 file in this preview: notes.txt");
    let texts: Vec<&str> = words.buttons.iter().map(|b| b.text).collect();
    assert_eq!(texts, ["Stay", "Throw away", "Take it with me"]);
    desk.press("stay");
    assert!(desk.desktop().is_running());
    assert_eq!(desk.did(|a| matches!(a, Ask::EndPreview(_))), 0);

    desk.act(Act::ClosePreview(1));
    desk.press("take-it-with-me");
    let done = &desk.fake.done[1..];
    let job = "job-1".to_string();
    let paths = vec!["~/notes.txt".to_string()];
    assert_eq!(
        done,
        [
            Ask::TakeFiles {
                job: job.clone(),
                paths
            },
            Ask::EndPreview(job)
        ]
    );
    assert!(desk.about.desktops().is_empty());
    assert_eq!(desk.about.question(), None);
}

#[test]
fn a_preview_without_new_files_closes_at_once() {
    let mut desk = Desk::new();
    desk.run_preview();
    desk.act(Act::ClosePreview(1));
    assert_eq!(desk.about.question(), None);
    assert!(desk.about.desktops().is_empty());
    assert_eq!(desk.did(|a| matches!(a, Ask::EndPreview(_))), 1);
}

#[test]
fn only_the_chosen_files_come_along_and_new_names_are_told() {
    let mut desk = Desk::new();
    desk.run_preview();
    desk.fake.inside = vec![file("~/a.txt", 1), file("~/b.txt", 1), file("~/c.txt", 1)];
    desk.act(Act::ClosePreview(1));
    desk.act(Act::Take("~/b.txt".into(), false));
    let question = desk.about.question().unwrap().clone();
    let at = desk.about.words(&question).buttons.len() - 1;
    desk.about.act(Act::Answer(at));
    let asked = desk.about.take_asks();
    let Ask::TakeFiles { paths, .. } = &asked[0].ask else {
        panic!()
    };
    assert_eq!(*paths, ["~/a.txt", "~/c.txt"]);
    desk.about.act(Act::CloseQuestion);
    assert!(
        desk.about.question().is_some(),
        "not while files are copied"
    );
    let new = vec!["~/a.txt".into(), "~/c-2.txt".into()];
    desk.about.answer(asked[0].ticket, Ok(Answer::Names(new)));
    desk.settle();
    assert_eq!(desk.words().text, "c.txt is now c-2.txt.");
    desk.press("ok");
    assert!(desk.about.desktops().is_empty());
}

#[test]
fn files_that_cant_be_copied_stay_where_they_are() {
    let mut desk = Desk::new();
    desk.run_preview();
    desk.fake.inside = vec![file("~/a.txt", 1)];
    desk.act(Act::ClosePreview(1));
    let full = Failure::new(Code::Failed, "The disk is full.");
    desk.fake.refuse.push(("TakeFiles", full));
    desk.press("take-it-with-me");
    assert_eq!(desk.words().trouble.as_deref(), Some("The disk is full."));
    assert_eq!(desk.did(|a| matches!(a, Ask::EndPreview(_))), 0);
    assert!(desk.desktop().is_running());
}

#[test]
fn after_a_crash_the_files_are_still_there() {
    let mut desk = Desk::new();
    desk.run_preview();
    desk.fake.inside = vec![file("~/a.txt", 1)];
    let job = desk
        .fake
        .fail("crashed", "The preview has stopped by itself.");
    desk.news(News::Job(job));
    let state = &desk.desktop().preview.as_ref().unwrap().state;
    assert!(matches!(state, PreviewState::Stopped(_)));
    assert_eq!(desk.did(|a| matches!(a, Ask::EndPreview(_))), 0);
    desk.act(Act::ClosePreview(1));
    let ids: Vec<&str> = desk.words().buttons.iter().map(|b| b.id).collect();
    assert_eq!(ids, ["throw-away", "take-it-with-me"]);
    desk.press("take-it-with-me");
    assert!(desk.desktop().review, "it can be tried again");
}

#[test]
fn shutting_it_down_from_the_inside_lists_the_files_too() {
    let mut desk = Desk::new();
    desk.run_preview();
    let files = serde_json::json!({ "new-files": [{ "path": "~/a.txt", "size": 1 }] });
    let job = desk.fake.finish(files);
    desk.news(News::Job(job));
    assert_eq!(desk.words().text, "You made 1 file in this preview: a.txt");
    desk.press("throw-away");
    assert!(desk.about.desktops().is_empty());
}

// Save Profile As…

#[test]
fn a_copy_has_the_changes_made_inside() {
    let mut desk = Desk::new();
    desk.run_preview();
    desk.act(Act::SaveAs(1));
    let words = desk.words();
    assert_eq!(
        words.text,
        "Save a copy of Mira’s profile, with your changes."
    );
    assert_eq!(
        words.more,
        "It goes to Documents/mira-desktop. Nothing is pushed or activated."
    );
    desk.press("save");
    let folder = "~/Documents/mira-desktop".to_string();
    assert_eq!(
        desk.fake.done[1..],
        [
            Ask::PreviewSetup("job-1".into()),
            Ask::SaveAs {
                snapshot: "sha256-9d1c-changed".into(),
                folder: folder.clone()
            },
            Ask::Show {
                app: "files".into(),
                what: vec![folder]
            }
        ]
    );
    assert!(desk.desktop().is_running(), "the preview goes on");
}

#[test]
fn a_copy_can_go_elsewhere_and_without_a_try() {
    let mut desk = Desk::new();
    desk.open(MIRA);
    desk.act(Act::SaveAs(1));
    assert_eq!(desk.words().text, "Save a copy of Mira’s profile.");
    desk.press("elsewhere");
    desk.act(Act::Chooser(chooser::Act::Up));
    desk.act(Act::Chooser(chooser::Act::Name("music".into())));
    desk.act(Act::Chooser(chooser::Act::Confirm));
    assert!(desk.words().more.starts_with("It goes to Home/music."));
    let refused = Failure::new(Code::Refused, "There is something in that folder already.");
    desk.fake.refuse.push(("SaveAs", refused));
    desk.press("save");
    assert!(desk.words().trouble.unwrap().contains("already"));
    desk.press("save");
    assert_eq!(desk.about.question(), None);
    let saved = Ask::SaveAs {
        snapshot: "sha256-9d1c".into(),
        folder: "~/music".into(),
    };
    assert_eq!(desk.did(|a| *a == saved), 1);
}

// Use on This Machine

fn reviewing() -> Desk {
    let mut desk = Desk::new();
    desk.run_preview();
    desk.act(Act::Use(1));
    assert_eq!(desk.words().text, "This makes Mira’s setup your own.");
    assert!(
        desk.words().buttons[0].default,
        "the safe answer is the default"
    );
    desk.press("review");
    desk
}

#[test]
fn a_review_and_a_click_come_before_anything_changes() {
    let mut desk = reviewing();
    assert_eq!(desk.did(|a| matches!(a, Ask::UseHere { .. })), 0);
    let using = desk.desktop().using.as_ref().unwrap();
    assert_eq!(using.computers, ["desktop", "thinkpad"]);
    assert_eq!(using.chosen, ["desktop".to_string()].into());

    // The author has changed the profile meanwhile. What was tried is what gets used.
    let mut newer = mira();
    newer.snapshot = "sha256-newer".into();
    desk.fake.opened.insert(MIRA.into(), newer);
    desk.act(Act::UseNow(1));
    let used = Ask::UseHere {
        snapshot: "sha256-9d1c".into(),
        computers: vec!["desktop".into()],
    };
    assert_eq!(desk.fake.done.last(), Some(&used));
    desk.act(Act::UseNow(1));
    assert_eq!(desk.did(|a| *a == used), 1, "a second click does nothing");
    let done = serde_json::json!({ "generation": 13, "needs-restart": true });
    let job = desk.fake.finish(done);
    desk.news(News::Job(job));
    let using = desk.desktop().using.as_ref().unwrap();
    assert_eq!(
        using.state,
        UseState::Done {
            needs_restart: true
        }
    );
}

#[test]
fn the_owner_chooses_the_computers() {
    let mut desk = reviewing();
    desk.act(Act::UseOn(1, "desktop".into(), false));
    desk.act(Act::UseNow(1));
    assert_eq!(
        desk.did(|a| matches!(a, Ask::UseHere { .. })),
        0,
        "for nobody"
    );
    desk.act(Act::UseOn(1, "thinkpad".into(), true));
    desk.act(Act::UseOn(1, "stranger".into(), true));
    desk.act(Act::UseNow(1));
    let used = Ask::UseHere {
        snapshot: "sha256-9d1c".into(),
        computers: vec!["thinkpad".into()],
    };
    assert_eq!(desk.fake.done.last(), Some(&used));
}

#[test]
fn a_failed_switch_says_why_and_can_be_repeated() {
    let mut desk = reviewing();
    desk.act(Act::UseNow(1));
    let job = desk.fake.fail("failed", "The previous version is back.");
    desk.news(News::Job(job));
    let using = desk.desktop().using.as_ref().unwrap();
    assert!(
        matches!(&using.state, UseState::Failed(f) if f.text == "The previous version is back.")
    );
    assert!(using.can_confirm());
}

#[test]
fn closing_every_window_ends_the_app() {
    let mut desk = reviewing();
    desk.act(Act::CloseAbout);
    desk.act(Act::CloseUse(1));
    assert!(!desk.about.is_over());
    desk.act(Act::ClosePreview(1));
    assert!(desk.about.is_over());
}

// When something goes wrong

#[test]
fn a_service_that_vanishes_leaves_every_window_usable() {
    let mut desk = Desk::new();
    desk.act(Act::ChangeProfile);
    desk.act(Act::Address(MIRA.into()));
    desk.about.act(Act::Go);
    desk.about.take_asks();
    desk.about.news(News::Gone);
    assert!(matches!(desk.step(), SourceStep::Failed(f) if f.code == Code::Unavailable));
    desk.news(News::Back);
    desk.act(Act::Go);
    assert_eq!(desk.about.desktops().len(), 1);
}

#[test]
fn a_preview_of_a_service_that_vanished_is_over() {
    let mut desk = Desk::new();
    desk.run_preview();
    desk.fake.jobs.clear();
    desk.news(News::Gone);
    assert!(desk.desktop().is_running(), "nobody knows yet");
    desk.news(News::Back);
    let state = &desk.desktop().preview.as_ref().unwrap().state;
    assert!(matches!(state, PreviewState::Stopped(_)));
}

#[test]
fn everything_is_there_again_after_a_restart() {
    let mut desk = reviewing();
    desk.act(Act::UseNow(1));
    desk.act(Act::ChangeBuild);
    desk.act(Act::Address("~/src".into()));
    let saved = serde_json::to_string(&desk.about.save()).unwrap();
    let job = desk
        .fake
        .finish(serde_json::json!({ "needs-restart": false }));
    assert_eq!(job.id, "job-2");
    let mut again = Desk::slow(desk.fake, serde_json::from_str(&saved).unwrap());
    again.settle();
    let desktop = again.desktop();
    assert_eq!(desktop.opened.snapshot, "sha256-9d1c");
    assert!(desktop.is_running() && !desktop.review);
    let using = desktop.using.as_ref().unwrap();
    assert_eq!(
        using.state,
        UseState::Done {
            needs_restart: false
        }
    );
    assert_eq!(again.about.dialog().unwrap().address, "~/src");
}

#[test]
fn a_state_from_another_version_is_no_problem() {
    let saved: Saved = serde_json::from_str(r#"{"windows": 3, "about-closed": false}"#).unwrap();
    assert!(About::new(Some(saved), None).is_about_open());
}

#[test]
fn it_opens_again_after_its_last_window_was_closed() {
    let saved: Saved = serde_json::from_str(r#"{"about-closed": true}"#).unwrap();
    assert!(About::new(Some(saved), None).is_about_open());
}
