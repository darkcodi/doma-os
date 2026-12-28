//! A new password with the real `passwd`, PAM and systemd, in the small machine of `crates/small-vm`. Never anywhere else: it
//! would change the password of whoever runs it.

use doma_lock::change::{Outcome, Programs, Verdict, Ways, change};
use doma_lock::checker::PROGRAM;
use doma_lock::secret::Secret;
use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

fn programs() -> Programs {
    assert_eq!(
        std::env::var("DOMA_TEST_VM").as_deref(),
        Ok("yes"),
        "only in the small machine"
    );
    let folder = PathBuf::from(std::env::var_os("DOMA_TEST_PROGRAMS").expect("its programs"));
    Programs::here(&folder.join(PROGRAM)).expect("they are there")
}

fn becomes(old: &str, new: &str) -> Outcome {
    let (old, new) = (Secret::new(old), Secret::new(new));
    change(&mut programs(), &old, &new, &|step| println!("{step:?}"))
}

/// Something that only root can do. In the machine, nobody is asked for it.
fn as_root(command: &str) -> bool {
    let done = Command::new("systemd-run")
        .args(["--quiet", "--wait", "--collect", "--pipe", "bash", "-c"])
        .arg(command)
        .status();
    done.expect("systemd-run").success()
}

/// Whether the next start will ask for the password that counts now.
fn is_stored() -> bool {
    as_root(
        r#"test "$(getent shadow amber | cut -d: -f2)" = "$(cat /persistent/doma/accounts/amber.hash)" &&
        test "$(stat -c %U:%a /persistent/doma/accounts/amber.hash)" = root:600"#,
    )
}

#[test]
#[ignore = "changes a real password, so it needs the small machine"]
fn a_password_changes_and_lasts() {
    let done = Outcome::Done { behind: false };
    assert_eq!(becomes("ember", "zwölf blaue Boote"), Outcome::WrongOld);
    assert_eq!(becomes("amber", "zwölf blaue Boote"), done);
    assert!(is_stored());
    assert_eq!(becomes("amber", "other"), Outcome::WrongOld);
    // A weak one is allowed.
    assert_eq!(becomes("zwölf blaue Boote", "ab"), done);
    assert!(is_stored());

    // Spaces at both ends, a tab, letters of all kinds, and as long as the window allows.
    let long = "ა".repeat(166) + "12";
    for (old, new) in [
        ("ab", " a 🏠 \t\\b' "),
        (" a 🏠 \t\\b' ", &long),
        (&long, "ab"),
    ] {
        assert_eq!(becomes(old, new), done);
        assert!(is_stored());
    }

    // There is no place to store it: a file is where the folder should be.
    assert!(as_root(
        "cd /persistent/doma && mv accounts away && touch accounts"
    ));
    let outcome = becomes("ab", "correct horse");
    assert!(matches!(outcome, Outcome::NotStored(_)), "{outcome:?}");
    assert!(as_root(
        "cd /persistent/doma && rm accounts && mv away accounts"
    ));
    assert!(!is_stored());
    assert_eq!(becomes("correct horse", "amber"), done);
    assert!(is_stored());

    // Nobody but root can write the list of accounts, and then the old one stays.
    assert!(as_root("mount -o bind,ro /etc /etc"));
    let outcome = becomes("amber", "correct horse");
    assert!(matches!(outcome, Outcome::Refused(_)), "{outcome:?}");
    assert!(as_root("mount -o remount,bind,rw /etc"));
    assert!(is_stored());
    assert_eq!(becomes("amber", "correct horse"), done);
}

/// Whether it signs its owner in.
fn counts(password: &str) -> bool {
    programs().check(&Secret::new(password)) == Verdict::Yes
}

/// The one that counts, whatever the other tests have left behind.
fn now() -> String {
    let known = ["amber", "correct horse"].into_iter();
    let mut right = known.filter(|password| counts(password));
    right.next().expect("one of them counts").into()
}

/// The service notices a new password by itself, also when nobody waits for it.
fn gets_stored() {
    let until = Instant::now() + Duration::from_secs(20);
    while !is_stored() {
        assert!(Instant::now() < until, "nobody has stored it");
    }
}

const CHANGE: &str = "DOMA_TEST_CHANGE";

#[test]
#[ignore = "the process that the next test ends"]
fn one_change() {
    if let Ok(both) = std::env::var(CHANGE) {
        let (old, new) = both.split_once(',').expect("two passwords");
        becomes(old, new);
    }
}

#[test]
#[ignore = "changes a real password, so it needs the small machine"]
fn one_of_the_two_counts_wherever_it_is_ended() {
    let mut old = now();
    for step in ["Checking", "Swapping", "Trying", "Storing"] {
        let new = format!("ended at {step}");
        let mut process = Command::new(std::env::current_exe().unwrap())
            .args(["--ignored", "--exact", "one_change", "--nocapture"])
            .env(CHANGE, format!("{old},{new}"))
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let said = BufReader::new(process.stdout.take().unwrap()).lines();
        let mut said = said.map_while(Result::ok);
        assert!(said.any(|line| line.ends_with(step)), "{step}");
        process.kill().unwrap();
        process.wait().unwrap();
        // With all of its answers, passwd goes on alone.
        as_root("timeout 20 pidwait -x passwd");
        let (is_old, is_new) = (counts(&old), counts(&new));
        assert!(is_old != is_new, "{step}: {is_old} {is_new}");
        gets_stored();
        if is_new {
            old = new;
        }
    }
    assert_eq!(old, "ended at Storing");
    assert!(matches!(becomes(&old, "amber"), Outcome::Done { .. }));
}

#[test]
#[ignore = "changes a real password, so it needs the small machine"]
fn two_changes_at_once_end_with_one_that_is_known() {
    let old = now();
    let both = ["blue boat", "red boat"];
    let ends = std::thread::scope(|scope| {
        let changes = both.map(|new| scope.spawn(|| becomes(&old, new)));
        changes.map(|change| change.join().unwrap())
    });
    println!("{ends:?}");
    let done = ends.map(|end| matches!(end, Outcome::Done { .. }));
    assert!(done[0] != done[1], "{done:?}");
    // The other one doesn't say that its own counts.
    assert_eq!(both.map(counts), done);
    gets_stored();
    let right = both[usize::from(done[1])];
    assert!(matches!(becomes(right, "amber"), Outcome::Done { .. }));
}
