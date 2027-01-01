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
fn sender_logos_follow_only_the_chosen_receiving_accounts() {
    let folder = tempfile::tempdir().unwrap();
    let mut profile = Profile::create(folder.path(), "Test", "1.0").unwrap();
    let accounts = ["one@example.org", "two@example.org"];
    let save = |profile: &mut Profile, settings| {
        profile.apply(&set("mail", settings)).unwrap();
        profile.save().unwrap();
        Profile::load(folder.path(), None)
            .unwrap()
            .setup(None)
            .unwrap()
            .mail
            .unwrap()
    };
    let old = save(
        &mut profile,
        json!({"accounts":accounts,"pictures":{(accounts[0]):["friend@example.org"]}}),
    );
    assert!(old.logos.is_empty());
    let restored = save(
        &mut profile,
        json!({"accounts":accounts,"logos":[accounts[1]]}),
    );
    assert_eq!(restored.logos, [accounts[1]]);
    assert!(restored.pictures.is_empty());
    assert!(
        profile
            .apply(&set("mail", json!({"logos":["example.org"]})))
            .is_err()
    );
    assert!(
        save(&mut profile, json!({"accounts":accounts}))
            .logos
            .is_empty()
    );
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

#[test]
fn software_keeps_its_sources_separate_from_the_installed_filter() {
    let folder = tempfile::tempdir().unwrap();
    let mut profile = Profile::create(folder.path(), "Test", "1.0").unwrap();
    let initial = profile.setup(None).unwrap();
    let repo = format!(
        "https://packages.example.org/ stable main https://example.org/key.asc {}",
        "ab".repeat(32)
    );
    let value = json!({"only-installed": true, "extrepo":false, "extra":[repo]});
    for (setting, sensitive) in [
        (json!({"only-installed":true}), false),
        (value.clone(), true),
    ] {
        profile
            .apply(&set("preferences.software", setting))
            .unwrap();
        let diff = differences(&initial, &profile.setup(None).unwrap());
        assert_eq!(diff.len(), 1);
        assert_eq!(diff[0].sensitive, sensitive);
    }
    profile.save().unwrap();
    let loaded = Profile::load(folder.path(), None)
        .unwrap()
        .setup(None)
        .unwrap();
    assert_eq!(loaded.preferences("software"), value);
    assert!(differences(&initial, &loaded)[0].sensitive);
    assert!(doma_profile::check_preferences("software", &json!({"extra": [false]})).is_err());
    assert!(doma_profile::check_preferences("software", &json!({"extrepo": "no"})).is_err());
}

#[test]
fn app_preferences_accept_only_known_choices_on_import_and_in_the_profile() {
    use doma_profile::check_preferences;
    let folder = tempfile::tempdir().unwrap();
    let mut profile = Profile::create(folder.path(), "Test", "1.0").unwrap();
    let original = profile.setup(None).unwrap();
    assert!(original.preferences.is_empty());
    assert_eq!(original.preferences("calculator"), json!({}));
    assert!(check_preferences("calculator", &json!({})).is_ok());
    assert!(check_preferences("unknown", &json!({})).is_err());
    for (app, value) in [
        ("terminal", json!({"size":14})),
        ("terminal", json!({"kept":500000})),
        ("notepad", json!({"files":["draft.txt"]})),
        ("tasks", json!({"off":[{"open":"terminal","run":"id"}]})),
        ("tasks", json!({"processes":{"widths":{"pid":-1}}})),
        ("events", json!({"messages":["private"]})),
        ("devices", json!({"chosen":"private"})),
        ("dialogs", json!({"folders":{"app":"~/Private"}})),
        ("print", json!({"apps":{"paint":{"job":"secret"}}})),
        ("watcher", json!({"noticed":[]})),
        ("minesweeper", json!({"own":{"wide":9,"high":9,"mines":65}})),
        ("minesweeper", json!({"name":"private"})),
        ("solitaire", json!({"game":{"seed":1}})),
        (
            "explorer",
            json!({"folders":{"~/a":{"places":{"one":[1]}}}}),
        ),
        ("paint", json!({"colors":[[255,0,0,255],[1,2,3,256]]})),
        ("paint", json!({"brush":[3,3]})),
        ("paint", json!({"palette":[[255,0,0,255]]})),
    ] {
        assert!(check_preferences(app, &value).is_err(), "{app}: {value}");
        assert!(
            profile
                .apply(&set(&format!("preferences.{app}"), value))
                .is_err(),
            "{app}"
        );
    }
    assert_eq!(profile.setup(None).unwrap(), original);
}

#[test]
fn app_preferences_merge_edits_from_stale_windows_and_restore_defaults() {
    use doma_profile::{check_preferences, preference_changes};
    let folder = tempfile::tempdir().unwrap();
    let mut profile = Profile::create(folder.path(), "Test", "1.0").unwrap();
    let original = profile.setup(None).unwrap();
    let first = json!({"folders":{"~/a.b":{"view":"list","places":{"it's \"a.b\"":[120,30]}}}});
    let second = json!({"folders":{"~/a.b":{"hidden":true},"~/c":{"sort":"created"}}});
    for settings in [&first, &second] {
        check_preferences("explorer", settings).unwrap();
        let changes = preference_changes("explorer", &json!({}), settings, Computers::All);
        for change in changes {
            assert_eq!(profile.apply(&change).unwrap().activation, Activation::Live);
        }
    }
    profile.save().unwrap();
    let mut profile = Profile::load(folder.path(), None).unwrap();
    let setup = profile.setup(None).unwrap();
    assert_eq!(
        setup.preferences("explorer"),
        json!({"folders":{
            "~/a.b":{"view":"list","places":{"it's \"a.b\"":[120,30]},"hidden":true},
            "~/c":{"sort":"created"}
        }})
    );
    let diff = differences(&original, &setup);
    assert_eq!(diff.len(), 1);
    assert_eq!(diff[0].key, "preferences.explorer");
    assert_eq!(diff[0].activation, Activation::Live);
    assert!(!diff[0].text.contains("a.b"));
    let settings = setup.preferences("explorer");
    assert!(preference_changes("explorer", &settings, &settings, Computers::All).is_empty());
    for change in preference_changes(
        "explorer",
        &settings,
        &json!({"folders":{}}),
        Computers::All,
    ) {
        profile.apply(&change).unwrap();
    }
    profile.save().unwrap();
    let restored = Profile::load(folder.path(), None)
        .unwrap()
        .setup(None)
        .unwrap();
    assert_eq!(restored.preferences("explorer"), json!({}));
    assert!(restored.preferences.is_empty());
}

#[test]
fn app_preferences_keep_computers_separate_and_change_a_complete_board_together() {
    use doma_profile::preference_changes;
    let folder = tempfile::tempdir().unwrap();
    std::fs::write(
        folder.path().join("doma.toml"),
        "schema = 1\n[preferences.minesweeper]\nquestions = false\n",
    )
    .unwrap();
    for name in ["desktop", "laptop"] {
        let dir = folder.path().join("hosts").join(name);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("doma.toml"), "").unwrap();
    }
    let mut profile = Profile::load(folder.path(), None).unwrap();
    let before = json!({"level":"beginner","own":{"wide":9,"high":9,"mines":10}});
    let after = json!({"level":"custom","own":{"wide":20,"high":16,"mines":120}});
    let changes = preference_changes(
        "minesweeper",
        &before,
        &after,
        Computers::Only(vec!["laptop".into()]),
    );
    assert_eq!(changes.len(), 2);
    for change in changes {
        profile.apply(&change).unwrap();
    }
    profile.save().unwrap();
    let profile = Profile::load(folder.path(), None).unwrap();
    assert_eq!(
        profile
            .setup(Some("desktop"))
            .unwrap()
            .preferences("minesweeper"),
        json!({"questions":false})
    );
    let mut expected = after;
    expected["questions"] = false.into();
    assert_eq!(
        profile
            .setup(Some("laptop"))
            .unwrap()
            .preferences("minesweeper"),
        expected
    );
}

#[test]
fn app_preferences_merge_independent_fields_but_keep_a_pair_together() {
    use doma_profile::merge_toml;
    let base = "[preferences.explorer.habits]\ntree = true\nsize = [350, 400]\n";
    let ours = base.replace("true", "false");
    let theirs = base.replace("350", "360");
    let (text, conflicts) = merge_toml("doma.toml", base, &ours, &theirs).unwrap();
    assert!(conflicts.is_empty());
    let merged: serde_json::Value = toml::from_str(&text).unwrap();
    assert_eq!(
        merged["preferences"]["explorer"]["habits"],
        json!({"tree": false, "size": [360, 400]})
    );
    let ours = base.replace("400", "450");
    let (_, conflicts) = merge_toml("doma.toml", base, &ours, &theirs).unwrap();
    assert_eq!(conflicts.len(), 1);
    assert_eq!(conflicts[0].key, "preferences.explorer.habits.size");
}

#[test]
fn app_preferences_clearing_an_inherited_field_affects_only_this_computer() {
    use doma_profile::preference_changes;
    let folder = tempfile::tempdir().unwrap();
    std::fs::write(
        folder.path().join("doma.toml"),
        "schema = 1\n[preferences.services]\nsystem = true\ncolumns = {sort = 'name'}\n",
    )
    .unwrap();
    for name in ["desktop", "laptop"] {
        let dir = folder.path().join("hosts").join(name);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("doma.toml"), "").unwrap();
    }
    let read = || Profile::load(folder.path(), None).unwrap();
    let original = json!({"system":true,"columns":{"sort":"name"}});
    let mut before = original.clone();
    for after in [json!({"system":true,"columns":{}}), json!({})] {
        let mut profile = read();
        let here = Computers::Only(vec!["laptop".into()]);
        for change in preference_changes("services", &before, &after, here) {
            profile.apply(&change).unwrap();
        }
        profile.save().unwrap();
        let laptop = read()
            .setup(Some("laptop"))
            .unwrap()
            .preferences("services");
        assert_eq!(laptop.get("system"), after.get("system"));
        assert_eq!(laptop["columns"]["sort"], serde_json::Value::Null);
        assert_eq!(
            read()
                .setup(Some("desktop"))
                .unwrap()
                .preferences("services"),
            original
        );
        before = after;
    }
}

#[test]
fn app_preferences_omitting_an_empty_map_keeps_unseen_additions() {
    use doma_profile::preference_changes;
    let before = json!({"left-alone":{"org.example.Editor":"Editor"}});
    let changes = preference_changes("watcher", &before, &json!({}), Computers::All);
    assert_eq!(
        changes,
        [Change::Unset {
            key: "preferences.watcher.left-alone.\"org.example.Editor\"".into(),
            computers: Computers::All,
        }]
    );
}

#[test]
fn the_build_queue_has_its_own_columns_and_accepts_older_layouts() {
    let dir = tempfile::tempdir().unwrap();
    let mut profile = Profile::create(dir.path(), "Test", "1.0").unwrap();
    let mut old = json!({"columns":{"widths":{"status":140.0},"sort":"time"}});
    profile.apply(&set("build-monitor", old.clone())).unwrap();
    let settings = profile.setup(None).unwrap().build_monitor.unwrap();
    assert!(settings.live_columns.is_none());
    old["live-columns"] = json!({"sort":"cpu","backwards":true,"widths":{"ram":120.0}});
    profile.apply(&set("build-monitor", old.clone())).unwrap();
    profile.save().unwrap();
    let loaded = Profile::load(dir.path(), None).unwrap();
    let settings = loaded.setup(None).unwrap().build_monitor.unwrap();
    assert_eq!(settings.columns.sort.as_deref(), Some("time"));
    let live = settings.live_columns.unwrap();
    assert_eq!(live.sort.as_deref(), Some("cpu"));
    assert!(live.backwards);
    assert_eq!(live.widths["ram"], 120.0);
    old["live-columns"]["widths"]["ram"] = json!(-1);
    assert!(profile.apply(&set("build-monitor", old)).is_err());
}
