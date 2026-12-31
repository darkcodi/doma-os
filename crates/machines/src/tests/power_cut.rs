//! Acceptance test 16 in docs/TESTING.md, "Power cut": the power fails during **Keep after restart**, at the step after which the
//! next start reads the copy and not the original any more. If that note got to the disk before the files did, the folder would
//! be kept with holes in it.
//!
//! `services/folder-helper/tests/crash.rs` ends the helper at every step, within seconds. This one shows what a process can't: a
//! disk that hasn't got everything yet, real mounts, a root that is really replaced, and the unit that finishes the move.

use doma_machines::*;

pub fn test() {
    machine().start();
    started();
    fill("/home/amber/Sample", "Sample");
    machine().succeed("sync");
    let before = look_at("/home/amber/Sample");
    assert!(before.len() > 300);

    subtest("The power fails right after the note says that the copy is complete");
    ask_and_wait("copied", "Keep", "s", &["~/Sample"]);
    cut_the_power();

    subtest("The next start has finished the move, and every file is complete");
    assert_eq!(kept(), ["~/Sample"]);
    for folder in ["/home/amber/Sample", "/persistent/home/amber/Sample"] {
        same_but_folder_times(&before, look(folder).as_ref(), folder);
    }
    machine().succeed("findmnt /home/amber/Sample");
    let left = machine().succeed("ls -A /persistent/doma/moves");
    assert_eq!(left, "", "something half-finished is left");
}
