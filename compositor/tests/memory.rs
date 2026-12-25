//! What the compositor keeps for itself. A test of its own, because it looks at the whole process.

mod common;

use common::Session;
use doma_screens::Measurement;

/// docs/PERFORMANCE.md: 50 MiB with one display, without pictures. The one of this display takes 42 MiB.
#[test]
fn the_picture_of_a_display_is_not_the_compositors_own() {
    let session = Session::start("5120x2160");
    session.rest();
    assert!(session.stats().frames > 0);
    let own = std::process::id();
    let stats = Measurement::start([own]).end(own).unwrap();
    assert!(stats.private_kib < 20 * 1024, "{} KiB", stats.private_kib);
}
