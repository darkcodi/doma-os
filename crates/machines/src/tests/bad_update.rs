//! Acceptance tests 14 and 15 in docs/TESTING.md: "Bad update" and "Back past a kept folder". A version whose greeter never
//! shows itself gives way to the one before, without anybody at the computer. And whichever version is started, a folder that
//! was kept in another one is there.
//!
//! The bad version has one try left, because all three are the same. When a version gives way and when it stays is tested in
//! `crates/fakes/tests/boot_failed.rs`, and that one with no tries left gets new ones in `services/activation-helper`.

use doma_machines::updates::*;
use doma_machines::*;

pub fn test() {
    let (good, bad, newer) = (fact("good"), fact("bad"), fact("newer"));
    machine().start_and_let_it_restart();
    started_after(1);
    assert_eq!(running(), good);
    all_marked_good();

    subtest("A newer version takes over at once, and a folder is kept in it");
    install(&newer, "now");
    assert_eq!(running(), newer);
    fill("/home/amber/Sample", "Sample");
    keep("~/Sample");
    let sample = look_at("/home/amber/Sample");
    assert!(!sample.is_empty());
    // Both have started well before.
    set_tries(1, "");
    set_tries(2, "");

    subtest("An update gets three tries, and nobody forgets that the others are good");
    install(&bad, "next-boot");
    tries_are(&[(1, ""), (2, ""), (3, "+3")]);

    subtest("Test 14: its greeter doesn't start, so it gives way");
    // The way leads past the folder: the version that it was kept in doesn't start either.
    set_tries(2, "+0-3");
    set_tries(3, "+1-2");
    restart_and_connect();
    machine().wait_for_console_text("The greeter didn't start with this version", PATIENCE);
    machine().reconnect();
    started_after(1);
    assert_eq!(running(), good);
    tries_are(&[(1, ""), (2, "+0-3"), (3, "+0-3")]);
    // It is still there to look at.
    assert_eq!(
        machine().succeed(format!("readlink -f {PROFILE}")).trim(),
        bad
    );

    subtest("Test 15: the folder is there in the version from before");
    assert_eq!(kept(), ["~/Sample"]);
    let now = look("/home/amber/Sample");
    same(&sample, now.as_ref(), "in the version from before");
}
