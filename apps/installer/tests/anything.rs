//! Whatever the owner clicks and whatever answers when: these rules hold.

mod common;

use common::{Bench, bad, good, network};
use doma_installer_app::engine::*;
use doma_installer_app::fake;
use doma_installer_app::model::*;

/// A small generator, so that a failure can be repeated from its seed.
struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % sides as u64) as usize
    }
    fn pick<T: Clone>(&mut self, from: &[T]) -> T {
        from[self.roll(from.len())].clone()
    }
}

/// `late` stays with what the last pages offer, most of the time.
fn anything(dice: &mut Dice, late: bool) -> Act {
    let secret = dice.pick(&["", "one", "one", "one", "one", "one", "two"]);
    let names = ["", "ana", "thinkpad", "desktop", "Ana!", "atelier"];
    let disks = fake::disks();
    let from = if late && dice.roll(10) > 0 { 27 } else { 0 };
    match from + dice.roll(40 - from) {
        0..=9 => Act::Next,
        10 => Act::Back,
        11 => Act::Go(dice.pick(&[
            Page::Desktop,
            Page::Computer,
            Page::Hardware,
            Page::Drive,
            Page::Disk,
            Page::Confirm,
        ])),
        12 => Act::Source(dice.pick(&[Source::Drive, Source::Repository])),
        13 => Act::Address(
            dice.pick(&["", "git@codeberg.org:studio/doma-profile.git"])
                .into(),
        ),
        14 => Act::Connect,
        15 => Act::PickVersion(dice.pick(&["9f3c1d2", "41b7e90", "nonsense"]).into()),
        16 => Act::PickComputer(dice.pick(&[None, Some("desktop".into()), Some("nobody".into())])),
        17 => Act::ComputerName(dice.pick(&names).into()),
        18 => Act::App {
            name: dice.pick(&["firefox", "gimp", "x"]).into(),
            wanted: dice.roll(2) == 0,
        },
        19 => Act::FullName(dice.pick(&names).into()),
        20 => Act::Login(dice.pick(&names).into()),
        21 | 22 => Act::Password(Secret::new(secret)),
        23 | 24 => Act::PasswordAgain(Secret::new(secret)),
        25 => Act::CheckHardware,
        26 => Act::Verify,
        27 => Act::LookForDisks,
        28 | 29 => Act::PickDisk(dice.pick(&disks).id),
        30 => Act::Encrypt(dice.roll(3) > 0),
        31 | 32 => Act::Passphrase(Secret::new(secret)),
        33 | 34 => Act::PassphraseAgain(Secret::new(secret)),
        35 => Act::Install,
        36 => Act::Yes,
        37 if dice.roll(4) == 0 => Act::Cancel,
        37 => Act::No,
        38 => dice.pick(&[
            Act::Retry,
            Act::OtherDisk,
            Act::Restart,
            Act::LeaveFilesOut(true),
            Act::ReadDrive,
        ]),
        _ => Act::Install,
    }
}

#[test]
fn a_disk_is_erased_only_after_its_own_question() {
    let mut written = 0;
    for seed in 1..=600 {
        let mut dice = Dice((seed as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15));
        let mut bench = Bench::new();
        // Random clicks alone rarely get far, so every other run begins at the last page.
        if seed % 2 == 0 {
            bench.up_to_confirm();
        }
        let mut confirmed: Option<Disk> = None;
        for step in 0..400 {
            let orders = bench.orders.len();
            let at = format!("seed {seed}, step {step}");
            match dice.roll(3) {
                0 | 1 => {
                    let act = anything(&mut dice, seed % 2 == 0);
                    let question = bench.model.question().cloned();
                    let failed = bench
                        .model
                        .work
                        .as_ref()
                        .is_some_and(|work| work.failed.is_some());
                    let before = bench.model.clone();
                    bench.act(act.clone());
                    if bench.orders.len() > orders {
                        let order = bench.orders.last().unwrap();
                        match (&act, question) {
                            (Act::Yes, Some(Question::Erase(disk))) => {
                                assert_eq!(order.disk, *disk, "{at}");
                                assert_eq!(before.disk(), Some(&*disk), "{at}");
                                assert!(before.obstacle().is_none(), "{at}");
                                confirmed = Some(*disk);
                            }
                            (Act::Retry, None) => {
                                assert!(failed, "{at}");
                                assert_eq!(Some(&order.disk), confirmed.as_ref(), "{at}");
                            }
                            other => panic!("{at}: {other:?} started to write"),
                        }
                        if act == Act::Yes {
                            assert_eq!(order.passphrase.is_some(), before.encrypted(), "{at}");
                        }
                        assert!(
                            !order.passphrase.as_ref().is_some_and(Secret::is_empty),
                            "{at}"
                        );
                        assert!(
                            !order.account.password.is_empty() && !order.account.login.is_empty(),
                            "{at}"
                        );
                    }
                }
                _ if bench.open.is_empty() => {
                    bench.hear(network(dice.roll(3) > 0));
                }
                _ => {
                    // Answers come in any order, sometimes with trouble, sometimes not at all.
                    let (ticket, ask) = dice.pick(&bench.open);
                    let answer = match dice.roll(8) {
                        0 => bad(
                            &ask,
                            Trouble::new(TroubleKind::Network, "The connection broke.", ""),
                        ),
                        1 => {
                            bench.open.retain(|(open, _)| *open != ticket);
                            bench.hear(News::Lost(ticket));
                            continue;
                        }
                        _ if ask == Ask::Disks && dice.roll(4) == 0 => {
                            Answer::Disks(Ok(fake::disks()[dice.roll(2)..].to_vec()))
                        }
                        _ => good(&ask),
                    };
                    bench.answer(ticket, answer);
                    assert_eq!(
                        bench.orders.len(),
                        orders,
                        "{at}: an answer started to write"
                    );
                }
            }
            let writing = bench
                .open
                .iter()
                .filter(|(_, ask)| matches!(ask, Ask::Install(_)))
                .count();
            assert!(writing <= 1, "{at}: two at once");
            if confirmed.is_none() {
                assert_eq!(bench.model.status(), "No disk has been changed.", "{at}");
            }
            let saved = serde_json::to_string(&bench.model.save()).unwrap();
            assert!(
                !saved.contains("\"one\"") && !saved.contains("\"two\""),
                "{at}: {saved}"
            );
            if bench.closed {
                assert!(bench.open.is_empty(), "{at}: {:?}", bench.open);
                break;
            }
        }
        written += usize::from(!bench.orders.is_empty());
    }
    assert!(
        written > 60,
        "only {written} runs got to step 5, so this shows little"
    );
}
