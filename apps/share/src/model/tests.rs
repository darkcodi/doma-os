//! The promises of docs/SHARING.md, "Share", and docs/DESIGN.md, "Before anything risky".

use super::*;
use crate::ask::Entry;
use crate::fake::{Fake, file, warning};
use doma_bus::types::JobState;

/// The app and a service that answers when the test says so.
struct Desktop {
    share: Share,
    fake: Fake,
    waiting: Vec<Asked>,
}

impl Desktop {
    fn new() -> Desktop {
        let mut desktop = Desktop::slow(Fake::default(), None);
        desktop.settle();
        desktop
    }
    fn slow(fake: Fake, saved: Option<Saved>) -> Desktop {
        Desktop {
            share: Share::new(saved),
            fake,
            waiting: Vec::new(),
        }
    }
    fn act(&mut self, act: Act) {
        self.share.act(act);
        self.settle();
    }
    fn collect(&mut self) {
        self.waiting.append(&mut self.share.take_asks());
    }
    /// Answers everything, also what comes up while answering.
    fn settle(&mut self) {
        loop {
            self.collect();
            if self.waiting.is_empty() {
                return;
            }
            let asked = self.waiting.remove(0);
            let reply = self.fake.answer(&asked.ask);
            self.share.answer(asked.ticket, reply);
        }
    }
    fn news(&mut self, news: News) {
        self.share.news(news);
        self.settle();
    }
    fn cautions(&self) -> Vec<(&str, bool)> {
        self.share
            .rows()
            .iter()
            .filter_map(|row| match row {
                Row::Warning(c) => Some((c.title.as_str(), c.left_out)),
                _ => None,
            })
            .collect()
    }
    fn lines(&self) -> Vec<String> {
        self.share
            .rows()
            .iter()
            .filter_map(|row| match row {
                Row::Setting(s) => Some(format!("{} | {}", s.name, s.detail)),
                Row::Folder { name, detail, .. } | Row::File { name, detail, .. } => {
                    Some(format!("{name} | {detail}"))
                }
                Row::Missing { text } => Some(format!("needs {text}")),
                Row::Gone { path } => Some(format!("gone {path}")),
                Row::Warning(_) => None,
            })
            .collect()
    }
    fn shares(&self) -> usize {
        let shared = |a: &&Ask| matches!(a, Ask::Share(_));
        self.fake.done.iter().filter(shared).count()
    }
}

const TRAILER: &str = "~/Projects/film/trailer.mp4";
const ENV: &str = "~/Projects/film/.env";

#[test]
fn lists_everything_that_goes_along_as_in_the_mock() {
    let desktop = Desktop::new();
    assert_eq!(
        desktop.cautions(),
        [
            ("trailer.mp4 is 48 MB", false),
            (".env usually holds keys or passwords", false)
        ]
    );
    assert_eq!(
        desktop.lines(),
        [
            "Firefox | App",
            "Blender | App",
            "Super + Return | Opens Terminal",
            "Super + E | Opens Explorer",
            "Super + B | Opens Blender",
            "Printing | Service",
            "harbor.jpg | Wallpaper, 3.4 MB",
            "studio-notes.txt | 3 KB",
            "Projects | 134 MB in 312 files",
        ]
    );
    assert_eq!(
        desktop.share.stays_behind().as_deref(),
        Some("contract.pdf is encrypted, so it stays behind.")
    );
    assert_eq!(
        desktop.share.foot(),
        Foot::Quiet("Goes to codeberg.org/studio/my-desktop".into())
    );
}

#[test]
fn every_file_in_a_folder_can_be_seen() {
    let mut desktop = Desktop::new();
    let before = desktop.lines().len();
    desktop.act(Act::Unfold("~/Projects".into()));
    let lines = desktop.lines();
    assert_eq!(lines.len(), before + 312);
    assert!(lines.contains(&"film/trailer.mp4 | 48 MB".into()));
    desktop.act(Act::Unfold("~/Projects".into()));
    assert_eq!(desktop.lines().len(), before);
}

#[test]
fn nothing_leaves_before_the_click_and_then_exactly_what_was_reviewed() {
    let mut desktop = Desktop::new();
    assert_eq!(desktop.shares(), 0);
    let id = desktop.share.review().map(|r| r.id.clone());
    desktop.act(Act::Publish);
    assert_eq!(desktop.fake.done, [Ask::Share(id.unwrap())]);
    assert!(!desktop.share.main_button().enabled, "one at a time");
    desktop.act(Act::Publish);
    assert_eq!(desktop.shares(), 1);
}

#[test]
fn the_link_is_for_exactly_this_version() {
    let mut desktop = Desktop::new();
    desktop.act(Act::CopyLink);
    assert!(desktop.share.take_effects().is_empty(), "no link yet");

    desktop.act(Act::Publish);
    let link = "https://codeberg.org/studio/my-desktop/src/commit/9f31";
    let job = desktop.fake.finish(serde_json::json!({ "link": link }));
    desktop.news(News::Job(job));
    assert_eq!(
        desktop.share.foot(),
        Foot::Good("Published. The link opens exactly this version.".into())
    );
    desktop.act(Act::CopyLink);
    assert_eq!(desktop.share.take_effects(), [Effect::Copy(link.into())]);
    assert!(desktop.share.copied());
    // Nothing is published twice. The list leads to the link instead.
    desktop.act(Act::Back);
    assert_eq!(desktop.share.main_button().act, Act::Next);
    desktop.act(Act::Next);
    assert_eq!(desktop.share.page(), Page::Going);

    // Another content has no link, and going back to the first one has it again.
    desktop.act(Act::LeaveOut(TRAILER.into()));
    assert_eq!(desktop.share.link(), None);
    assert!(!desktop.share.copied());
    assert!(desktop.share.main_button().enabled);
    desktop.act(Act::PutBack(TRAILER.into()));
    assert_eq!(desktop.share.link(), Some(link));
}

#[test]
fn the_pages_come_one_after_the_other() {
    let mut desktop = Desktop::new();
    let page = |desktop: &Desktop| desktop.share.page();
    assert_eq!(page(&desktop), Page::How);
    desktop.act(Act::Form(Form::Image));
    desktop.act(Act::Next);
    assert_eq!(page(&desktop), Page::What);
    desktop.act(Act::Next);
    assert_eq!(desktop.share.place(), Some(&Dialog::Image));
    desktop.act(Act::Next);
    assert!(matches!(desktop.share.place(), Some(Dialog::Drives { .. })));
    desktop.act(Act::Back);
    desktop.act(Act::OnDrive(false));
    desktop.act(Act::Next);
    assert!(matches!(desktop.share.place(), Some(Dialog::Save(_))));
    desktop.act(Act::Next);
    assert_eq!((page(&desktop), desktop.shares()), (Page::Going, 1));
    desktop.act(Act::Back);
    assert_eq!(page(&desktop), Page::Going, "it is on its way");
    let job = desktop.fake.fail("failed", "The disk is full.");
    desktop.news(News::Job(job));
    assert_eq!(page(&desktop), Page::Going);
    desktop.act(Act::Back);
    assert_eq!(page(&desktop), Page::What);
    desktop.act(Act::Back);
    assert_eq!(page(&desktop), Page::How);
}

#[test]
fn a_file_that_is_left_out_can_be_put_back() {
    let mut desktop = Desktop::new();
    desktop.act(Act::LeaveOut(TRAILER.into()));
    assert_eq!(
        desktop.cautions(),
        [
            ("trailer.mp4 is 48 MB", true),
            (".env usually holds keys or passwords", false)
        ],
        "it stays in its place"
    );
    assert!(
        desktop
            .lines()
            .contains(&"Projects | 86 MB in 311 files".into())
    );
    let review = desktop.share.review().unwrap();
    assert!(review.files.iter().all(|f| f.path != TRAILER));
    desktop.act(Act::PutBack(TRAILER.into()));
    assert_eq!(desktop.cautions()[0], ("trailer.mp4 is 48 MB", false));
}

#[test]
fn leaving_out_shows_at_once_and_waits_for_the_new_review() {
    let mut desktop = Desktop::new();
    desktop.share.act(Act::LeaveOut(ENV.into()));
    assert!(desktop.cautions()[1].1);
    assert!(
        desktop
            .lines()
            .contains(&"Projects | 134 MB in 311 files".into())
    );
    assert!(!desktop.share.main_button().enabled);
    assert_eq!(
        desktop.share.foot(),
        Foot::Quiet("Checking the list".into())
    );
    desktop.share.act(Act::Publish);
    desktop.settle();
    assert_eq!(
        desktop.shares(),
        0,
        "a click before the review counts for nothing"
    );
    assert!(desktop.share.main_button().enabled);
}

#[test]
fn a_late_review_of_earlier_choices_never_shows() {
    let mut desktop = Desktop::new();
    desktop.share.act(Act::LeaveOut(TRAILER.into()));
    desktop.collect();
    desktop.share.act(Act::LeaveOut(ENV.into()));
    desktop.collect();
    assert_eq!(desktop.waiting.len(), 2);
    // The second answer is faster.
    for asked in std::mem::take(&mut desktop.waiting).into_iter().rev() {
        let reply = desktop.fake.answer(&asked.ask);
        desktop.share.answer(asked.ticket, reply);
    }
    let review = desktop.share.review().unwrap();
    assert!(
        review
            .files
            .iter()
            .all(|f| f.path != TRAILER && f.path != ENV)
    );
    assert!(desktop.share.main_button().enabled);
}

#[test]
fn the_setup_alone_carries_no_file() {
    let mut desktop = Desktop::new();
    desktop.act(Act::LeaveOut(TRAILER.into()));
    desktop.share.act(Act::Form(Form::SingleFile));
    // Even before the new review is there.
    for _ in 0..2 {
        assert_eq!(desktop.cautions(), []);
        assert_eq!(desktop.lines().len(), 7);
        assert_eq!(desktop.share.stays_behind(), None);
        desktop.settle();
    }
    desktop.act(Act::Form(Form::Bundle));
    assert_eq!(desktop.cautions()[0], ("trailer.mp4 is 48 MB", true));
}

#[test]
fn without_a_public_repository_doma_asks_for_one() {
    let mut fake = Fake::default();
    fake.setup.git.public = None;
    let mut desktop = Desktop::slow(fake, None);
    desktop.settle();
    let main = desktop.share.main_button();
    assert_eq!((main.id, main.enabled), ("share.choose-repository", true));
    desktop.act(main.act);
    assert_eq!(
        desktop.fake.done,
        [Ask::Show {
            app: "settings".into(),
            what: vec!["doma:settings/git".into()]
        }]
    );
    desktop.fake.setup.git.public = Some("https://example.org/studio/desk.git".into());
    desktop.news(News::Changed);
    assert_eq!(desktop.share.main_button().text, "Publish");
}

#[test]
fn entries_whose_file_is_gone_come_first_and_needs_come_last() {
    let mut desktop = Desktop::new();
    let mut review = desktop.share.review().unwrap().clone();
    review.gone = vec!["~/lost.txt".into()];
    review.missing = vec!["A sign-in to Tailscale".into()];
    desktop.share.news(News::Changed);
    for asked in desktop.share.take_asks() {
        let reply = match asked.ask {
            Ask::Review(..) => Ok(Answer::Review(Box::new(review.clone()))),
            ask => desktop.fake.answer(&ask),
        };
        desktop.share.answer(asked.ticket, reply);
    }
    let lines = desktop.lines();
    assert_eq!(lines.first().unwrap(), "gone ~/lost.txt");
    assert_eq!(lines.last().unwrap(), "needs A sign-in to Tailscale");
}

// Saving

#[test]
fn saves_a_bundle_under_a_name_that_is_free() {
    let mut desktop = Desktop::new();
    desktop.fake.folders.insert(
        "~/Documents".into(),
        vec![Entry {
            name: "my-desktop.doma".into(),
            folder: false,
            size: 1,
        }],
    );
    desktop.act(Act::Form(Form::Bundle));
    assert_eq!(
        desktop.cautions().len(),
        1,
        "no Git host, so nothing is too large"
    );
    desktop.act(Act::Save);
    let Some(Dialog::Save(place)) = desktop.share.dialog() else {
        panic!("no dialog")
    };
    assert_eq!(place.name.as_deref(), Some("my-desktop-2.doma"));
    assert_eq!(place.folder, "~/Documents");
    assert_eq!(desktop.shares(), 0);
    desktop.act(Act::SaveHere);
    assert_eq!(desktop.shares(), 1);
    assert_eq!(desktop.share.dialog(), None);

    let path = "~/Documents/my-desktop-2.doma";
    let job = desktop.fake.finish(serde_json::json!({ "path": path }));
    desktop.news(News::Job(job));
    assert_eq!(
        desktop.share.foot(),
        Foot::Good("Saved as Documents/my-desktop-2.doma".into())
    );
    desktop.act(Act::ShowResult);
    assert!(desktop.fake.done.contains(&Ask::Show {
        app: "explorer".into(),
        what: vec![path.into()]
    }));
    // The next one gets a review without that target, and works again.
    assert!(desktop.share.main_button().enabled);
}

#[test]
fn saves_a_folder_somewhere_else() {
    let mut desktop = Desktop::new();
    desktop.act(Act::Form(Form::Bundle));
    desktop.act(Act::Save);
    desktop.act(Act::AsFolder(true));
    assert!(matches!(
        desktop.share.dialog(),
        Some(Dialog::Save(SaveAs { name: Some(name), .. })) if name == "my-desktop"
    ));
    desktop.act(Act::SaveElsewhere);
    desktop.act(Act::Chooser(chooser::Act::Up));
    desktop.act(Act::Chooser(chooser::Act::Name("handover".into())));
    let folders = &mut desktop.fake.folders;
    folders.insert("~".into(), Vec::new());
    desktop.act(Act::Chooser(chooser::Act::Confirm));
    assert_eq!(desktop.shares(), 1);
    assert_eq!(desktop.share.save().folder.as_deref(), Some("~"));
}

#[test]
fn if_something_changed_meanwhile_nothing_leaves() {
    let mut desktop = Desktop::new();
    desktop.act(Act::Form(Form::Bundle));
    desktop.act(Act::Save);
    // Somebody adds a file between the list on screen and the click.
    desktop.fake.files.push(file("~/Projects/diary.txt", 2_000));
    desktop.act(Act::SaveHere);
    assert_eq!(desktop.shares(), 0);
    assert_eq!(desktop.share.foot(), Foot::Bad(CHANGED.into()));
    assert!(
        desktop
            .lines()
            .contains(&"Projects | 134 MB in 313 files".into())
    );
    desktop.act(Act::Save);
    desktop.act(Act::SaveHere);
    assert_eq!(desktop.shares(), 1, "now it was seen");
}

#[test]
fn a_file_that_changes_during_the_share_stops_it() {
    let mut desktop = Desktop::new();
    desktop.act(Act::Publish);
    desktop.fake.files.push(file("~/Projects/diary.txt", 2_000));
    let job = desktop.fake.fail("changed", "blocks.blend changed.");
    desktop.news(News::Job(job));
    assert_eq!(desktop.share.foot(), Foot::Bad(CHANGED.into()));
    assert!(
        desktop
            .lines()
            .contains(&"Projects | 134 MB in 313 files".into())
    );
    assert!(desktop.share.main_button().enabled);
}

// Other files, just this once

fn with_keys(desktop: &mut Desktop, passphrase: &str) {
    desktop.act(Act::Form(Form::Bundle));
    desktop.act(Act::OtherFiles);
    desktop.act(Act::Chooser(chooser::Act::Hidden(true)));
    desktop.act(Act::Chooser(chooser::Act::Choose([".ssh".into()].into())));
    desktop.act(Act::Chooser(chooser::Act::Confirm));
    desktop.act(Act::Passphrase(Passphrase::new(passphrase)));
    desktop.act(Act::Repeat(Passphrase::new(passphrase)));
}

#[test]
fn other_files_need_a_passphrase_typed_twice() {
    let mut desktop = Desktop::new();
    with_keys(&mut desktop, "");
    let trouble = |desktop: &Desktop| match desktop.share.dialog() {
        Some(Dialog::OtherFiles(files)) => files.trouble(),
        other => panic!("{other:?}"),
    };
    assert_eq!(trouble(&desktop), Some("Choose a passphrase."));
    desktop.act(Act::Passphrase(Passphrase::new("four small boats sail")));
    assert_eq!(trouble(&desktop), Some("Type the same passphrase twice."));
    desktop.act(Act::ExtrasDone);
    assert!(desktop.share.extra().paths.is_empty(), "not yet");
    desktop.act(Act::Repeat(Passphrase::new("four small boats sail")));
    assert_eq!(trouble(&desktop), None);

    desktop.share.act(Act::ExtrasDone);
    let asked = desktop.share.take_asks();
    let Some(Ask::Review(request, Some(passphrase))) = asked.last().map(|a| &a.ask) else {
        panic!("{asked:?}")
    };
    assert_eq!(request.extra, ["~/.ssh"]);
    assert!(!request.unencrypted);
    assert_eq!(passphrase.reveal(), "four small boats sail");
    // The passphrase is only on its way as a descriptor, never in the request.
    assert!(!serde_json::to_string(request).unwrap().contains("boats"));
}

#[test]
fn the_owner_can_turn_encryption_off() {
    let mut desktop = Desktop::new();
    with_keys(&mut desktop, "");
    desktop.act(Act::Encrypt(false));
    desktop.share.act(Act::ExtrasDone);
    let asked = desktop.share.take_asks();
    let Some(Ask::Review(request, None)) = asked.last().map(|a| &a.ask) else {
        panic!("{asked:?}")
    };
    assert!(request.unencrypted);
}

#[test]
fn add_without_a_choice_means_the_whole_home_folder() {
    let mut desktop = Desktop::new();
    with_keys(&mut desktop, "four small boats sail");
    let add = |desktop: &mut Desktop, names: &[&str]| {
        desktop.act(Act::AddFiles);
        let names = names.iter().map(|name| name.to_string()).collect();
        desktop.act(Act::Chooser(chooser::Act::Choose(names)));
        desktop.act(Act::Chooser(chooser::Act::Confirm));
    };
    add(&mut desktop, &[]);
    // It is in there already.
    add(&mut desktop, &["Projects"]);
    desktop.share.act(Act::ExtrasDone);
    let asked = desktop.share.take_asks();
    let Some(Ask::Review(request, Some(_))) = asked.last().map(|a| &a.ask) else {
        panic!("{asked:?}")
    };
    // The way that the profile service knows it, see its test `the_whole_home_folder_goes_along`.
    assert_eq!(request.extra, ["~/"]);
    // What is encrypted in the repository is among them, so nothing says that it stays behind.
    let setup = desktop.share.setup.clone().unwrap();
    assert!(stays_behind(&setup, &[]).is_some());
    let extra = [file("~/Projects/contract.pdf", 1)];
    assert_eq!(stays_behind(&setup, &extra), None);
}

#[test]
fn other_files_only_go_into_a_file_or_an_image() {
    let mut desktop = Desktop::new();
    with_keys(&mut desktop, "four small boats sail");
    desktop.act(Act::ExtrasDone);
    assert!(
        desktop
            .lines()
            .contains(&".ssh | 12 KB, just this once".into())
    );
    desktop.act(Act::Form(Form::Repository));
    assert!(!desktop.lines().iter().any(|l| l.contains("just this once")));
    let review = desktop.share.review().unwrap();
    assert!(review.extra.is_empty());
}

#[test]
fn a_restart_keeps_the_choices_and_forgets_the_passphrase() {
    let mut desktop = Desktop::new();
    with_keys(&mut desktop, "four small boats sail");
    desktop.act(Act::ExtrasDone);
    desktop.act(Act::LeaveOut(ENV.into()));
    let saved = serde_json::to_string(&desktop.share.save()).unwrap();
    assert!(!saved.contains("boats"));

    let mut again = Desktop::slow(Fake::default(), serde_json::from_str(&saved).unwrap());
    again.settle();
    again.act(Act::Next);
    assert_eq!(again.share.form(), Form::Bundle);
    assert_eq!(
        again.cautions(),
        [(".env usually holds keys or passwords", true)]
    );
    assert!(matches!(again.share.dialog(), Some(Dialog::OtherFiles(_))));
    again.act(Act::CloseDialog);
    assert!(!again.share.main_button().enabled);
    assert_eq!(
        again.share.foot(),
        Foot::Bad("The other files need a passphrase.".into())
    );
    assert!(again.share.review().unwrap().extra.is_empty());
}

#[test]
fn a_folder_brings_everything_in_it() {
    let mut desktop = Desktop::new();
    desktop.act(Act::Form(Form::Bundle));
    desktop.act(Act::OtherFiles);
    desktop.share.chosen(vec!["~/a/one".into(), "~/ab".into()]);
    desktop.act(Act::AddFiles);
    desktop.share.chosen(vec!["~/a".into(), "~/a/two".into()]);
    let Some(Dialog::OtherFiles(files)) = desktop.share.dialog() else {
        panic!()
    };
    assert_eq!(files.paths, ["~/ab", "~/a"]);
}

// Images and drives

fn at_the_drives(desktop: &mut Desktop) {
    desktop.act(Act::Form(Form::Image));
    desktop.act(Act::Save);
    desktop.act(Act::ToDrive);
}

#[test]
fn a_drive_is_named_and_confirmed_before_it_is_erased() {
    let mut desktop = Desktop::new();
    desktop.act(Act::Form(Form::Image));
    assert_eq!(
        desktop.share.image_words(),
        "It has 4.1 GB and starts on PCs with an Intel or AMD processor. Building it takes a while, and you can go on \
         working."
    );
    at_the_drives(&mut desktop);
    desktop.act(Act::ChooseDrive);
    let Some(Dialog::Erase(drive)) = desktop.share.dialog() else {
        panic!("{:?}", desktop.share.dialog())
    };
    assert_eq!(
        (drive.model.as_str(), size(drive.size).as_str()),
        ("Kingston DataTraveler", "32 GB")
    );
    assert_eq!(desktop.shares(), 0, "nothing is written before that");
    desktop.act(Act::Erase);
    assert_eq!(desktop.shares(), 1);
    let job = desktop.fake.finish(serde_json::json!({}));
    desktop.news(News::Job(job));
    assert_eq!(
        desktop.share.foot(),
        Foot::Good("Written to Kingston DataTraveler and checked. You can unplug it.".into())
    );
    // The next image doesn't go to the same drive without a question.
    assert_eq!(desktop.share.request().drive, None);
}

#[test]
fn unfree_software_on_an_image_is_named_and_stops_nobody() {
    let mut fake = Fake::default();
    let text =
        "The image contains unfree software: Steam. Whoever passes the image on redistributes it.";
    fake.warnings.push(doma_bus::types::Warning {
        path: None,
        ..warning("unfree", "", text)
    });
    let mut desktop = Desktop::slow(fake, None);
    desktop.act(Act::Form(Form::Image));
    let rows = desktop.share.rows();
    let caution = rows.iter().find_map(|row| match row {
        Row::Warning(caution) if caution.kind == "unfree" => Some(caution),
        _ => None,
    });
    let caution = caution.expect("a warning");
    assert_eq!(caution.title, "Some of the software is unfree");
    assert_eq!(caution.detail, text);
    assert!(!caution.can_be_left_out);
    desktop.act(Act::Save);
    assert!(matches!(desktop.share.dialog(), Some(Dialog::Image)));
}

#[test]
fn closing_the_question_writes_nothing() {
    let mut desktop = Desktop::new();
    at_the_drives(&mut desktop);
    desktop.act(Act::ChooseDrive);
    desktop.act(Act::CloseDialog);
    assert!(matches!(
        desktop.share.dialog(),
        Some(Dialog::Drives { .. })
    ));
    desktop.act(Act::CloseDialog);
    desktop.act(Act::CloseDialog);
    assert_eq!(desktop.share.dialog(), None);
    assert_eq!(desktop.shares(), 0);
}

#[test]
fn a_drive_that_is_too_small_cant_be_chosen() {
    let mut desktop = Desktop::new();
    desktop.fake.drives[0].size = 2_000_000_000;
    at_the_drives(&mut desktop);
    assert_eq!(desktop.share.chosen_drive(), None);
    desktop.act(Act::CloseDialog);
    desktop.act(Act::Mode(Mode::Lightweight));
    desktop.act(Act::ToDrive);
    assert!(desktop.share.chosen_drive().is_some());
}

#[test]
fn with_several_drives_none_is_chosen_for_you() {
    let mut desktop = Desktop::new();
    let mut other = desktop.fake.drives[0].clone();
    other.id = "usb-other".into();
    desktop.fake.drives.push(other);
    at_the_drives(&mut desktop);
    assert_eq!(desktop.share.chosen_drive(), None);
    desktop.act(Act::Drive("usb-other".into()));
    assert_eq!(desktop.share.chosen_drive().unwrap().id, "usb-other");
    // It is unplugged, and Doma looks again.
    desktop.fake.drives.pop();
    desktop.fake.drives.clear();
    desktop.act(Act::LookForDrives);
    assert_eq!(desktop.share.chosen_drive(), None);
}

// When something goes wrong

#[test]
fn a_failure_says_why_and_can_be_repeated() {
    let mut desktop = Desktop::new();
    desktop.act(Act::Publish);
    let text = "codeberg.org doesn’t know this computer’s key.";
    let job = desktop.fake.fail("not-reachable", text);
    desktop.news(News::Job(job));
    assert_eq!(desktop.share.foot(), Foot::Bad(text.into()));
    assert!(desktop.share.main_button().enabled);
    desktop.act(Act::Publish);
    assert_eq!(desktop.shares(), 2);
}

#[test]
fn a_refused_review_shows_its_reason_in_place_of_the_list() {
    let mut fake = Fake::default();
    let text = "This setup uses a Doma build from a folder on this computer.";
    fake.refuse
        .push(("Review", Failure::new(Code::Refused, text)));
    let mut desktop = Desktop::slow(fake, None);
    desktop.settle();
    assert_eq!(desktop.share.list_failure().unwrap().text, text);
    assert!(desktop.share.rows().is_empty());
    assert!(!desktop.share.main_button().enabled);
    desktop.act(Act::TryAgain);
    assert!(desktop.share.main_button().enabled);
}

#[test]
fn a_service_that_vanishes_while_publishing_leaves_no_doubt() {
    let mut desktop = Desktop::new();
    desktop.act(Act::Publish);
    desktop.news(News::Gone);
    assert_eq!(
        desktop.share.foot(),
        Foot::Busy {
            text: "Waiting for Doma’s service to come back".into(),
            percent: None
        }
    );
    // It is back and knows nothing about the job.
    desktop.fake.jobs.clear();
    desktop.news(News::Back);
    let Foot::Bad(text) = desktop.share.foot() else {
        panic!("{:?}", desktop.share.foot())
    };
    assert!(text.contains("Publish again"));
    assert!(desktop.share.main_button().enabled);
}

#[test]
fn a_service_that_vanishes_before_it_answers_is_asked_again() {
    let mut desktop = Desktop::slow(Fake::default(), None);
    desktop.collect();
    desktop.share.news(News::Gone);
    desktop.waiting.clear();
    assert!(!desktop.share.main_button().enabled);
    desktop.news(News::Back);
    assert_eq!(desktop.share.rows().len(), 11);
    assert!(desktop.share.main_button().enabled);
}

#[test]
fn the_app_can_be_closed_while_the_service_goes_on() {
    let mut desktop = Desktop::new();
    desktop.act(Act::Publish);
    let saved = desktop.share.save();
    let mut fake = desktop.fake;
    fake.finish(serde_json::json!({ "link": "https://example.org/9f31" }));
    let mut again = Desktop::slow(fake, Some(saved));
    again.settle();
    assert_eq!(again.share.link(), Some("https://example.org/9f31"));
}

#[test]
fn a_job_can_be_stopped() {
    let mut desktop = Desktop::new();
    desktop.act(Act::Publish);
    assert!(desktop.share.can_stop());
    desktop.act(Act::Stop);
    assert!(desktop.fake.done.contains(&Ask::Cancel("job-1".into())));
    let job = desktop.fake.move_on(|j| j.state = JobState::Cancelled);
    desktop.news(News::Job(job));
    assert_eq!(*desktop.share.handing(), Handing::Nothing);
    assert!(desktop.share.main_button().enabled);
}

#[test]
fn choices_wait_while_something_is_on_its_way() {
    let mut desktop = Desktop::new();
    desktop.act(Act::Publish);
    desktop.act(Act::Form(Form::Image));
    desktop.act(Act::LeaveOut(TRAILER.into()));
    assert_eq!(desktop.share.form(), Form::Repository);
    assert!(!desktop.cautions()[0].1);
}

#[test]
fn words_of_others_cant_pretend_to_be_a_line_of_their_own() {
    let mut desktop = Desktop::new();
    let path = "~/Projects/a\n\u{202e}gpj.exe";
    desktop.fake.files.push(file(path, 48_000_000));
    desktop.news(News::Changed);
    desktop.act(Act::Unfold("~/Projects".into()));
    let odd = |text: &str| text.contains(['\n', '\u{202e}']);
    assert!(!desktop.lines().iter().any(|l| odd(l)));
    assert!(!desktop.cautions().iter().any(|(title, _)| odd(title)));
}

/// Acceptance test 18: an included folder that is a Git repository, and a name of the owner's in the setup.
#[test]
fn only_what_can_stay_behind_can_be_left_out() {
    let history = "This is the history of a Git repository, and history is never shared.";
    let command = "The command \"/home/ana/bin/x\" contains \"ana\", the name of your account.";
    let fake = Fake {
        warnings: vec![
            warning("stays-behind", "~/Projects/film/.git", history),
            warning("name", "doma.toml", command),
            warning("name", "~/Projects/ana", "Its name contains \"ana\"."),
        ],
        ..Fake::default()
    };
    let mut desktop = Desktop::slow(fake, None);
    desktop.settle();
    let shown = |desktop: &Desktop| -> Vec<(String, bool)> {
        let rows = desktop.share.rows().iter();
        rows.filter_map(|row| match row {
            Row::Warning(c) if c.kind != "large" && c.kind != "looks-secret" => {
                Some((c.title.clone(), c.can_be_left_out))
            }
            _ => None,
        })
        .collect()
    };
    let setup = ("Your setup has a name of yours in it".to_string(), false);
    assert_eq!(
        shown(&desktop),
        [
            (".git stays behind".into(), false),
            setup.clone(),
            ("ana has a name of yours in it".into(), true),
        ]
    );
    // The setup alone is what goes into a chat, so this matters there most.
    desktop.act(Act::Form(Form::SingleFile));
    assert_eq!(shown(&desktop), [setup]);
}

/// The wallpaper was left out, and then another one was chosen in Control Panel. The service refuses to leave out what isn't
/// there, and Share must not be stuck with that, also after a restart.
#[test]
fn choices_that_no_longer_fit_start_from_everything_again() {
    let mut desktop = Desktop::new();
    desktop.act(Act::LeaveOut(TRAILER.into()));
    let saved = desktop.share.save();
    let text = "assets/old.jpg isn't part of this share, so it can't stay behind.";
    let refused = Failure::new(Code::Refused, text);
    let fake = Fake {
        refuse: vec![("Review", refused)],
        ..Fake::default()
    };
    let mut desktop = Desktop::slow(fake, Some(saved));
    desktop.settle();
    assert_eq!(desktop.share.list_failure(), None);
    assert_eq!(desktop.cautions()[0], ("trailer.mp4 is 48 MB", false));
    assert!(matches!(desktop.share.foot(), Foot::Bad(_)), "it says so");
    assert!(desktop.share.main_button().enabled);
    assert_eq!(desktop.shares(), 0);
}
