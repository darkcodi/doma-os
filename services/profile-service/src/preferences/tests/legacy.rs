//! The old JSON shapes, including data that must never turn up in Git.
use super::temporary;
use crate::{Service, own, preferences};
use doma_profile::Profile;
use serde_json::{Value, json};
use std::{fs, path::Path};

fn write(dir: &Path, path: &str, value: Value) {
    let file = dir.join(path);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(file, serde_json::to_vec(&value).unwrap()).unwrap();
}

fn window(service: &Service, app: &str, value: Value) {
    write(
        &service.places.state,
        &format!("apps/{app}.json"),
        json!({"app":value, "windows":[{"key":"private"}], "saved-by":"0.2.6"}),
    );
}

fn saved(dir: &Path, file: &str) -> Value {
    serde_json::from_slice(&fs::read(dir.join(file)).unwrap()).unwrap()
}

#[test]
fn app_preferences_import_all_sources_once_and_keep_work_out_of_the_selected_host() {
    let tmp = tempfile::tempdir().unwrap();
    let service = temporary(tmp.path());
    own::create(&service, "Studio", "office").unwrap();
    let other = service.places.profile.join("hosts/laptop");
    Profile::create(&other, "Laptop", "1.0").unwrap();
    let other = other.join("doma.toml");
    let untouched = fs::read(&other).unwrap();
    let state = &service.places.state;
    let xdg = tmp.path().join("xdg/doma");
    let selected = service.places.active().join("doma.toml");
    let original = fs::read(&selected).unwrap();
    // Some installations already completed the earlier Mail and Builds import.
    fs::write(state.join("app-settings-imported"), "1\n").unwrap();
    let choices = [
        ("calculator", json!({"digit-grouping":true})),
        (
            "devices",
            json!({"by":"Connection", "chosen":"private", "sheets":["private"]}),
        ),
        (
            "events",
            json!({"log":null,"everything":true,"oldest-first":true,"unfolded":true,
            "columns":{"widths":{"time":40.0}}}),
        ),
        (
            "explorer",
            json!({"habits":{"tree":true,"size":[640.0,480.0],"extracts":true},
            "folders":[{"folder":"~/A.B","view":"list"},{"folder":"~/A.B","view":"details",
            "hidden":true,"sort":"after-reboot","places":{"a.txt":[15,22]}}],
            "open":[{"key":"private"}],"works":[{"unfinished":"private"}]}),
        ),
        (
            "minesweeper",
            json!({"level":null,"own":{"wide":15,"high":12,"mines":33},
            "questions":false,"name":"private","best":{"beginner":["private"]}}),
        ),
        (
            "notepad",
            json!({"settings":{"wrap":false,"even":true,"size":18,"status":true},
            "files":["private"],"selected":[{"start":1,"end":2}]}),
        ),
        (
            "paint",
            json!({"tools":{"tool":"brush","brush":[2,1],"bold":true,"mark":null,
            "colors":[[0,0,0,255],[255,255,255,255]],"palette":vec![[1,2,3,255];28]},
            "files":{"drawing":"private"}}),
        ),
        (
            "printers",
            json!({"shape":"details","queues":[{"id":"private"},{"id":"Study","chosen":7,"short":true}]}),
        ),
        (
            "services",
            json!({"system":true,"columns":{"widths":{},"sort":"name","backwards":true}}),
        ),
        (
            "settings",
            json!({"window":{"shape":"list","selected":"private"},"forms":["private"],
                "pages":{"power":{"each":false,"battery":true,"lid":true}}}),
        ),
        ("software", json!({"only-installed":true,"query":"private"})),
        (
            "solitaire",
            json!({"back":"canal","rules":{"draw":"one","timed":false,"scoring":"vegas"},
            "status-bar":false,"game":{"deal":"private"}}),
        ),
        (
            "tasks",
            json!({"system":true,"tab":"startup","speed":"paused","more":["threads"],
            "off":[{"open":"notepad"}],"processes":{"widths":{"memory":123.0}}}),
        ),
        ("updates", json!({"details":true,"taken":["private"]})),
    ];
    for (app, value) in &choices {
        window(&service, app, value.clone());
    }
    write(
        state,
        "apps/terminal-settings.json",
        json!({"ground":"black","size":18,
        "cursor":"bar","blinks":true,"kept":20000}),
    );
    write(
        state,
        "print.json",
        json!({"apps":{"notepad":{"paper":"A4","margins":"narrow",
        "both-sides":true,"head":null,"foot":false}}}),
    );
    write(
        state,
        "dialogs.json",
        json!({"folders":{"notepad":{"folder":"private","turn":1}},
        "hidden":true,"sort":"name","backwards":false,"shape":"details"}),
    );
    write(
        &xdg,
        "watcher.json",
        json!({"watched":{"lowers":false,"left-alone":{"paint":"Paint"},
        "noticed":[{"part":"private"}]},"low":["private"],"last":4}),
    );

    preferences::start(&service, &xdg).unwrap();
    service.reload().unwrap();
    let setup = service.setup().unwrap();
    assert_eq!(
        setup.preferences.len(),
        18,
        "{:?}",
        setup.preferences.keys()
    );
    assert_eq!(fs::read(&other).unwrap(), untouched);
    assert!(!fs::read_to_string(&selected).unwrap().contains("private"));
    assert_eq!(
        setup.preferences("explorer")["folders"]["~/A.B"]["sort"],
        "after-restart"
    );
    assert_eq!(
        setup.preferences("explorer")["folders"]["~/A.B"]["places"]["a.txt"],
        json!([15, 22])
    );
    assert_eq!(setup.preferences("minesweeper")["level"], "custom");
    assert_eq!(setup.preferences("terminal")["size"], 18);
    assert_eq!(setup.preferences("watcher")["left-alone"]["paint"], "Paint");
    assert_eq!(setup.preferences("print")["apps"]["notepad"]["foot"], false);
    assert_eq!(
        setup.preferences("printers")["status-bars"],
        json!({"Study":false})
    );
    let queues = &saved(state, "apps/printers.json")["app"]["queues"];
    assert_eq!(queues[1], json!({"id":"Study","chosen":7}));
    assert_eq!(
        setup.preferences("settings"),
        json!({"shape":"list","show-each-battery":false})
    );
    assert_eq!(
        saved(state, "apps/settings.json")["app"]["pages"]["power"],
        json!({"battery":true,"lid":true})
    );
    assert_eq!(setup.preferences("tasks")["off"][0]["open"], "notepad");
    assert_eq!(
        setup.preferences("paint")["palette"][27],
        json!([1, 2, 3, 255])
    );
    for (app, _) in choices {
        let file = saved(state, &format!("apps/{app}.json"));
        assert_eq!(file["windows"][0]["key"], "private");
        assert_eq!(file["saved-by"], "0.2.6");
    }
    assert!(!state.join("apps/terminal-settings.json").exists());
    assert!(!state.join("print.json").exists());
    assert_eq!(
        saved(state, "apps/notepad.json")["app"]["files"][0],
        "private"
    );
    assert!(
        saved(state, "apps/notepad.json")["app"]["settings"]
            .get("wrap")
            .is_none()
    );
    assert_eq!(
        saved(state, "apps/explorer.json")["app"]["works"][0]["unfinished"],
        "private"
    );
    assert_eq!(
        saved(state, "apps/minesweeper.json")["app"]["name"],
        "private"
    );
    assert_eq!(
        saved(state, "apps/solitaire.json")["app"]["game"]["deal"],
        "private"
    );
    assert_eq!(
        saved(state, "dialogs.json"),
        json!({"folders":{"notepad":{"folder":"private","turn":1}}})
    );
    assert_eq!(
        saved(&xdg, "watcher.json"),
        json!({"watched":{"noticed":[{"part":"private"}]},"low":["private"],"last":4})
    );

    // An old running app can leave a stale copy again after the upgrade.
    window(&service, "calculator", json!({"digit-grouping":true}));
    fs::write(&selected, &original).unwrap();
    let again = temporary(tmp.path());
    again.reload().unwrap();
    preferences::start(&again, &xdg).unwrap();
    assert!(again.setup().unwrap().preferences.is_empty());
    assert_eq!(fs::read(selected).unwrap(), original);
}

#[test]
fn show_each_battery_migrates_even_when_the_control_panel_window_was_closed() {
    let tmp = tempfile::tempdir().unwrap();
    let service = temporary(tmp.path());
    own::create(&service, "Studio", "office").unwrap();
    window(
        &service,
        "settings",
        json!({"pages":{"power":{"each":false}}}),
    );
    preferences::legacy::import(&service, &service.places.state).unwrap();
    assert_eq!(
        service.setup().unwrap().preferences("settings"),
        json!({"show-each-battery":false})
    );
}

#[test]
fn app_preferences_old_layout_skips_damaged_and_linked_files() {
    let tmp = tempfile::tempdir().unwrap();
    let service = temporary(tmp.path());
    Profile::create(&service.places.profile, "Studio", "1.0").unwrap();
    service.reload().unwrap();
    let state = &service.places.state;
    window(
        &service,
        "updates",
        json!({"details":true,"selected":"private"}),
    );
    window(
        &service,
        "paint",
        json!({"tools":{"mark":{"tool":"line","color":[1,2,3,4],"secret":"private"}}}),
    );
    let broken = state.join("apps/notepad.json");
    fs::write(&broken, "{").unwrap();
    let elsewhere = tmp.path().join("private");
    fs::write(&elsewhere, r#"{"app":{"digit-grouping":true}}"#).unwrap();
    std::os::unix::fs::symlink(&elsewhere, state.join("apps/calculator.json")).unwrap();
    preferences::legacy::import(&service, state).unwrap();
    let setup = service.setup().unwrap();
    assert_eq!(setup.preferences.len(), 1);
    assert_eq!(setup.preferences("updates")["details"], true);
    assert_eq!(fs::read_to_string(broken).unwrap(), "{");
    assert_eq!(
        saved(state, "apps/paint.json")["app"]["tools"]["mark"]["secret"],
        "private"
    );
    assert!(state.join("apps/calculator.json").is_symlink());
    assert!(
        !fs::read_to_string(service.places.profile.join("doma.toml"))
            .unwrap()
            .contains("private")
    );
}

#[test]
fn app_preferences_existing_checkout_and_interrupted_cleanup_win_over_old_files() {
    for extra in [
        "[preferences]\n",
        "[preferences.updates]\ndetails = false\n",
        "",
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let service = temporary(tmp.path());
        let profile = &service.places.profile;
        fs::create_dir_all(profile).unwrap();
        let contents = format!("schema=1\nname='Home'\nbuild='1.0'\n{extra}");
        fs::write(profile.join("doma.toml"), &contents).unwrap();
        service.reload().unwrap();
        let state = &service.places.state;
        window(&service, "calculator", json!({"digit-grouping":true}));
        window(
            &service,
            "updates",
            json!({"details":true,"selected":"private"}),
        );
        if extra.is_empty() {
            fs::write(state.join("app-preferences-imported"), "cleanup\n").unwrap();
        }
        preferences::legacy::import(&service, state).unwrap();
        assert_eq!(
            fs::read_to_string(profile.join("doma.toml")).unwrap(),
            contents
        );
        assert_eq!(
            saved(state, "apps/updates.json")["app"],
            json!({"selected":"private"})
        );
    }
}

#[test]
fn app_preferences_a_failed_import_can_retry_only_in_the_original_checkout() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().unwrap();
    let service = temporary(tmp.path());
    let profile = &service.places.profile;
    Profile::create(profile, "Studio", "1.0").unwrap();
    service.reload().unwrap();
    let state = &service.places.state;
    window(&service, "calculator", json!({"digit-grouping":true}));
    let file = state.join("apps/calculator.json");
    let local = fs::read(&file).unwrap();
    let before = fs::read(profile.join("doma.toml")).unwrap();
    fs::set_permissions(profile, fs::Permissions::from_mode(0o500)).unwrap();
    let failed = preferences::legacy::import(&service, state);
    fs::set_permissions(profile, fs::Permissions::from_mode(0o700)).unwrap();
    // Root can write in a read-only directory too.
    if failed.is_ok() && rustix::process::getuid().is_root() {
        return;
    }
    failed.unwrap_err();
    assert_eq!(fs::read(&file).unwrap(), local);
    assert_eq!(fs::read(profile.join("doma.toml")).unwrap(), before);
    let changed = "schema = 1\nname = 'Other'\nbuild = '1.0'\n";
    fs::write(profile.join("doma.toml"), changed).unwrap();
    preferences::legacy::import(&service, state).unwrap_err();
    assert_eq!(
        fs::read_to_string(profile.join("doma.toml")).unwrap(),
        changed
    );
    assert_eq!(fs::read(&file).unwrap(), local);
    fs::write(profile.join("doma.toml"), before).unwrap();
    preferences::legacy::import(&service, state).unwrap();
    assert_eq!(
        service.setup().unwrap().preferences("calculator")["digit-grouping"],
        true
    );
    assert_eq!(saved(state, "apps/calculator.json")["app"], json!({}));
}
