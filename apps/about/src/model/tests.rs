//! The promises of docs/SHARING.md, "From someone else's setup to your own", and docs/SECURITY.md, "Rules".

use super::*;
use crate::offers::fake::{Fake as Offers, build, newer};
use doma_bus::types::{Pending, PendingState};
use doma_share::fake::{Fake, MIRA, difference, file, mira};

struct Desk {
    about: About,
    fake: Fake,
    waiting: Vec<Asked>,
    offers: Offers,
    pictures: Vec<Effect>,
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
            offers: Offers::default(),
            pictures: Vec::new(),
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
            for effect in self.about.take_effects() {
                match effect {
                    Effect::Ask(ticket, ask) => {
                        self.about.offered(ticket, self.offers.answer(&ask));
                    }
                    picture => self.pictures.push(picture),
                }
            }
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
        self.news(News::Job(job.into()));
        assert!(self.desktop().is_running());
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

/// A repository with these releases and branches.
fn offer(repository: &str, releases: &[&str], branches: &[&str]) -> (Place, BuildsAt) {
    let address = match repository {
        "" => doma_profile::OFFICIAL_REPOSITORY,
        address => address,
    };
    let release = |name: &&str| {
        let whole = match repository {
            "" => name.to_string(),
            address => format!("{address}#{name}"),
        };
        build(&whole, name, "a", "2026-12-25T10:00:00+01:00")
    };
    let builds = BuildsAt {
        repository: address.into(),
        releases: releases.iter().map(release).collect(),
        branches: branches.iter().map(|b| b.to_string()).collect(),
        commits: Vec::new(),
    };
    let place = Place {
        repository: repository.into(),
        branch: String::new(),
    };
    (place, builds)
}

const FORK: &str = "https://github.com/mira/doma";

impl Desk {
    fn with(offers: impl IntoIterator<Item = (Place, BuildsAt)>) -> Desk {
        let mut desk = Desk::new();
        desk.offers.at = offers.into_iter().collect();
        desk
    }
    fn asked_there(&self) -> Vec<&str> {
        let places = self.offers.asked.iter().filter_map(|ask| match ask {
            offers::Ask::At(place) => Some(place.repository.as_str()),
            _ => None,
        });
        places.collect()
    }
    fn remark(&self) -> String {
        self.about.remark().map_or_else(String::new, |r| r.text)
    }
    fn set_build(&self) -> Option<&str> {
        self.fake.done.iter().rev().find_map(|ask| match ask {
            Ask::Apply(changes) => match changes.as_slice() {
                [
                    Change::Set {
                        key,
                        value,
                        computers: Computers::All,
                    },
                ] if key == "build" => value.as_str(),
                _ => None,
            },
            _ => None,
        })
    }
}

#[test]
fn the_question_opens_on_the_present_source() {
    let official = doma_profile::OFFICIAL_REPOSITORY;
    for (build, source, name) in [
        ("1.0", Source::Releases, "Official releases"),
        (
            &format!("{official}#touchpad"),
            Source::Branch,
            "Official, touchpad branch",
        ),
        (
            &format!("{FORK}#v1.0"),
            Source::ForkReleases,
            "Fork releases",
        ),
        (
            &format!("{FORK}#next"),
            Source::ForkBranch,
            "Fork, next branch",
        ),
        ("A folder on this computer", Source::Folder, "Folder"),
    ] {
        let mut desk = Desk::new();
        desk.fake.setup.build = build.into();
        desk.news(News::Changed);
        assert_eq!(desk.about.build().0, name);
        desk.act(Act::ChangeBuild);
        let dialog = desk.about.origin().unwrap();
        assert_eq!(dialog.source, source, "{build}");
        if source.is_fork() {
            assert_eq!(dialog.repository, "mira/doma");
        }
        if matches!(source, Source::Branch | Source::ForkBranch) {
            assert_eq!(desk.about.branch_words(source), name);
        }
    }
}

#[test]
fn the_main_branch_can_be_used_before_anybody_answers_and_without_an_answer() {
    let old = Failure::new(Code::Unknown, "Too old.");
    for refuse in [None, Some(old)] {
        let mut desk = Desk::new();
        desk.act(Act::ChangeBuild);
        assert!(desk.asked_there().is_empty(), "nobody wanted to know yet");
        desk.about.act(Act::Source(Source::Branch));
        assert_eq!(desk.remark(), "Asking GitHub for its branches.");
        if refuse.is_some() {
            desk.offers.refuse = refuse;
            desk.settle();
            assert_eq!(desk.remark(), "Too old. You can still use main.");
        }
        assert!(desk.about.can_use_source());
        desk.act(Act::UseSource);
        assert_eq!(
            desk.set_build(),
            Some("https://github.com/darkcodi/doma-os#main")
        );
        assert_eq!(desk.fake.done.last(), Some(&Ask::Build));
        assert_eq!(desk.about.origin(), None);
    }
}

#[test]
fn a_branch_is_chosen_from_what_the_repository_has() {
    let hidden = "main\u{202e}";
    let branches = ["trunk", "-x", hidden, "a b", "next"];
    let mut desk = Desk::with([offer(FORK, &[], &branches)]);
    desk.act(Act::ChangeBuild);
    desk.act(Act::Source(Source::ForkBranch));
    for typed in ["m", "mira", "mira/", "mira/d", "mira/doma"] {
        desk.act(Act::Repository(typed.into()));
    }
    assert!(desk.asked_there().is_empty(), "never on each letter");
    desk.act(Act::RepositoryDone);
    desk.act(Act::RepositoryDone);
    assert_eq!(desk.asked_there(), [FORK]);
    // Names that could pretend to be something else are left out.
    let known = vec!["trunk".to_string(), "next".into()];
    assert_eq!(desk.about.branches(Source::ForkBranch), (known, 0));
    desk.act(Act::Branch(1));
    assert_eq!(
        desk.about.branch_words(Source::ForkBranch),
        "Fork, next branch"
    );
    desk.act(Act::UseSource);
    assert_eq!(desk.set_build(), Some("https://github.com/mira/doma#next"));
}

#[test]
fn a_fork_can_be_anywhere_and_its_newest_release_is_taken() {
    let elsewhere = "https://codeberg.org/mira/doma";
    let mut desk = Desk::with([offer(elsewhere, &["1.2", "1.1"], &["main"])]);
    desk.act(Act::ChangeBuild);
    desk.act(Act::Source(Source::ForkReleases));
    assert!(!desk.about.can_use_source());
    desk.act(Act::Repository("mira".into()));
    assert!(!desk.about.can_use_source());
    assert!(desk.remark().contains("owner/name"));
    desk.act(Act::Repository("codeberg.org/mira/doma".into()));
    // A click before anybody has asked goes on once the answer is there.
    desk.about.act(Act::UseSource);
    assert_eq!(desk.about.origin().unwrap().step, OriginStep::Waiting);
    assert_eq!(desk.remark(), "Asking codeberg.org for its releases.");
    desk.settle();
    assert_eq!(desk.set_build(), Some("https://codeberg.org/mira/doma#1.2"));
}

#[test]
fn without_a_release_there_is_nothing_to_use() {
    let mut desk = Desk::with([offer(FORK, &[], &["main"])]);
    desk.act(Act::ChangeBuild);
    desk.act(Act::Source(Source::ForkReleases));
    desk.act(Act::Repository("mira/doma".into()));
    desk.act(Act::UseSource);
    assert!(
        desk.remark()
            .starts_with("There is no release at mira/doma yet.")
    );
    assert!(!desk.about.can_use_source());
    assert!(desk.fake.done.is_empty());
}

#[test]
fn a_late_answer_changes_nothing_once_something_else_is_chosen() {
    let mut desk = Desk::with([offer("", &["1.0"], &["main"]), offer(FORK, &["1.2"], &[])]);
    desk.act(Act::ChangeBuild);
    desk.act(Act::Source(Source::ForkReleases));
    desk.act(Act::Repository("mira/doma".into()));
    desk.about.act(Act::UseSource);
    desk.about.act(Act::Source(Source::Releases));
    desk.settle();
    assert!(desk.fake.done.is_empty());
    assert!(desk.about.origin().is_some());
}

#[test]
fn the_present_source_is_no_change() {
    let mut desk = Desk::new();
    desk.act(Act::ChangeBuild);
    desk.act(Act::UseSource);
    assert_eq!(desk.about.origin(), None);
    assert!(desk.fake.done.is_empty());
    assert!(
        desk.offers.asked.contains(&offers::Ask::Look),
        "it looks for a newer one"
    );
}

fn at(text: &str) -> jiff::ZonedDateTime {
    text.parse().unwrap()
}

fn job(id: &str, kind: &str, state: JobState) -> Job {
    Job {
        kind: kind.into(),
        state,
        ..started(id.into())
    }
}

#[test]
fn a_newer_version_is_taken_and_then_built() {
    let now = at("2026-12-24T14:05:00+01:00[Europe/Vienna]");
    let mut desk = Desk::new();
    assert_eq!(
        desk.about.newer(&now).unwrap().title,
        "Doma can’t say what is new"
    );
    desk.offers.updates = Some(Updates::default());
    desk.news(News::StatusChanged);
    assert_eq!(desk.about.newer(&now).unwrap().title, "Not checked yet");

    desk.act(Act::Check);
    let newer_one = desk.about.newer(&now).unwrap();
    assert_eq!(
        (newer_one.text.as_str(), newer_one.check),
        ("Asking GitHub.", false)
    );
    desk.offers.updates = Some(newer());
    desk.news(News::Job(
        job("look-1", "look-for-updates", JobState::Done).into(),
    ));
    let newer_one = desk.about.newer(&now).unwrap();
    assert_eq!(newer_one.title, "Doma 1.0.1 is available");
    let text =
        "Fixes the slider for the volume. The download is about 130\u{a0}MB. Checked today 14:03.";
    assert_eq!((newer_one.text.as_str(), newer_one.update), (text, true));

    assert_eq!((newer_one.percent, newer_one.stop), (None, None));

    // Other things are newer, too, and nobody knows how much they are.
    desk.offers.updates = Some(Updates {
        download: None,
        ..newer()
    });
    desk.news(News::StatusChanged);
    let text = desk.about.newer(&now).unwrap().text;
    assert!(
        text.contains("Doma’s part of the download is about 130\u{a0}MB."),
        "{text}"
    );

    // It was tried, and it didn't work. That can be different the next time.
    desk.offers.updates = Some(Updates {
        trouble: Some("The new Krita doesn't start: it crashes at once.".into()),
        ..newer()
    });
    desk.news(News::StatusChanged);
    let newer_one = desk.about.newer(&now).unwrap();
    assert_eq!(
        newer_one.text,
        "It didn’t work on this computer: The new Krita doesn't start: it crashes at once. Nothing has changed, and \
         Update tries it again."
    );
    assert!(newer_one.update);

    // Nobody has uploaded its finished programs. The owner hears that first, and can take it all the same.
    let mut unfinished = newer();
    unfinished.compiles = true;
    desk.offers.updates = Some(unfinished);
    desk.news(News::StatusChanged);
    let newer_one = desk.about.newer(&now).unwrap();
    let title = "Doma 1.0.1 is available, but its finished programs aren’t there yet.";
    let text = "Update compiles Doma on this computer, which takes long. Checked today 14:03.";
    assert_eq!(
        (newer_one.title.as_str(), newer_one.text.as_str()),
        (title, text)
    );
    assert!(newer_one.update);

    desk.act(Act::Update);
    assert!(desk.about.newer(&now).unwrap().busy);
    assert!(desk.fake.done.is_empty(), "nothing to build yet");
    let done = job("update-1", "update", JobState::Done);
    desk.news(News::Job(done.clone().into()));
    desk.news(News::Job(done.into()));
    assert_eq!(desk.fake.done, [Ask::Build], "once");
    // What was added to a branch is another version of the same build.
    desk.fake.status.pending = vec![Pending {
        difference: difference(LOCK, "System update", false),
        state: PendingState::Built,
        snapshot: Some("sha256-78".into()),
        error: None,
        log: None,
    }];
    desk.news(News::StatusChanged);
    assert_eq!(desk.about.next_build().unwrap().text, "The update is ready");
    assert_eq!(desk.about.newer(&now), None);

    desk.fake.status.pending.clear();
    desk.offers.updates = Some(Updates {
        list: Vec::new(),
        ..newer()
    });
    desk.news(News::StatusChanged);
    let newer_one = desk.about.newer(&now).unwrap();
    assert_eq!(newer_one.title, "Doma is up to date");
    assert!(!newer_one.update);
}

#[test]
fn a_newer_version_on_its_way_can_be_stopped() {
    let now = at("2026-12-24T14:05:00+01:00[Europe/Vienna]");
    let mut desk = Desk::new();
    desk.offers.updates = Some(newer());
    desk.news(News::StatusChanged);
    let before = desk.about.newer(&now);
    let mut getting = job("update-1", "update", JobState::Running);
    getting.text = "Downloading, 52 MB of 130 MB".into();
    getting.percent = Some(40);
    // The second time, another window has begun it.
    for mine in [true, false] {
        if mine {
            desk.act(Act::Update);
        }
        desk.news(News::Job(getting.clone().into()));
        let newer_one = desk.about.newer(&now).unwrap();
        assert_eq!(
            newer_one.text,
            "Downloading, 52 MB of 130 MB. You can go on working."
        );
        assert_eq!((newer_one.percent, newer_one.stop), (Some(40), Some(true)));
        assert!(!newer_one.update && !newer_one.check);
        if mine {
            desk.act(Act::StopUpdate);
            assert_eq!(desk.fake.done, [Ask::Cancel("update-1".into())]);
            assert_eq!(desk.about.newer(&now).unwrap().stop, Some(false));
        }
        getting.state = JobState::Cancelled;
        desk.news(News::Job(getting.clone().into()));
        // As before the click, without a word about an error.
        assert_eq!(desk.about.newer(&now), before);
        assert_eq!(desk.about.trouble(), None);
        (getting.state, getting.id) = (JobState::Running, "update-2".into());
    }
    assert!(!desk.fake.done.contains(&Ask::Build));
}

#[test]
fn other_versions_are_releases_or_the_commits_of_a_branch() {
    let now = at("2026-12-26T14:05:00+01:00[Europe/Vienna]");
    let texts = |desk: &Desk| -> Vec<String> {
        let versions = desk.about.versions(&now).into_iter();
        versions.map(|version| version.text).collect()
    };
    let mut desk = Desk::with([offer("", &["1.0.1", "1.0"], &["main"])]);
    desk.about.act(Act::Versions);
    assert_eq!(texts(&desk), ["Asking GitHub"]);
    desk.settle();
    assert_eq!(
        texts(&desk),
        ["1.0.1  25 December", "1.0  25 December  (you have it)"]
    );
    desk.act(Act::Version("1.0".into()));
    assert!(desk.fake.done.is_empty(), "it is that one already");
    desk.act(Act::Version("1.0.1".into()));
    assert_eq!(desk.set_build(), Some("1.0.1"));

    let commit = |c: &str, time| build(&format!("{FORK}#{}", c.repeat(40)), "Hello", c, time);
    let (_, mut builds) = offer(FORK, &[], &["next"]);
    builds.commits = vec![
        commit("b", "2026-12-26T02:09:00+01:00"),
        commit("a", "2026-12-12T02:09:00+01:00"),
    ];
    let next = Place {
        repository: FORK.into(),
        branch: "next".into(),
    };
    let mut desk = Desk::with([(next, builds)]);
    desk.about.sources = Load::Ready(Sources {
        build: format!("{FORK}#next"),
        official_build: false,
        build_revision: Some("a".repeat(40)),
        build_time: None,
        profile: None,
    });
    desk.act(Act::Versions);
    assert_eq!(
        texts(&desk),
        [
            "bbbbbbb  Today 02:09",
            "aaaaaaa  12 December  (you have it)"
        ]
    );
    let first = desk.about.versions(&now)[0].build.clone().unwrap();
    desk.act(Act::Version(first));
    assert_eq!(
        desk.set_build(),
        Some(format!("{FORK}#{}", "b".repeat(40)).as_str())
    );
}

#[test]
fn another_build_waits_for_a_click() {
    let mut desk = Desk::new();
    desk.act(Act::ChangeBuild);
    desk.act(Act::Source(Source::ForkBranch));
    desk.act(Act::Repository("codeberg.org/mira/doma".into()));
    desk.act(Act::UseSource);

    let pending = |state, snapshot: Option<&str>| Pending {
        difference: difference("build", "Doma from codeberg.org/mira/doma", true),
        state,
        snapshot: snapshot.map(String::from),
        error: None,
        log: None,
    };
    desk.fake.setup.build = "https://codeberg.org/mira/doma#main".into();
    desk.fake.status.pending = vec![pending(PendingState::Building, None)];
    desk.news(News::Changed);
    let job = desk.fake.move_on(|job| job.percent = Some(40));
    desk.news(News::Job(job.into()));
    let next = desk.about.next_build().unwrap();
    assert_eq!(next.text, "Building codeberg.org/mira/doma#main");
    // The activation helper says so, if nobody has uploaded finished programs.
    let compiling = "Compiling Doma, which takes long";
    let job = desk.fake.move_on(|job| job.text = compiling.into());
    desk.news(News::Job(job.into()));
    assert_eq!(desk.about.next_build().unwrap().text, compiling);
    let job = desk.fake.move_on(|job| job.text = "Building mandb".into());
    desk.news(News::Job(job.into()));
    // One from before that waits for apps says nothing about it.
    let mut older = desk.fake.move_on(|_| {});
    (older.id, older.percent) = ("job-0".into(), Some(90));
    desk.news(News::Job(older.into()));
    let next = desk.about.next_build().unwrap();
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
fn a_folder_with_edits_goes_through_all_three_steps() {
    let mut desk = Desk::new();
    desk.fake.opened.insert(String::new(), mira());
    desk.act(Act::ChangeBuild);
    desk.act(Act::Source(Source::Folder));
    desk.act(Act::Folder("src/doma".into()));
    desk.act(Act::UseSource);
    assert!(matches!(
        desk.about.origin().unwrap().step,
        OriginStep::Failed(_)
    ));
    desk.act(Act::Folder("~/src/doma".into()));
    desk.about.act(Act::UseSource);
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

/// The service forgets the folder once the profile gets a build, also if that is the one it has named all the time.
#[test]
fn a_folder_makes_room_for_what_the_profile_names() {
    for running in [true, false] {
        let mut desk = Desk::with([offer("", &["1.0"], &["main"])]);
        if running {
            desk.about.sources = Load::Ready(Sources {
                build: "A folder on this computer".into(),
                official_build: false,
                build_revision: None,
                build_time: None,
                profile: None,
            });
        } else {
            // It was chosen, and couldn't be built.
            desk.fake.status.pending = vec![Pending {
                difference: difference("build", "Doma from a folder on this computer", true),
                state: PendingState::Failed,
                snapshot: None,
                error: None,
                log: None,
            }];
            desk.news(News::StatusChanged);
        }
        desk.act(Act::ChangeBuild);
        desk.act(Act::Source(Source::Releases));
        desk.act(Act::UseSource);
        assert_eq!(desk.set_build(), Some("1.0"), "running: {running}");
        assert_eq!(desk.fake.done.last(), Some(&Ask::Build));
    }
}

#[test]
fn with_an_older_service_the_way_from_a_folder_leads_through_the_review() {
    let mut desk = Desk::new();
    desk.offers.refuse = Some(Failure::new(Code::Unknown, "Too old."));
    desk.fake.opened.insert(String::new(), mira());
    desk.about.sources = Load::Ready(Sources {
        build: "A folder on this computer".into(),
        official_build: false,
        build_revision: None,
        build_time: None,
        profile: None,
    });
    desk.act(Act::ChangeBuild);
    desk.act(Act::Source(Source::Branch));
    desk.act(Act::UseSource);
    assert_eq!(desk.set_build(), None);
    assert!(desk.desktop().review);
}

#[test]
fn nobody_becomes_a_tester_by_choosing_the_releases() {
    let tag = format!("{}#1.0", doma_profile::OFFICIAL_REPOSITORY);
    let mut desk = Desk::with([offer("", &["1.1-rc1", "1.0", "0.9"], &["main"])]);
    desk.fake.setup.build = tag.clone();
    desk.about.sources = Load::Ready(Sources {
        build: tag,
        official_build: false,
        build_revision: Some("2".repeat(40)),
        build_time: None,
        profile: None,
    });
    desk.news(News::Changed);
    // Its lock file can name any code.
    assert_eq!(desk.about.build().0, "Doma 1.0, not an official release");
    desk.act(Act::ChangeBuild);
    desk.act(Act::UseSource);
    assert_eq!(desk.set_build(), Some("1.0"));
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
    assert_eq!(desk.pictures, [Effect::Picture(1, picture.into())]);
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
    assert!(about.dialog().is_some());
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
    desk.news(News::Job(job.into()));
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
    desk.news(News::Job(job.into()));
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
    assert_eq!(texts, ["Take it with me", "Throw away", "Stay"]);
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
    assert_eq!(desk.words().buttons[0].id, "take-it-with-me");
    desk.about.act(Act::Answer(0));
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
    desk.news(News::Job(job.into()));
    let state = &desk.desktop().preview.as_ref().unwrap().state;
    assert!(matches!(state, PreviewState::Stopped(_)));
    assert_eq!(desk.did(|a| matches!(a, Ask::EndPreview(_))), 0);
    desk.act(Act::ClosePreview(1));
    let ids: Vec<&str> = desk.words().buttons.iter().map(|b| b.id).collect();
    assert_eq!(ids, ["take-it-with-me", "throw-away"]);
    desk.press("take-it-with-me");
    assert!(desk.desktop().review, "it can be tried again");
}

#[test]
fn shutting_it_down_from_the_inside_lists_the_files_too() {
    let mut desk = Desk::new();
    desk.run_preview();
    let files = serde_json::json!({ "new-files": [{ "path": "~/a.txt", "size": 1 }] });
    let job = desk.fake.finish(files);
    desk.news(News::Job(job.into()));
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
                app: "explorer".into(),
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
        desk.words().buttons[1].default,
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
    desk.news(News::Job(job.into()));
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
    desk.news(News::Job(job.into()));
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
    desk.act(Act::Source(Source::ForkBranch));
    desk.act(Act::Repository("mira/doma".into()));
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
    let origin = again.about.origin().unwrap();
    assert_eq!(origin.source, Source::ForkBranch);
    assert_eq!(origin.repository, "mira/doma");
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
