//! The folder of a test, and what is seen of it.

use doma_inside::{fill, look};
use std::fs::{self, Permissions};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

#[test]
fn everything_about_a_filled_folder_is_seen() {
    let folder = tempfile::tempdir().unwrap();
    let (one, two) = (folder.path().join("one"), folder.path().join("two"));
    fill(&one, "Sample").unwrap();
    fill(&two, "Sample").unwrap();
    let found = look(&one).unwrap().unwrap();
    assert!(found.len() > 300);
    assert_eq!(found["read only"].mode, "dr-xr-xr-x");
    assert_eq!(found["Projects/run"].mode, "-rwxr-xr-x");
    assert_eq!(
        found["a link to nothing"].content.as_deref(),
        Some("/nowhere/at/all")
    );
    assert_eq!(found["sparse"].size, Some(8_000_000));
    assert_eq!(found["notes.txt"].changed, Some(1_500_000_018_123_456_789));
    assert_eq!(
        found["tagged"].attributes["user.color"],
        hex::encode("Sample")
    );
    let names = ["Projects/one file", "the same file"].map(String::from);
    assert_eq!(found["the same file"].names.as_deref(), Some(&names[..]));

    // The links and `sparse` have the time at which they were made. Everything else is the same in both.
    let without_times = |top: &Path| {
        let mut found = look(top).unwrap().unwrap();
        for entry in found.values_mut() {
            entry.changed = None;
        }
        found
    };
    assert_eq!(without_times(&one), without_times(&two));
    fs::write(two.join("Projects/empty"), "x").unwrap();
    assert_ne!(without_times(&one), without_times(&two));

    assert_eq!(look(&folder.path().join("three")).unwrap(), None);
    // Or nobody could delete it.
    for top in [one, two] {
        fs::set_permissions(top.join("read only"), Permissions::from_mode(0o755)).unwrap();
    }
}
