//! A new password with the real `passwd`, PAM and systemd, in the small machine of `crates/small-vm`. Never anywhere else: it
//! would change the password of whoever runs it.

use doma_lock::change::{Outcome, Programs, change};
use doma_lock::checker::PROGRAM;
use doma_lock::secret::Secret;
use std::path::PathBuf;
use std::process::Command;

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
