//! The promises of docs/INSTALLER.md, one test each.

mod common;

use common::{Bench, good, network};
use doma_installer_app::engine::*;
use doma_installer_app::fake;
use doma_installer_app::model::*;

fn wrong_passphrase() -> Trouble {
    Trouble::new(
        TroubleKind::WrongSecret,
        "That isn't the passphrase.",
        "Try again.",
    )
}

#[test]
fn the_window_opens_before_anything_has_answered() {
    let bench = Bench::new();
    assert_eq!(bench.model.page(), Page::Desktop);
    assert_eq!(bench.model.status(), "No disk has been changed.");
    // The hardware is checked and the drive is read at once, beside the first page.
    for wanted in [Ask::Hardware, Ask::Drive, Ask::Disks] {
        assert!(
            bench.open.iter().any(|(_, ask)| *ask == wanted),
            "{wanted:?}"
        );
    }
}

#[test]
fn seven_steps_in_the_documented_order() {
    let mut bench = Bench::new();
    let numbered: Vec<_> = bench
        .model
        .outline()
        .iter()
        .filter_map(|line| Some((line.number?, line.key, line.writes)))
        .collect();
    let expected = [
        (1, "hardware", false),
        (2, "drive", false),
        (3, "disk", false),
        (4, "confirm", false),
        (5, "partition", true),
        (6, "set-up", true),
        (7, "install", true),
    ];
    assert_eq!(numbered, expected);
    bench.installing();
    for (step, busy) in [
        (Step::Partition, "partition"),
        (Step::SetUp, "set-up"),
        (Step::Install, "install"),
    ] {
        let progress = Progress {
            text: "Working".into(),
            percent: Some(40),
        };
        bench.report(
            |ask| matches!(ask, Ask::Install(_)),
            Report::Step(step, progress),
        );
        let outline = bench.model.outline();
        let current: Vec<_> = outline
            .iter()
            .filter(|line| line.current)
            .map(|line| line.key)
            .collect();
        assert_eq!(current, [busy]);
    }
    bench.say(Answer::Installed(Ok(Installed::default())));
    assert!(bench.model.installed.is_some());
    assert!(
        bench
            .model
            .outline()
            .iter()
            .all(|line| line.mark == Mark::Done)
    );
}

#[test]
fn nothing_is_written_before_the_last_question_is_answered() {
    let mut bench = Bench::new();
    bench.up_to_confirm();
    bench.act(Act::Install);
    assert_eq!(bench.model.question(), None, "there is no passphrase yet");
    bench.type_passphrase().act(Act::Install);
    let Some(Question::Erase(disk)) = bench.model.question() else {
        panic!("no question")
    };
    assert_eq!(disk.model, "Samsung SSD 980");
    assert!(bench.orders.is_empty());

    bench.act(Act::No);
    assert!(bench.model.question().is_none() && bench.orders.is_empty());

    bench.act(Act::Install).act(Act::Yes);
    let order = &bench.orders[0];
    assert_eq!(order.disk, fake::disks()[0]);
    assert_eq!(
        order.wanted.which,
        Which::New {
            name: "thinkpad-t460s".into(),
            without: vec![]
        }
    );
    assert_eq!(
        (
            order.account.login.as_str(),
            order.account.full_name.as_str()
        ),
        ("ana", "Ana Lindqvist")
    );
    assert_eq!(
        order.passphrase.as_ref().map(Secret::expose),
        Some("correct horse battery staple")
    );
}

#[test]
fn canceling_before_step_5_stops_everything_and_changes_nothing() {
    for pages in 0..4 {
        let mut bench = Bench::new();
        bench.act(Act::Next);
        for _ in 0..pages {
            bench.settle().type_password().act(Act::Next);
        }
        bench.act(Act::Cancel);
        assert!(bench.closed);
        assert!(bench.open.is_empty(), "still running: {:?}", bench.open);
        assert!(bench.orders.is_empty());
        assert_eq!(bench.model.status(), "No disk has been changed.");
    }
}

#[test]
fn a_failed_check_keeps_the_owner_from_going_on() {
    let mut bench = Bench::new();
    let mut hardware = fake::hardware();
    hardware.checks[1].verdict = Verdict::Stops;
    bench.say(Answer::Hardware(Ok(hardware))).settle();
    // It is known from the first page on, and doesn't stop the owner from filling in the rest.
    let notice = bench.model.notice().expect("a notice");
    assert_eq!(notice.about, Some(Page::Hardware));
    bench
        .act(Act::Next)
        .act(Act::Next)
        .act(Act::FullName("Ana".into()))
        .type_password()
        .act(Act::Next);
    assert_eq!(bench.model.page(), Page::Hardware);
    bench.settle().act(Act::Next).act(Act::Go(Page::Disk));
    assert_eq!(bench.model.page(), Page::Hardware);
    // After a change in the firmware, or a new disk, it can be checked again.
    bench
        .act(Act::CheckHardware)
        .say(Answer::Hardware(Ok(fake::hardware())))
        .act(Act::Next);
    assert_eq!(bench.model.page(), Page::Drive);
}

#[test]
fn the_drive_is_checked_while_the_owner_fills_in_the_rest() {
    let mut bench = Bench::new();
    bench.settle().act(Act::Next);
    assert_eq!(bench.model.page(), Page::Computer);
    assert!(
        bench.open.is_empty(),
        "what to check depends on the computer"
    );
    bench.act(Act::Next);
    let ticket = bench
        .ticket(|ask| matches!(ask, Ask::Verify(_)))
        .expect("a check");
    let progress = Progress {
        text: "Checking Firefox".into(),
        percent: Some(43),
    };
    bench.hear(News::Report(ticket, Report::Progress(progress)));
    let line = bench
        .model
        .outline()
        .into_iter()
        .find(|line| line.key == "drive")
        .unwrap();
    assert_eq!(line.mark, Mark::Busy(Some(43)));

    // Another choice of apps needs another check. The first one is stopped, and a late answer doesn't count.
    bench
        .act(Act::Back)
        .act(Act::App {
            name: "blender".into(),
            wanted: false,
        })
        .act(Act::Next);
    assert!(bench.stopped.iter().any(|(stopped, _)| *stopped == ticket));
    bench.hear(News::Answer(ticket, Box::new(Answer::Verified(Ok(())))));
    assert!(bench.model.verified.is_waiting());
    let Some((_, Ask::Verify(wanted))) = bench.open.last() else {
        panic!("no new check")
    };
    assert_eq!(
        wanted.which,
        Which::New {
            name: "thinkpad-t460s".into(),
            without: vec!["blender".into()]
        }
    );

    // The same choice again doesn't start over.
    let open = bench.open.clone();
    bench.act(Act::Back).act(Act::Next);
    assert_eq!(bench.open, open);
}

#[test]
fn an_interrupted_download_goes_on_when_the_network_is_back() {
    let mut bench = Bench::new();
    bench.say(Answer::Drive(Ok(Drive {
        missing: 6_000_000_000,
        ..fake::drive(fake::someone_elses())
    })));
    bench.act(Act::Next);
    assert_eq!(
        bench.model.page(),
        Page::Network,
        "something has to be downloaded"
    );
    bench.act(Act::Next);
    assert_eq!(bench.model.page(), Page::Network);
    bench.hear(network(true)).act(Act::Next).act(Act::Next);
    assert_eq!(bench.model.page(), Page::Account);

    let trouble = Trouble::new(
        TroubleKind::Network,
        "The connection broke.",
        "Connect again.",
    );
    bench.say(Answer::Verified(Err(trouble)));
    assert!(
        !bench
            .open
            .iter()
            .any(|(_, ask)| matches!(ask, Ask::Verify(_))),
        "it doesn't try forever"
    );
    bench.hear(network(false)).hear(network(true));
    assert!(bench.model.verified.is_waiting());
    assert!(bench.orders.is_empty());
}

#[test]
fn from_the_owners_repository_with_a_key_to_add_and_a_version_to_choose() {
    let mut bench = Bench::new();
    bench.settle().act(Act::Source(Source::Repository));
    bench
        .say(Answer::GitKey(Ok(fake::GIT_KEY.into())))
        .act(Act::CopyKey);
    assert_eq!(bench.copied, [fake::GIT_KEY]);
    bench.act(Act::Next).hear(network(true)).act(Act::Next);
    assert_eq!(bench.model.page(), Page::Repository);

    bench.act(Act::Connect);
    assert!(bench.open.is_empty(), "there is no address yet");
    bench
        .act(Act::Address(
            "  git@codeberg.org:studio/doma-profile.git ".into(),
        ))
        .act(Act::Connect);
    let trouble = Trouble::new(
        TroubleKind::UnknownKey,
        "codeberg.org doesn't know this key yet.",
        "Add it there.",
    );
    bench.say(Answer::Versions(Err(trouble))).act(Act::Next);
    assert_eq!(bench.model.page(), Page::Repository);
    bench.act(Act::Connect);
    let asked = Ask::Versions {
        address: "git@codeberg.org:studio/doma-profile.git".into(),
        words: None,
    };
    assert_eq!(bench.open.last().unwrap().1, asked);
    bench.say(Answer::Versions(Ok(fake::versions())));

    // The newest version is picked at first. Another choice makes a late answer about the first one worthless.
    let first = bench
        .ticket(|ask| matches!(ask, Ask::Offer { .. }))
        .unwrap();
    bench.act(Act::PickVersion("41b7e90".into()));
    bench.hear(News::Answer(
        first,
        Box::new(Answer::Offer(Ok(fake::someone_elses()))),
    ));
    assert!(bench.model.offer().is_none());
    bench.say(Answer::Offer(Ok(fake::own()))).act(Act::Next);
    assert_eq!(bench.model.page(), Page::Computer);
}

fn at_the_computer(bench: &mut Bench) -> &mut Bench {
    let mut offer = fake::own();
    offer.locked_secrets = true;
    bench
        .say(Answer::Drive(Ok(fake::drive(offer))))
        .settle()
        .act(Act::Next)
}

#[test]
fn a_new_computer_gets_a_name_and_may_leave_out_apps() {
    let mut bench = Bench::new();
    // Nobody has been in this setup before.
    let mut offer = fake::own();
    offer.computers.clear();
    bench
        .say(Answer::Drive(Ok(fake::drive(offer))))
        .settle()
        .act(Act::Next);
    assert_eq!(bench.model.known, None);
    assert_eq!(bench.model.computer_name(), "thinkpad-t460s");
    for (name, part) in [("", "Give"), ("My PC", "Small letters")] {
        bench.act(Act::ComputerName(name.into())).act(Act::Next);
        assert_eq!(bench.model.page(), Page::Computer);
        let problem = bench.model.computer_name_problem().unwrap();
        assert!(problem.contains(part), "{problem}");
    }
    bench.act(Act::ComputerName("studio".into())).act(Act::App {
        name: "gimp".into(),
        wanted: false,
    });
    bench
        .act(Act::App {
            name: "no-such-app".into(),
            wanted: false,
        })
        .act(Act::Next);
    let Some((_, Ask::Verify(wanted))) = bench.open.last() else {
        panic!("no check")
    };
    assert_eq!(
        wanted.which,
        Which::New {
            name: "studio".into(),
            without: vec!["gimp".into()]
        }
    );
}

#[test]
fn this_computer_takes_the_place_of_one_in_the_profile() {
    let mut bench = Bench::new();
    at_the_computer(&mut bench);
    assert!(bench.model.known.is_none());
    assert!(!bench.model.locked_secrets());
    assert!(!bench.model.account_is_known());
    bench.act(Act::ComputerName("desktop".into()));
    assert!(bench.model.computer_name_problem().is_some());
    bench.act(Act::PickComputer("thinkpad".into()));
    assert_eq!(bench.model.computer_name(), "thinkpad");
    bench.act(Act::PickComputer("no-such-computer".into()));
    assert_eq!(bench.model.computer_name(), "thinkpad", "nobody new");
    bench.act(Act::PickComputer("desktop".into()));
    assert!(
        bench
            .model
            .offered_apps()
            .iter()
            .any(|app| app.title == "Blender")
    );
    bench.act(Act::Next);
    assert_eq!(
        bench.open.last().unwrap().1,
        Ask::Verify(Wanted {
            keyboard: None,
            time_zone: "Europe/Berlin".into(),
            desktop: Desktop::Drive,
            which: Which::Known {
                name: "desktop".into()
            },
        })
    );
    // The profile says who signs in. Only the password is asked for.
    assert!(bench.model.account_is_known());
    assert_eq!(bench.model.login(), "ana");
    bench.type_password().act(Act::Next);
    assert_eq!(bench.model.page(), Page::Hardware);
}

#[test]
fn secrets_open_with_the_recovery_key_now_or_later() {
    let mut bench = Bench::new();
    at_the_computer(&mut bench)
        .act(Act::PickComputer("desktop".into()))
        .act(Act::Next)
        .type_password()
        .act(Act::Next)
        .settle()
        .act(Act::Next);
    assert_eq!(bench.model.page(), Page::Drive);
    bench
        .act(Act::RecoveryKey(Secret::new("no")))
        .act(Act::Next);
    assert_eq!(
        bench.model.page(),
        Page::Drive,
        "a typed key has to be tried"
    );
    bench
        .act(Act::OpenSecrets)
        .say(Answer::RecoveryKey(Err(wrong_passphrase())));
    // Without the key, Doma works as well.
    bench
        .act(Act::RecoveryKey(Secret::default()))
        .act(Act::Next);
    assert_eq!(bench.model.page(), Page::Disk);

    bench
        .act(Act::PickDisk(fake::disks()[0].id.clone()))
        .settle()
        .act(Act::Next);
    bench.type_passphrase().act(Act::Install).act(Act::Yes);
    assert_eq!(bench.orders[0].recovery_key, None);
    bench.say(Answer::Installed(Ok(Installed {
        locked: true,
        ..Installed::default()
    })));
    assert!(bench.model.installed.as_ref().unwrap().locked);
}

#[test]
fn no_disk_is_chosen_for_the_owner() {
    let mut bench = Bench::new();
    bench
        .settle()
        .act(Act::Next)
        .act(Act::Next)
        .act(Act::FullName("Ana".into()))
        .type_password();
    bench.act(Act::Next).settle().act(Act::Next).act(Act::Next);
    assert_eq!(bench.model.page(), Page::Disk);
    assert_eq!(bench.model.disk(), None);
    // A disk that can't be used can't be chosen: the drive itself, or one that is too small.
    for disk in &fake::disks()[1..] {
        bench.act(Act::PickDisk(disk.id.clone())).act(Act::Next);
        assert_eq!((bench.model.page(), bench.model.disk()), (Page::Disk, None));
    }
}

#[test]
fn a_disk_that_was_pulled_out_is_never_erased() {
    let mut bench = Bench::new();
    bench
        .up_to_confirm()
        .type_passphrase()
        .act(Act::Back)
        .act(Act::LookForDisks);
    let late = bench.ticket(|ask| *ask == Ask::Disks).unwrap();
    // While the list is read again, the disk isn't sure, and the last question can't come up.
    bench.act(Act::Next).act(Act::Install);
    assert_eq!(bench.model.question(), None);
    bench.answer(late, Answer::Disks(Ok(fake::disks()[1..].to_vec())));
    assert_eq!((bench.model.page(), bench.model.disk()), (Page::Disk, None));
    bench.act(Act::Yes);
    assert!(bench.orders.is_empty());
}

#[test]
fn a_different_disk_under_the_same_path_is_asked_about_again() {
    let mut bench = Bench::new();
    bench.up_to_confirm().type_passphrase().act(Act::Install);
    assert!(bench.model.question().is_some());
    // Only an engine that reports disks by itself could do this. The answer still belongs to the old disk.
    let mut other = fake::disks();
    other[0].model = "Another disk".into();
    let (mut model, _) = (bench.model.clone(), ());
    model.disks = Load::Ready(other);
    let work = model.act(Act::Yes);
    assert!(work.is_empty(), "{work:?}");
}

#[test]
fn encryption_is_on_unless_the_owner_turns_it_off() {
    let mut bench = Bench::new();
    bench.up_to_confirm();
    assert!(bench.model.encrypted());
    bench
        .act(Act::Passphrase(Secret::new("a")))
        .act(Act::PassphraseAgain(Secret::new("b")));
    assert_eq!(
        bench.model.passphrase_problem(),
        Some("The two passphrases differ.")
    );
    bench.act(Act::Encrypt(false));
    let Some((
        _,
        Ask::Plan {
            encrypted: false, ..
        },
    )) = bench.open.last()
    else {
        panic!("no new plan")
    };
    bench.settle().act(Act::Install).act(Act::Yes);
    assert_eq!(bench.orders[0].passphrase, None);
}

#[test]
fn stopping_before_the_disk_changed_leaves_the_computer_as_it_was() {
    let mut bench = Bench::new();
    bench.installing().act(Act::Cancel);
    assert_eq!(bench.model.question(), Some(&Question::Stop));
    bench.act(Act::Yes);
    let (ticket, ask) = bench.stopped.last().cloned().unwrap();
    assert!(matches!(ask, Ask::Install(_)));
    let cancelled = Trouble {
        kind: TroubleKind::Cancelled,
        ..Trouble::default()
    };
    bench.hear(News::Answer(
        ticket,
        Box::new(Answer::Installed(Err(cancelled))),
    ));
    assert_eq!(bench.model.page(), Page::Confirm);
    assert!(bench.model.work.is_none());
    assert_eq!(bench.model.status(), "No disk has been changed.");
    assert!(
        bench
            .model
            .notice()
            .unwrap()
            .text
            .contains("No disk has been changed")
    );
}

#[test]
fn a_failure_after_erasing_says_so_and_offers_ways_on() {
    let mut bench = Bench::new();
    let install = |ask: &Ask| matches!(ask, Ask::Install(_));
    bench.installing().report(install, Report::DiskChanged);
    assert_eq!(bench.model.status(), "Samsung SSD 980 has been erased.");
    bench.report(install, Report::Step(Step::Install, Progress::default()));
    // A late report never moves the steps back.
    bench.report(install, Report::Step(Step::SetUp, Progress::default()));
    assert_eq!(bench.model.work.as_ref().unwrap().step, Step::Install);

    let mut trouble = Trouble::new(
        TroubleKind::Other,
        "The disk stopped answering.",
        "Check its cable.",
    );
    trouble.details = "I/O error".into();
    bench
        .say(Answer::Installed(Err(trouble)))
        .act(Act::CopyDetails);
    assert_eq!(
        bench.copied,
        ["The disk stopped answering.\n\nCheck its cable.\n\nI/O error"]
    );
    assert_eq!(bench.model.outline().last().unwrap().mark, Mark::Trouble);

    bench.act(Act::Retry);
    assert_eq!(bench.orders.len(), 2);
    assert_eq!(bench.orders[0], bench.orders[1]);
    bench
        .say(Answer::Installed(Err(Trouble::default())))
        .act(Act::OtherDisk);
    assert_eq!((bench.model.page(), bench.model.disk()), (Page::Disk, None));
    assert_eq!(
        bench.model.status(),
        "Samsung SSD 980 has been erased.",
        "that stays true"
    );
}

#[test]
fn an_engine_that_vanishes_is_a_failure_and_no_silence() {
    let mut bench = Bench::new();
    let tickets: Vec<_> = bench.open.iter().map(|(ticket, _)| *ticket).collect();
    for ticket in tickets {
        bench.hear(News::Lost(ticket));
    }
    assert!(bench.model.hardware.trouble().is_some() && bench.model.disks.trouble().is_some());
    assert!(
        bench
            .model
            .obstacle()
            .unwrap()
            .contains("stopped without an answer")
    );

    let mut bench = Bench::new();
    bench.installing();
    let ticket = bench.ticket(|ask| matches!(ask, Ask::Install(_))).unwrap();
    bench.hear(News::Lost(ticket));
    let work = bench.model.work.as_ref().unwrap();
    assert!(work.failed.is_some());
    assert_eq!(
        bench.model.status(),
        "Samsung SSD 980 has been erased.",
        "nobody knows, so assume the worst"
    );
}

#[test]
fn a_restarted_window_has_everything_but_the_passwords() {
    let mut bench = Bench::new();
    bench
        .up_to_confirm()
        .type_passphrase()
        .act(Act::Encrypt(false))
        .act(Act::Encrypt(true));
    let saved = serde_json::to_value(bench.model.save()).unwrap();
    let text = saved.to_string();
    for secret in ["ship ahoy", "correct horse"] {
        assert!(!text.contains(secret), "{text}");
    }
    let mut again = Bench::saved(Some(&saved));
    assert_eq!(again.model.page(), Page::Account);
    again.settle();
    assert_eq!(again.model.full_name(), "Ana Lindqvist");
    assert_eq!(again.model.login(), "ana");
    assert_eq!(again.model.computer_name(), "thinkpad-t460s");
    assert_eq!(again.model.disk(), None);
}

#[test]
fn a_window_that_died_while_installing_tells_what_happened() {
    let mut bench = Bench::new();
    bench
        .installing()
        .report(|ask| matches!(ask, Ask::Install(_)), Report::DiskChanged);
    let saved = serde_json::to_value(bench.model.save()).unwrap();
    let again = Bench::saved(Some(&saved));
    assert!(again.orders.is_empty(), "it never starts again by itself");
    let notice = again.model.notice().unwrap().text;
    assert!(
        notice.contains("interrupted") && notice.contains("Samsung SSD 980 has been erased"),
        "{notice}"
    );
    assert_eq!(again.model.status(), "Samsung SSD 980 has been erased.");
}

#[test]
fn saved_state_of_another_version_does_no_harm() {
    let odd = serde_json::json!({
        "page": "a-page-from-the-future", "source": 7, "address": null, "without": "x",
        "full-name": "Ana", "something-new": {"a": 1}, "disk": "/dev/sda",
    });
    let bench = Bench::saved(Some(&odd));
    assert_eq!(bench.model.page(), Page::Desktop);
    assert_eq!(bench.model.full_name(), "Ana");
    assert_eq!(
        bench.model.save(),
        Saved {
            full_name: "Ana".into(),
            ..Saved::default()
        }
    );
}

#[test]
fn passwords_are_gone_once_nobody_needs_them() {
    let mut bench = Bench::new();
    bench
        .installing()
        .say(Answer::Installed(Ok(Installed::default())));
    assert!(bench.model.password.is_empty() && bench.model.passphrase.is_empty());
    assert!(!format!("{:?}", bench.model).contains("horse"));
    bench.act(Act::Restart).act(Act::Restart);
    assert_eq!(bench.open.len(), 1, "one restart is enough");
    assert_eq!(bench.open[0].1, Ask::Restart);
}

#[test]
fn a_wifi_password_goes_only_where_it_is_needed() {
    let mut bench = Bench::new();
    bench
        .settle()
        .act(Act::Source(Source::Repository))
        .settle()
        .act(Act::Next)
        .hear(network(false));
    bench
        .act(Act::PickNetwork("id:Nowhere".into()))
        .act(Act::Join);
    bench
        .act(Act::PickNetwork("id:Atelier".into()))
        .act(Act::Join);
    bench
        .act(Act::PickNetwork("id:University".into()))
        .act(Act::Join);
    assert!(
        bench.open.is_empty(),
        "there is no password, or no way to give one"
    );
    bench
        .act(Act::PickNetwork("id:Atelier".into()))
        .act(Act::NetworkPassword(Secret::new("secret")));
    bench.act(Act::PickNetwork("id:Harbor Cafe".into()));
    assert!(
        bench.model.network_password.is_empty(),
        "it was meant for the other network"
    );
    bench.act(Act::Join);
    let Some((_, ask)) = bench.open.last().cloned() else {
        panic!("no request")
    };
    assert_eq!(
        ask,
        Ask::Join {
            network: "id:Harbor Cafe".into(),
            password: None
        }
    );
    bench.say(good(&ask)).hear(network(true));
    assert_eq!(bench.model.obstacle_on(Page::Network), None);
}

#[test]
fn the_owner_decides_whether_the_repository_changes() {
    for push in [true, false] {
        let mut bench = Bench::new();
        bench
            .settle()
            .act(Act::Source(Source::Repository))
            .act(Act::Push(push))
            .hear(network(true))
            .act(Act::Next);
        bench
            .act(Act::Address(
                "git@codeberg.org:studio/doma-profile.git".into(),
            ))
            .act(Act::Connect)
            .settle();
        bench
            .act(Act::Next)
            .act(Act::PickComputer("desktop".into()))
            .act(Act::Next)
            .type_password()
            .act(Act::Next)
            .settle()
            .act(Act::Next)
            .act(Act::Next);
        bench
            .act(Act::PickDisk(fake::disks()[0].id.clone()))
            .settle()
            .act(Act::Next);
        bench.type_passphrase().act(Act::Install).act(Act::Yes);
        assert_eq!(bench.orders[0].push, push);
    }
    // From a drive there is no repository to push to.
    let mut bench = Bench::new();
    bench.installing();
    assert!(!bench.orders[0].push);
}

/// From the first page to the last one, with the repository as the source.
fn up_to_confirm_from_the_repository(bench: &mut Bench) {
    bench
        .settle()
        .act(Act::Source(Source::Repository))
        .hear(network(true))
        .act(Act::Next)
        .act(Act::Address(
            "git@codeberg.org:studio/doma-profile.git".into(),
        ))
        .act(Act::Connect)
        .settle();
    bench
        .act(Act::Next)
        .act(Act::PickComputer("desktop".into()))
        .act(Act::Next)
        .type_password()
        .act(Act::Next)
        .settle();
    bench.act(Act::Next).act(Act::Next);
    bench
        .act(Act::PickDisk(fake::disks()[0].id.clone()))
        .settle()
        .act(Act::Next)
        .type_passphrase();
    assert_eq!(bench.model.page(), Page::Confirm);
}

/// Everything was lost. The paper opens the repository, brings the entries of Doma Keys, and opens the secrets of the profile.
#[test]
fn the_words_are_typed_once_for_everything() {
    let words = Secret::new(fake::RECOVERY_KEY);
    let mut bench = Bench::new();
    bench
        .settle()
        .act(Act::Source(Source::Repository))
        .hear(network(true))
        .act(Act::Next)
        .act(Act::Address("git@host:me/profile".into()))
        .act(Act::Words(words.clone()))
        .act(Act::Connect);
    let asked = Ask::Versions {
        address: "git@host:me/profile".into(),
        words: Some(words.clone()),
    };
    assert_eq!(bench.open.last().unwrap().1, asked);
    bench.say(Answer::Versions(Ok(fake::versions())));
    let ticket = bench
        .ticket(|ask| matches!(ask, Ask::Keys { .. }))
        .expect("the words show what is there");
    bench.hear(News::Answer(
        ticket,
        Box::new(Answer::Keys(Ok(Some(fake::keys())))),
    ));
    assert_eq!(bench.model.keys.ready(), Some(&Some(fake::keys())));
    assert!(bench.model.wants_keys());
    bench.act(Act::Keys(false));
    assert!(!bench.model.wants_keys());
    // Somebody with the repository has made this one.
    let of_a_stranger = Answer::Keys(Ok(Some(KeysThere {
        is_vouched: false,
        ..fake::keys()
    })));
    bench.act(Act::Words(words.clone())).act(Act::Connect);
    bench.say(Answer::Versions(Ok(fake::versions())));
    let ticket = bench.ticket(|ask| matches!(ask, Ask::Keys { .. })).unwrap();
    bench.hear(News::Answer(ticket, Box::new(of_a_stranger)));
    assert!(!bench.model.wants_keys());
    bench.act(Act::Keys(true)).settle();

    // Nobody has to type them again for the secrets.
    bench
        .act(Act::Next)
        .act(Act::PickComputer("desktop".into()))
        .act(Act::Next)
        .type_password()
        .act(Act::Next);
    let asked = bench.ticket(|ask| matches!(ask, Ask::RecoveryKey { key, .. } if *key == words));
    assert!(asked.is_some());
    bench.settle();
    assert!(bench.model.secrets.ready().is_some());
    bench.act(Act::Next).act(Act::Next);
    bench
        .act(Act::PickDisk(fake::disks()[0].id.clone()))
        .settle()
        .act(Act::Next)
        .type_passphrase();
    bench.act(Act::Install).act(Act::Yes);
    let order = bench.orders.last().expect("it installs").clone();
    assert_eq!(
        (order.keys, order.recovery_key),
        (Some(words.clone()), Some(words))
    );
}

#[test]
fn connecting_again_verifies_again() {
    let mut bench = Bench::new();
    up_to_confirm_from_the_repository(&mut bench);
    // Is there something newer? The engine fetches the repository anew, and forgets what it knew about the old one.
    bench
        .act(Act::Go(Page::Repository))
        .act(Act::Connect)
        .say(good(&Ask::Versions {
            address: String::new(),
            words: None,
        }));
    bench.settle();
    assert!(bench.model.verified.ready().is_none());
    bench.act(Act::Next).act(Act::Next).act(Act::Next);
    assert!(
        bench.ticket(|ask| matches!(ask, Ask::Verify(_))).is_some(),
        "the same versions, and still everything has to be verified once more"
    );
    // Until that is done, nothing gets erased.
    bench.act(Act::Go(Page::Confirm)).act(Act::Install);
    assert_eq!(bench.model.question(), None);
    bench
        .settle()
        .act(Act::Go(Page::Confirm))
        .act(Act::Install)
        .act(Act::Yes);
    assert_eq!(bench.orders.len(), 1);
}

#[test]
fn what_goes_to_the_repository_is_named_before_it_goes() {
    let mut bench = Bench::new();
    up_to_confirm_from_the_repository(&mut bench);
    let pushed = |bench: &Bench| bench.model.pushed_version();
    assert_eq!(
        pushed(&bench).as_deref(),
        Some("Install Doma on desktop again")
    );
    bench.act(Act::Push(false));
    assert_eq!(pushed(&bench), None);
    bench
        .act(Act::Push(true))
        .act(Act::PickComputer("thinkpad".into()));
    assert_eq!(
        pushed(&bench).as_deref(),
        Some("Install Doma on thinkpad again")
    );
    bench.act(Act::Source(Source::Drive));
    assert_eq!(pushed(&bench), None);
}

#[test]
fn the_hardware_can_be_looked_at_before_anything_is_filled_in() {
    let mut bench = Bench::new();
    let line = |bench: &Bench, key: &str| {
        let lines = bench.model.outline();
        lines.into_iter().find(|line| line.key == key).unwrap()
    };
    assert_eq!(line(&bench, "hardware").page, None, "nothing is known yet");
    let mut hardware = fake::hardware();
    hardware.checks[1].verdict = Verdict::Stops;
    bench.say(Answer::Hardware(Ok(hardware))).settle();
    bench.act(Act::Next);
    assert_eq!(bench.model.page(), Page::Computer);

    let about = bench.model.notice().unwrap().about.unwrap();
    bench.act(Act::Go(about));
    assert_eq!(bench.model.page(), Page::Hardware);
    assert_eq!(line(&bench, "hardware").page, Some(Page::Hardware));
    // Nothing on the way there counts as done, and nothing is verified for a computer without a name.
    assert_eq!(line(&bench, "computer").mark, Mark::Ahead);
    assert!(bench.open.is_empty(), "{:?}", bench.open);
    assert_eq!(bench.model.save().page, Page::Computer);
    bench.act(Act::Next);
    assert_eq!(bench.model.page(), Page::Hardware, "it still stops");
    bench.act(Act::Back);
    assert_eq!(bench.model.page(), Page::Computer);

    // Once it is put right, the way on leads back to what is still missing.
    bench
        .act(Act::Go(Page::Hardware))
        .act(Act::CheckHardware)
        .settle()
        .act(Act::Next);
    assert_eq!(bench.model.page(), Page::Computer);
    bench.act(Act::Next);
    assert_eq!(bench.model.page(), Page::Account);
    // Later pages still have to wait.
    bench.act(Act::Go(Page::Hardware)).act(Act::Go(Page::Disk));
    assert_eq!(bench.model.page(), Page::Hardware);
}

#[test]
fn a_drive_that_cannot_be_read_is_read_again() {
    let mut bench = Bench::new();
    let trouble = || {
        Trouble::new(
            TroubleKind::Other,
            "The drive can't be read.",
            "Plug it in again.",
        )
    };
    bench
        .say(Answer::Drive(Err(trouble())))
        .say(Answer::Hardware(Err(trouble())))
        .say(good(&Ask::Disks))
        .act(Act::Next);
    assert_eq!(bench.model.page(), Page::Desktop);
    bench.act(Act::ReadDrive).act(Act::ReadDrive);
    // What didn't work either is tried with it, and what did work isn't.
    let asked: Vec<&Ask> = bench.open.iter().map(|(_, ask)| ask).collect();
    assert_eq!(asked, [&Ask::Drive, &Ask::Hardware]);
    bench.settle().act(Act::Next);
    assert_eq!(bench.model.page(), Page::Computer);
}

#[test]
fn the_live_desktop_can_go_on_after_the_installation() {
    let mut bench = Bench::new();
    bench.installing();
    bench.report(|ask| matches!(ask, Ask::Install(_)), Report::DiskChanged);
    bench.say(Answer::Installed(Ok(Installed::default())));
    let saved = serde_json::to_value(bench.model.save()).unwrap();
    bench.act(Act::Cancel);
    assert!(bench.closed);
    assert!(bench.open.is_empty(), "nothing restarts by itself");

    // Opened again, it starts over and still knows about the disk.
    let bench = Bench::saved(Some(&saved));
    assert_eq!(bench.model.page(), Page::Desktop);
    assert_eq!(bench.model.full_name(), "");
    assert_eq!(bench.model.status(), "Samsung SSD 980 has been erased.");
}

mod keyboard {
    use super::*;
    use doma_layouts::Layout;

    fn layout(code: &str) -> Layout {
        Layout::new(code, "")
    }

    fn at_the_keyboard() -> Bench {
        let mut bench = Bench::new();
        bench.sees_keyboard = true;
        bench.settle().act(Act::Next);
        assert_eq!(bench.model.page(), Page::Keyboard);
        bench
    }

    #[test]
    fn it_comes_before_the_first_password_and_counts_at_once() {
        let mut bench = at_the_keyboard();
        // As the desktop on the drive has it, which runs here.
        assert_eq!(bench.model.layout(), layout("us"));
        assert!(bench.typed_with.is_empty());
        bench.act(Act::Layout(layout("fr")));
        bench.act(Act::Layout(layout("de")));
        assert_eq!(bench.typed_with, ["fr", "de"]);
        assert_eq!(bench.model.notice(), None);
        bench.act(Act::Next);
        assert_eq!(bench.model.page(), Page::Computer);
        bench.act(Act::Next).type_password();
        // What is checked is the system with these keys.
        let verified = bench.open.iter().find_map(|(_, ask)| match ask {
            Ask::Verify(wanted) => wanted.keyboard.clone(),
            _ => None,
        });
        assert_eq!(verified.as_deref(), Some("de"));
        // A window that starts again has it, too.
        let saved = serde_json::to_value(bench.model.save()).unwrap();
        let mut again = Bench::saved(Some(&saved));
        again.settle();
        assert_eq!(again.model.layout(), layout("de"));
        assert_eq!(again.typed_with, ["de"]);
    }

    #[test]
    fn the_layout_of_the_desktop_needs_no_word() {
        let mut bench = at_the_keyboard();
        bench.act(Act::Layout(layout("de")));
        bench.act(Act::Layout(layout("us")));
        assert_eq!(bench.typed_with, ["de", "us"]);
        bench.act(Act::Next).act(Act::Next);
        let asked = bench.open.iter().find_map(|(_, ask)| match ask {
            Ask::Verify(wanted) => Some(wanted.keyboard.clone()),
            _ => None,
        });
        assert_eq!(asked, Some(None));
    }

    #[test]
    fn a_layout_without_latin_letters_comes_second() {
        let mut bench = at_the_keyboard();
        bench.act(Act::Layout(layout("gr")));
        assert_eq!(bench.typed_with, ["us,gr"]);
        assert_eq!(bench.model.layout(), layout("gr"));
        assert_eq!(bench.model.first_layout(), layout("us"));
    }

    #[test]
    fn with_one_computer_in_it_the_layout_is_from_the_repository() {
        let mut bench = Bench::new();
        bench.sees_keyboard = true;
        let mut own = fake::own();
        own.independent = false;
        own.computers.truncate(1);
        own.layouts = "de,us".into();
        own.computers[0].layouts = "de,us".into();
        bench.settle().act(Act::Source(Source::Repository));
        bench.act(Act::Next).hear(network(true));
        bench.act(Act::Next);
        bench.act(Act::Address("git@host:me/profile".into()));
        bench.act(Act::Connect);
        bench.say(Answer::Versions(Ok(fake::versions())));
        bench.say(Answer::Offer(Ok(own)));
        assert_eq!(bench.model.known.as_deref(), Some("desktop"));
        let notice = bench.model.notice().unwrap().text;
        assert!(notice.ends_with("as in your repository."), "{notice}");
    }

    #[test]
    fn the_repository_brings_its_own_and_says_so() {
        let mut bench = Bench::new();
        bench.sees_keyboard = true;
        bench.settle().act(Act::Source(Source::Repository));
        bench.act(Act::Next).hear(network(true));
        // To type the address with.
        bench.act(Act::Layout(layout("fr"))).act(Act::Next);
        assert!(!bench.model.layout_is_from_the_repository());
        bench.act(Act::Address("git@host:me/profile".into()));
        bench.act(Act::Connect);
        bench.say(Answer::Versions(Ok(fake::versions())));
        let mut own = fake::own();
        own.independent = false;
        own.layouts = "de,us".into();
        own.computers[0].layouts = "de,us".into();
        own.computers[1].layouts = "gb".into();
        bench.say(Answer::Offer(Ok(own)));
        assert_eq!(bench.typed_with, ["fr", "de,us"]);
        let notice = bench.model.notice().unwrap();
        assert_eq!(
            notice.text,
            "The keyboard layout is German from now on, as in desktop."
        );
        // The page shows it, and the way on leads back here.
        bench.act(Act::Go(notice.about.unwrap()));
        assert_eq!(bench.model.page(), Page::Keyboard);
        assert_eq!(bench.model.layout(), layout("de"));
        assert!(bench.model.layout_is_from_the_repository());
        bench.act(Act::Next);
        assert_eq!(bench.model.page(), Page::Repository);
        // One of the computers has another one.
        bench
            .act(Act::Next)
            .act(Act::PickComputer("thinkpad".into()));
        assert_eq!(bench.typed_with.last().unwrap(), "gb");
        let notice = bench.model.notice().unwrap().text;
        assert!(notice.ends_with("as in thinkpad."), "{notice}");
        // The owner has the last word, and the other layouts of the profile stay.
        bench.act(Act::PickComputer("desktop".into()));
        bench.act(Act::Go(Page::Keyboard));
        bench.act(Act::Layout(layout("fr")));
        assert_eq!(bench.typed_with.last().unwrap(), "fr,us");
    }
}

#[test]
fn the_time_zone_in_the_order_is_the_one_that_was_checked() {
    let mut bench = Bench::new();
    bench.up_to_confirm().act(Act::Go(Page::TimeZone));
    assert_eq!(bench.model.page(), Page::TimeZone);
    bench.act(Act::TimeZone("Asia/Tokyo".into())).act(Act::Next);
    assert!(
        bench
            .open
            .iter()
            .any(|(_, ask)| matches!(ask, Ask::Verify(wanted) if wanted.time_zone == "Asia/Tokyo"))
    );
    bench
        .settle()
        .act(Act::Go(Page::Confirm))
        .type_passphrase()
        .act(Act::Install)
        .act(Act::Yes);
    assert_eq!(bench.orders[0].wanted.time_zone, "Asia/Tokyo");
}

#[test]
fn a_legacy_repository_without_computers_keeps_its_account_and_recovery() {
    let mut bench = Bench::new();
    let mut offer = fake::own();
    offer.independent = false;
    offer.computers.clear();
    offer.login = Some("maya".into());
    offer.full_name = Some("Maya".into());
    offer.locked_secrets = true;
    bench
        .say(Answer::Drive(Ok(fake::drive(offer))))
        .settle()
        .act(Act::Next);
    assert!(bench.model.locked_secrets());
    assert_eq!(bench.model.login(), "maya");
    assert_eq!(bench.model.full_name(), "Maya");
}
