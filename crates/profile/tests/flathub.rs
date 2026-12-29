//! Apps from Flathub in a profile.

use doma_profile::{Change, Computers, Profile, differences};
use serde_json::json;
use std::fs;

#[test]
fn an_app_from_flathub_has_its_version_in_the_profile() {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("doma.toml");
    let before = "schema = 1\nbuild = \"0.2.5\"\n\n[software]\napps = [\"firefox\"]\n";
    fs::write(&file, before).unwrap();
    let mut profile = Profile::load(folder.path(), None).unwrap();
    let old = profile.setup(None).unwrap();
    // A profile without any looks as ever, also for an older Doma.
    assert!(!serde_json::to_string(&old).unwrap().contains("flathub"));

    let key = "software.flathub.org.gimp.GIMP".to_owned();
    let set = |value: &str| Change::Set {
        key: key.clone(),
        value: json!(value),
        computers: Computers::All,
    };
    for wrong in ["stable", "", &"g".repeat(64), "--commit"] {
        assert!(profile.apply(&set(wrong)).is_err(), "{wrong}");
    }
    profile.apply(&set(&"a".repeat(64))).unwrap();
    profile.save().unwrap();
    let text = fs::read_to_string(&file).unwrap();
    assert!(
        text.contains(&format!("\"org.gimp.GIMP\" = \"{}\"", "a".repeat(64))),
        "{text}"
    );
    let new = Profile::load(folder.path(), None)
        .unwrap()
        .setup(None)
        .unwrap();
    assert_eq!(new.software.flathub["org.gimp.GIMP"], "a".repeat(64));
    let said = |from, to| -> Vec<String> {
        differences(from, to)
            .into_iter()
            .map(|one| one.text)
            .collect()
    };
    assert_eq!(said(&old, &new), ["GIMP installed from Flathub"]);
    assert_eq!(said(&new, &old), ["GIMP removed"]);
    let mut newer = new.clone();
    newer
        .software
        .flathub
        .insert("org.gimp.GIMP".into(), "b".repeat(64));
    assert_eq!(said(&new, &newer), ["GIMP gets another version"]);

    let unset = Change::Unset {
        key,
        computers: Computers::All,
    };
    profile.apply(&unset).unwrap();
    assert!(profile.setup(None).unwrap().software.flathub.is_empty());
}
