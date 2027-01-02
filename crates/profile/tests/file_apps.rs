//! Apps from downloaded files in a profile.

use doma_profile::{Change, Computers, Profile, differences};
use serde_json::{Value, json};
use std::fs;

const KEY: &str = "software.files.zcode.0123456789abcdef0123456789abcdef";
const APP: &str = "zcode.0123456789abcdef0123456789abcdef";

fn app(address: &str, sha256: &str) -> Value {
    json!({"title": "ZCode", "version": "4.2.4", "address": address, "sha256": sha256})
}

fn set(key: &str, value: Value) -> Change {
    Change::Set {
        key: key.into(),
        value,
        computers: Computers::All,
    }
}

#[test]
fn an_app_from_a_file_has_its_address_and_checksum_in_the_profile() {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("doma.toml");
    fs::write(
        &file,
        "schema = 1\nbuild = \"0.3.0\"\n\n[software]\napps = []\n",
    )
    .unwrap();
    let mut profile = Profile::load(folder.path(), None).unwrap();
    let old = profile.setup(None).unwrap();
    // A profile without any looks as ever, also for an older Doma.
    assert!(
        !serde_json::to_string(&old)
            .unwrap()
            .contains("files\":{\"z")
    );

    let (good, a, b) = (
        "https://cdn.example.org/a.deb?x=1",
        "a".repeat(64),
        "b".repeat(64),
    );
    for wrong in [
        "http://cdn.example.org/a.deb",
        "https://",
        "https:///a.deb",
        "https://me:secret@example.org/a.deb",
        "https://example.org/a b.deb",
        "https://example.org\\@other.example/a.deb",
        "file:///etc/passwd",
        "",
    ] {
        assert!(profile.apply(&set(KEY, app(wrong, &a))).is_err(), "{wrong}");
    }
    for wrong in ["", "a", &"A".repeat(64), &"g".repeat(64)] {
        assert!(
            profile.apply(&set(KEY, app(good, wrong))).is_err(),
            "{wrong}"
        );
    }
    let digits = "0123456789abcdef0123456789abcdef";
    for wrong in ["", "..", "../a", "Z", ".a", "a.b", "-a"] {
        let key = format!("software.files.{wrong}.{digits}");
        assert!(profile.apply(&set(&key, app(good, &a))).is_err(), "{wrong}");
    }
    let short = set("software.files.zcode.0123", app(good, &a));
    assert!(profile.apply(&short).is_err());
    let hidden = json!({"title": "Z\u{202e}", "address": good, "sha256": a});
    assert!(profile.apply(&set(KEY, hidden)).is_err());

    profile.apply(&set(KEY, app(good, &a))).unwrap();
    profile.save().unwrap();
    let load = || {
        let profile = Profile::load(folder.path(), None).unwrap();
        profile.setup(None).unwrap()
    };
    let new = load();
    assert_eq!(new.software.files[APP].sha256, a);
    assert_eq!(new.software.files[APP].address, good);

    profile.apply(&set(KEY, app(good, &b))).unwrap();
    profile.save().unwrap();
    let newer = load();
    assert_eq!(newer.software.files.len(), 1);
    let mut moved = newer.clone();
    moved.software.files.get_mut(APP).unwrap().address = "https://example.org/b".into();
    let said = |from, to| {
        let all = differences(from, to);
        for one in &all {
            assert_eq!(one.key, KEY);
            assert_eq!(one.sensitive, !one.text.ends_with("removed"));
        }
        all.into_iter().map(|one| one.text).collect::<Vec<_>>()
    };
    assert_eq!(said(&old, &new), ["ZCode installed from a file"]);
    assert_eq!(said(&new, &newer), ["ZCode gets another version"]);
    assert_eq!(said(&newer, &moved), ["ZCode comes from another address"]);
    assert_eq!(said(&new, &old), ["ZCode removed"]);

    let unset = Change::Unset {
        key: KEY.into(),
        computers: Computers::All,
    };
    profile.apply(&unset).unwrap();
    assert!(profile.setup(None).unwrap().software.files.is_empty());
}

/// As somebody writes it by hand.
#[test]
fn a_section_for_each_app_is_read() {
    let folder = tempfile::tempdir().unwrap();
    let digits = "c".repeat(64);
    let text = format!(
        "schema = 1\nbuild = \"0.3.0\"\n\n[software.files.\"{APP}\"]\ntitle = \"ZCode\"\naddress = \"https://example.org/z\"\nsha256 = \"{digits}\"\n"
    );
    fs::write(folder.path().join("doma.toml"), text).unwrap();
    let mut profile = Profile::load(folder.path(), None).unwrap();
    let setup = profile.setup(None).unwrap();
    assert_eq!(setup.software.files[APP].version, None);
    profile
        .apply(&set(KEY, app("https://example.org/z", &digits)))
        .unwrap();
    let setup = profile.setup(None).unwrap();
    assert_eq!(setup.software.files[APP].version.as_deref(), Some("4.2.4"));
}
