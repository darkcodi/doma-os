//! The promises of docs/SECURITY.md, "Rules", and of docs/INSTALLER.md about coming back.

use super::*;
use crate::fake::{Fake, REPOSITORY, studio};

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
        self.about.open_address(address.into());
        self.act(Act::Go);
    }
    fn review(&self) -> &Review {
        self.about.reviews().last().expect("a review")
    }
    fn step(&self) -> &SourceStep {
        &self.about.dialog().expect("the dialog").step
    }
    fn did(&self, what: impl Fn(&Ask) -> bool) -> usize {
        self.fake.done.iter().filter(|a| what(a)).count()
    }
}

// Which build and which profile run

#[test]
fn shows_what_is_running() {
    let desk = Desk::new();
    let about = &desk.about;
    assert_eq!(about.version(), "1.0");
    let build = ("Official releases".into(), "darkcodi/doma-os".into());
    assert_eq!(about.build(), build);
    let profile = ("Set up my animation studio".into(), "176c0b7".into());
    assert_eq!(about.profile(), profile);
    assert_eq!(about.computer(), Some("desktop"));
}

/// GitHub hands out the commits of a fork under the address of the original, so its lock file can say 1.0.
#[test]
fn a_fork_that_is_called_like_a_release_isnt_one() {
    let mut desk = Desk::new();
    desk.about.sources = Load::Ready(Sources {
        build: "1.0".into(),
        official_build: false,
        build_revision: Some("2".repeat(40)),
        build_time: None,
        profile: None,
    });
    assert_eq!(desk.about.build().0, "Doma 1.0, not an official release");
    assert_eq!(desk.about.version(), desk.about.build().0);
    assert_eq!(
        desk.about
            .commit(&at("2026-12-27T12:00:00+01:00[Europe/Berlin]")),
        "2222222"
    );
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
        assert_eq!(desk.about.build().0, "Official releases");
        assert!(desk.about.trouble().is_none());
    }
}

fn at(text: &str) -> jiff::ZonedDateTime {
    text.parse().unwrap()
}

#[test]
fn opening_shows_the_differences_and_does_nothing_else() {
    let mut desk = Desk::new();
    desk.open(REPOSITORY);
    assert_eq!(desk.about.dialog(), None);
    assert_eq!(desk.review().state, UseState::Reviewing);
    assert!(desk.fake.done.is_empty(), "nothing was started or changed");
}

#[test]
fn with_several_computers_doma_asks_which_one() {
    let mut desk = Desk::new();
    let several = Opened {
        computers: vec!["attic".into(), "studio".into()],
        ..studio()
    };
    desk.fake.opened.insert(REPOSITORY.into(), several);
    desk.open(REPOSITORY);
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
        .answer(asked[0].ticket, Ok(Answer::Opened(Box::new(studio()))));
    assert_eq!(desk.review().opened.snapshot, "sha256-9d1c");
}

#[test]
fn an_address_that_leads_nowhere_can_be_corrected() {
    let mut desk = Desk::new();
    desk.open("https://example.org/x");
    let text = "There is nothing at https://example.org/x.";
    assert!(matches!(desk.step(), SourceStep::Failed(f) if f.text == text));
    desk.act(Act::Address(REPOSITORY.into()));
    assert_eq!(*desk.step(), SourceStep::Typing);
    desk.act(Act::Go);
    assert_eq!(desk.about.reviews().len(), 1);
}

#[test]
fn a_late_answer_to_an_earlier_address_opens_nothing() {
    let mut desk = Desk::new();
    desk.about.open_address(REPOSITORY.into());
    desk.about.act(Act::Go);
    desk.collect();
    let late = desk.waiting.remove(0);
    desk.act(Act::Address("https://example.org/other".into()));
    let reply = desk.fake.answer(&late.ask);
    desk.about.answer(late.ticket, reply);
    assert!(desk.about.reviews().is_empty());

    desk.act(Act::Address(REPOSITORY.into()));
    desk.about.act(Act::Go);
    desk.collect();
    let late = desk.waiting.remove(0);
    desk.act(Act::CloseSource);
    desk.about
        .answer(late.ticket, Ok(Answer::Opened(Box::new(studio()))));
    assert!(desk.about.reviews().is_empty(), "the dialog was closed");
}

#[test]
fn another_program_can_ask_for_the_window_to_open_a_profile() {
    let about = About::new(None, Some(String::new()));
    assert!(!about.is_about_open());
    assert!(about.dialog().is_some());
    let mut about = about;
    about.take_asks();
    about.act(Act::CloseSource);
    assert!(about.is_over());
}

/// docs/SECURITY.md, "Sensitive settings": a build isn't official because it is called like one.
#[test]
fn a_build_is_checked_beside_the_review_and_nothing_waits_for_it() {
    let build = |text: &str| crate::fake::difference("build", text, true);
    let mut unchecked = studio();
    unchecked.official_build = false;
    unchecked.unchecked = Some(Unchecked::NotYet);
    unchecked
        .differences
        .insert(0, build("Doma 1.0. Not checked"));
    let mut desk = Desk::new();
    desk.fake
        .opened
        .insert(REPOSITORY.into(), unchecked.clone());
    desk.about.open_address(REPOSITORY.into());
    desk.about.act(Act::Go);
    let open = desk.about.take_asks().remove(0);
    let opened = Ok(Answer::Opened(Box::new(unchecked)));
    desk.about.answer(open.ticket, opened);
    let check = desk.about.take_asks().remove(0);
    assert_eq!(check.ask, Ask::CheckBuild("sha256-9d1c".into()));
    let first = |desk: &Desk| review::lines(&desk.review().opened, true).remove(1);
    let review::Line::Sensitive { text, meaning } = first(&desk) else {
        panic!("{:?}", first(&desk))
    };
    assert_eq!(text, "Doma 1.0. Not checked");
    assert!(meaning.starts_with("If it isn’t one"), "{meaning}");

    // The answer isn't there yet, and it starts anyway.
    desk.about.act(Act::UseNow(1));
    let asked = desk.about.take_asks();
    assert!(asked.iter().any(|a| matches!(a.ask, Ask::UseHere(_))));
    let checked = Ok(Answer::Opened(Box::new(studio())));
    desk.about.answer(check.ticket, checked);
    assert!(desk.review().opened.official_build);
    assert_eq!(desk.review().state, UseState::Working(None));
    let line = first(&desk);
    assert!(matches!(line, review::Line::Sensitive { text, .. } if text.starts_with("Super")));
}

fn reviewing() -> Desk {
    let mut desk = Desk::new();
    desk.open(REPOSITORY);
    desk
}

#[test]
fn a_review_and_a_click_come_before_anything_changes() {
    let mut desk = reviewing();
    assert_eq!(desk.did(|a| matches!(a, Ask::UseHere(_))), 0);

    // Somebody has pushed something meanwhile. What was shown is what gets used.
    let mut newer = studio();
    newer.snapshot = "sha256-newer".into();
    desk.fake.opened.insert(REPOSITORY.into(), newer);
    desk.act(Act::UseNow(1));
    let used = Ask::UseHere("sha256-9d1c".into());
    assert_eq!(desk.fake.done.last(), Some(&used));
    desk.act(Act::UseNow(1));
    assert_eq!(desk.did(|a| *a == used), 1, "a second click does nothing");
    let done = serde_json::json!({ "generation": 13, "needs-restart": true });
    let job = desk.fake.finish(done);
    desk.news(News::Job(job.into()));
    assert_eq!(
        desk.review().state,
        UseState::Done {
            needs_restart: true,
            open_to_strangers: false
        }
    );
}

#[test]
fn this_computer_gets_another_name() {
    let mut desk = Desk::new();
    let renames = |desk: &Desk| {
        desk.did(|ask| matches!(ask, Ask::Apply(changes) if matches!(changes[..], [Change::RenameComputer { .. }])))
    };
    assert_eq!(desk.about.typed_name(), "desktop");
    assert!(!desk.about.can_rename(), "there is no new name yet");
    desk.act(Act::TypeName("My Studio".into()));
    desk.act(Act::Rename);
    assert!(desk.about.name_problem().unwrap().contains("small letters"));
    assert_eq!(renames(&desk), 0);
    desk.act(Act::ForgetName);
    assert_eq!(
        (desk.about.typed_name(), desk.about.name_problem()),
        ("desktop", None)
    );
    desk.act(Act::TypeName(" studio ".into()));
    desk.act(Act::Rename);
    let change = Change::RenameComputer {
        from: "desktop".into(),
        to: "studio".into(),
    };
    assert_eq!(desk.did(|ask| *ask == Ask::Apply(vec![change.clone()])), 1);
    assert_eq!(desk.did(|ask| *ask == Ask::Build), 1);
}

#[test]
fn a_failed_switch_says_why_and_can_be_repeated() {
    let mut desk = reviewing();
    desk.act(Act::UseNow(1));
    let job = desk.fake.fail("failed", "The previous version is back.");
    desk.news(News::Job(job.into()));
    assert!(
        matches!(&desk.review().state, UseState::Failed(f) if f.text == "The previous version is back.")
    );
    assert!(desk.review().can_confirm());
}

// When something goes wrong

#[test]
fn a_service_that_vanishes_leaves_every_window_usable() {
    let mut desk = Desk::new();
    desk.about.open_address(REPOSITORY.into());
    desk.about.act(Act::Go);
    desk.about.take_asks();
    desk.about.news(News::Gone);
    assert!(matches!(desk.step(), SourceStep::Failed(f) if f.code == Code::Unavailable));
    desk.news(News::Back);
    desk.act(Act::Go);
    assert_eq!(desk.about.reviews().len(), 1);
}

#[test]
fn everything_is_there_again_after_a_restart() {
    let mut desk = reviewing();
    desk.act(Act::UseNow(1));
    let saved = serde_json::to_string(&desk.about.save()).unwrap();
    let done = serde_json::json!({ "needs-restart": false });
    desk.fake.finish(done);
    let mut again = Desk::slow(desk.fake, serde_json::from_str(&saved).unwrap());
    again.settle();
    let review = again.review();
    assert_eq!(review.opened.snapshot, "sha256-9d1c");
    assert_eq!(
        review.state,
        UseState::Done {
            needs_restart: false,
            open_to_strangers: false
        }
    );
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
