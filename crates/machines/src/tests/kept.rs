//! Acceptance test 2 in docs/TESTING.md, "Kept and temporary": one folder is kept, a second one isn't, and the computer
//! restarts. The second one comes back from **Cleared away**. The same restart shows what the system itself keeps: its number,
//! its accounts and their numbers, the password, the time zone and the log.
//!
//! What else a kept folder promises is in `services/folder-helper/tests`: `keep.rs`, `cleared.rs` and `crash.rs`.

use doma_machines::*;

pub fn test() {
    machine().start();
    started();
    assert!(kept().is_empty(), "kept before anybody asked: {:?}", kept());

    subtest("A kept folder is complete at once, in its old place");
    fill("/home/amber/Sample", "Sample");
    fill("/home/amber/Scratch", "Scratch");
    let sample = look_at("/home/amber/Sample");
    let scratch = look_at("/home/amber/Scratch");
    assert!(sample.len() > 300 && !scratch.is_empty());
    keep("~/Sample");
    assert_eq!(kept(), ["~/Sample"]);
    let sample_is_the_same = |folder: &str, when: &str| {
        same(&sample, look(folder).as_ref(), &format!("{folder}, {when}"));
    };
    sample_is_the_same("/home/amber/Sample", "right after Keep");
    sample_is_the_same("/persistent/home/amber/Sample", "right after Keep");
    machine().succeed("findmnt /home/amber/Sample");
    amber("mkdir Letters; echo included > Letters/one.txt; echo not included > Letters/two.txt");
    call("SetCarried", "as", &["1", "~/Letters/one.txt"]);

    subtest("Somebody has another password and another time zone");
    machine().succeed("echo 'amber:a new one' | chpasswd");
    password_is_stored();
    machine().succeed(
        "timedatectl set-timezone Asia/Tokyo && systemctl start doma-keep-time-zone.service",
    );
    let the_same = [
        "getent shadow amber | cut -d: -f2",
        "getent passwd | sort",
        "cat /etc/machine-id",
        "timedatectl show -P Timezone",
    ];
    let before = the_same.map(|command| machine().succeed(command));
    assert_eq!(before[3], "Asia/Tokyo\n");
    machine().succeed("logger -t doma-test 'before the restart'; journalctl --sync");

    subtest("After a restart, the first folder is complete and the second is gone");
    let replaced = restart();
    sample_is_the_same("/home/amber/Sample", "after a restart");
    machine().succeed("findmnt /home/amber/Sample");
    assert_eq!(kept(), ["~/Sample"]);
    assert_eq!(look("/home/amber/Scratch"), None);
    assert_eq!(
        amber("ls Letters; cat Letters/one.txt"),
        "one.txt\nincluded\n"
    );

    subtest("The second one is under Cleared away, and comes back with everything in it");
    let old = look(&format!("{OLD_ROOTS}/{replaced}/home/amber/Scratch"));
    same(&scratch, old.as_ref(), "in the previous root");
    let found = cleared();
    assert!(
        !found.contains_key("~/Sample"),
        "a kept folder isn't cleared"
    );
    let id = text(&found["~/Scratch"]["id"]).to_owned();
    assert_eq!(text(&call("BringBack", "s", &[&id])), "~/Scratch");
    let now = look("/home/amber/Scratch");
    same(&scratch, now.as_ref(), "brought back");

    subtest("The system is the same");
    for (command, before) in the_same.iter().zip(before) {
        assert_eq!(machine().succeed(command), before, "{command}");
    }
    machine().succeed("journalctl -b -1 -t doma-test | grep -F 'before the restart'");
}
