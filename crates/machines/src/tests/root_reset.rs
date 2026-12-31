//! The clean root, with the power cut inside `doma-root-reset` in the initrd, at its worst moment: the old root has gone to the
//! others already, and the new one hasn't got its place yet. The next start has to find its way from there. Afterwards, the
//! previous root is there with its files, and so is everything that is kept.
//!
//! `crates/fakes/tests/root_reset.rs` cuts the power at every step, with a folder in the place of the disk.
//! `nix/tests/lib/cut-reset.sh` stops the real reset.

use doma_machines::*;

pub fn test() {
    machine().start();
    started();
    fill("/home/amber/Sample", "Sample");
    keep("~/Sample");
    let sample = look_at("/home/amber/Sample");
    assert!(sample.len() > 300);
    machine().succeed("sync");
    machine().crash();

    subtest("The power fails while there is no root at all");
    kernel_parameters("doma.cut");
    machine().start();
    machine().wait_for_console_text("doma-root-reset waits for the power cut", PATIENCE);
    machine().crash();
    kernel_parameters("");

    subtest("The next start has an empty root, and nothing is lost");
    machine().start();
    // Looks into the previous root, too.
    started();
    let now = look("/home/amber/Sample");
    same(&sample, now.as_ref(), "after a start without a root");
}
