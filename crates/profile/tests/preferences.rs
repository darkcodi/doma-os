use doma_profile::{Activation, BuildBackend, BuildMode, Change, Computers, Profile, differences};
use serde_json::json;

fn set(key: &str, value: serde_json::Value) -> Change {
    Change::Set {
        key: key.to_owned(),
        value,
        computers: Computers::All,
    }
}

#[test]
fn mail_and_build_choices_round_trip_but_credentials_and_bad_limits_do_not() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("doma.toml");
    std::fs::write(&path, "schema = 1\nname = 'Test'\nbuild = '1.0'\n").unwrap();
    let read = || Profile::load(folder.path(), None).unwrap();
    let mut profile = read();
    let original = profile.setup(None).unwrap();
    assert!(original.mail.is_none());
    let project = "a".repeat(64);
    let package = "registry+https://github.com/rust-lang/crates.io-index#vello_cpu@0.5.0";
    for change in [
        set(
            "mail",
            json!({"accounts":["z@example.org","a@example.org"],"selected":"a@example.org","width":349.25,"render":{"a@example.org":["friend@host.com"]},"pictures":{"z@example.org":["news@host.com"]}}),
        ),
        set(
            "build-monitor",
            json!({"split":200.0,"wrap":true,"columns":{"widths":{"elapsed":212.0}}}),
        ),
        set(
            "build-server",
            json!({"enabled":true,"mode":"remote","remote":"100.64.1.2:42173","limits":{"parallel":3,"memory-percent":45},"projects":{(project.clone()):{"network":true}}}),
        ),
        set(
            "build-tools",
            json!({"defaults":{"backend":"llvm","linker":"mold"},"projects":{(project.clone()):{"backend":"cranelift","packages":{(package):"llvm"}}}}),
        ),
    ] {
        profile.apply(&change).unwrap();
    }
    profile.save().unwrap();
    let mut profile = read();
    let setup = profile.setup(None).unwrap();
    let changes = differences(&original, &setup);
    assert_eq!(changes.len(), 4);
    assert!(changes.iter().all(|c| c.activation == Activation::Live));
    let mail = setup.mail.unwrap();
    assert_eq!(mail.accounts, ["z@example.org", "a@example.org"]);
    assert_eq!(mail.render["a@example.org"], ["friend@host.com"]);
    assert_eq!(mail.pictures["z@example.org"], ["news@host.com"]);
    assert!(!mail.pictures.contains_key("a@example.org"));
    assert_eq!(mail.selected.as_deref(), Some("a@example.org"));
    assert_eq!(mail.width, Some(349.25));
    let server = setup.build_server.unwrap();
    assert_eq!(server.mode, BuildMode::Remote);
    assert!(server.projects[&project].network);
    assert!(!server.projects[&project].kvm);
    assert_eq!(server.limits.memory_percent, 45);
    assert_eq!(
        setup.build_monitor.unwrap().columns.widths["elapsed"],
        212.0
    );
    let tools = setup.build_tools.unwrap();
    assert_eq!(
        tools.projects[&project].packages[package],
        BuildBackend::Llvm
    );
    for change in [
        set("mail", json!({"password":"secret"})),
        set("mail", json!({"accounts":["not an address"]})),
        set(
            "mail",
            json!({"pictures":{"a@example.org":["*.example.org"]}}),
        ),
        set("build-server", json!({"key":"secret"})),
        set("build-server", json!({"remote":"hostname:443"})),
        set("build-server", json!({"limits":{"cpu-percent":101}})),
        set(
            "build-server",
            json!({"projects":{"doma":{"network":true}}}),
        ),
        set(
            "build-tools",
            json!({"defaults":{"linker":"./untrusted-binary"}}),
        ),
    ] {
        assert!(profile.apply(&change).is_err(), "{change:?}");
    }
    profile
        .apply(&set("mail", json!({"accounts":[],"render":{}})))
        .unwrap();
    profile.save().unwrap();
    assert!(
        read()
            .setup(None)
            .unwrap()
            .mail
            .unwrap()
            .accounts
            .is_empty()
    );
}
