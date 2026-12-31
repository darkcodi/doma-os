//! `doma hit` as somebody types it. What it finds is tested in `crates/packages/tests/hit.rs`.

mod common;

use common::Computer;

const LOCK: &str = "version = 4\n\n[[package]]\nname = \"made-up-crate\"\nversion = \"1.2.3\"\n";

#[test]
fn the_answer_is_a_word_a_number_and_json() {
    let computer = Computer::empty();
    computer.write("home/Projects/shop/Cargo.lock", LOCK);
    let yes = computer.doma(&["hit", "made-up-crate@1.2.3"]);
    assert_eq!((yes.exit, yes.err.as_str()), (1, ""));
    assert!(yes.out.starts_with("Yes. In shop, since "), "{}", yes.out);
    // Only a terminal gets colors.
    assert!(!yes.out.contains('\u{1b}'));

    let no = computer.doma(&["hit", "made-up-crate@1.2.4"]).ok();
    let mut lines = no.out.lines();
    assert_eq!(
        lines.next(),
        Some("No. Never in a lock file, Cargo's cache or the Nix store.")
    );
    assert!(
        lines
            .next()
            .unwrap()
            .starts_with("Doma looked at 1 project with 1 version of a lock file")
    );
    assert!(
        lines
            .next()
            .unwrap()
            .starts_with("It can't know about deleted projects")
    );

    let both = computer.doma(&[
        "hit",
        "made-up-crate@1.2.4",
        "made_up_crate@>=1.2",
        "--json",
    ]);
    assert_eq!(both.exit, 1);
    let json = both.json();
    assert_eq!(json["answers"][0]["answer"], "no");
    assert_eq!(json["answers"][1]["answer"], "yes");
    assert_eq!(json["answers"][1]["traces"][0]["what"], "named");
    let place = json["answers"][1]["traces"][0]["place"].as_str().unwrap();
    assert!(place.ends_with("home/Projects/shop/Cargo.lock"), "{place}");

    let all = computer.doma(&["hit", "made-up-crate", "--all"]);
    assert!(
        all.out.contains("1.2.3 ~/Projects/shop/Cargo.lock"),
        "{}",
        all.out
    );

    computer.write("home/Projects/web/package-lock.json", "{ \"made-up\": ");
    let unsure = computer.doma(&["hit", "npm:made-up@1.0.0"]);
    assert_eq!(unsure.exit, 9);
    assert!(unsure.out.starts_with(
        "Not found, but Doma couldn't look everywhere.\n~/Projects/web/package-lock.json"
    ));
}

#[test]
fn without_a_name_it_explains_itself() {
    let computer = Computer::empty();
    let help = computer.doma(&["hit"]);
    assert_eq!(help.exit, 2);
    assert!(
        help.err.contains("doma hit arrayref@0.3.10"),
        "{}",
        help.err
    );
    let wrong = computer.doma(&["hit", "gem:rails@7.0.0"]);
    assert_eq!(wrong.exit, 2);
    assert!(
        wrong.err.contains("It knows cargo, npm and pypi"),
        "{}",
        wrong.err
    );
}
