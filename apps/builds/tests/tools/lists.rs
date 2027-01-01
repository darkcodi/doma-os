//! Lists as earlier versions left them, and what shows while they are read.

use super::super::*;
use std::path::Path;
use std::process::Command;

fn git(root: &Path, args: &[&str]) {
    let git = Command::new("git").arg("-C").arg(root).args(args).output();
    assert!(git.unwrap().status.success());
}

fn project(key: &str, root: &Path) -> doma_build_server::ToolProject {
    let members = ["bar", "explorer", "mail", "toolkit"];
    fs::create_dir_all(root).unwrap();
    fs::write(
        root.join("Cargo.toml"),
        format!("[workspace]\nmembers = {members:?}\n"),
    )
    .unwrap();
    for name in members {
        fs::create_dir_all(root.join(name)).unwrap();
        fs::write(
            root.join(name).join("Cargo.toml"),
            format!("[package]\nname = '{name}'\n"),
        )
        .unwrap();
    }
    doma_build_server::ToolProject {
        key: key.repeat(64),
        name: root.file_name().unwrap().to_str().unwrap().into(),
        root: Some(root.to_owned()),
        ..Default::default()
    }
}

#[test]
fn copies_and_folders_that_are_gone_leave_one_row_for_the_project() {
    let (dir, state) = private();
    local(&state);
    let warm = dir.path().join("warm");
    catalog(&state, &project("a", &warm));
    git(&warm, &["init", "-q"]);
    let address = "git@github.com:darkcodi/doma-os.git";
    git(&warm, &["remote", "add", "origin", address]);
    for (key, name) in [("b", "tree"), ("c", "doma-fix"), ("d", "src")] {
        catalog(&state, &project(key, &dir.path().join(name)));
    }
    for (key, name) in [("e", "ws"), ("f", "ws-old"), ("0", "b5")] {
        let root = dir.path().join(name);
        catalog(&state, &project(key, &root));
        fs::remove_dir_all(root).unwrap();
    }
    // The name of a workspace inside a repository is a long one.
    let deep = doma_build_server::ToolProject {
        name: "les_kvm/km-host-configurator".into(),
        tools: "9".repeat(64),
        ..project("9", &dir.path().join("les_kvm"))
    };
    catalog(&state, &deep);
    let paired = doma_build_server::ToolProject {
        key: "8".repeat(64),
        name: "doma-os".into(),
        client: "laptop".into(),
        ..Default::default()
    };
    catalog(&state, &paired);
    let mut app = open(&state, &["--settings"]);
    app.click("builds.properties.1");
    let mut shown = vec![];
    let mut todo = vec![app.tree()];
    while let Some(node) = todo.pop() {
        shown.push(node.name.to_string());
        todo.extend(node.children);
    }
    let has = |name: &str| shown.iter().any(|shown| shown == name);
    assert!(has("doma-os") && has("doma-os · laptop"), "{shown:?}");
    for name in ["warm", "tree", "doma-fix", "src", "ws", "ws-old", "b5"] {
        assert!(!has(name), "{name} in {shown:?}");
    }
    screenshot(&mut app, "tools-one-row");
    let folder = state.settings_path().with_file_name("tool-projects");
    assert_eq!(fs::read_dir(folder).unwrap().count(), 6);
}

#[test]
fn the_window_claims_nothing_about_a_server_before_it_knows() {
    let (_dir, state) = private();
    local(&state);
    let path = state.settings_path();
    let (real, said) = (path.with_extension("real"), fs::read(&path).unwrap());
    fs::rename(&path, &real).unwrap();
    // Whoever reads it waits until the test writes something.
    let (kind, mode) = (rustix::fs::FileType::Fifo, rustix::fs::Mode::RWXU);
    rustix::fs::mknodat(rustix::fs::CWD, &path, kind, mode, 0).unwrap();
    let held = state.clone();
    let mut app = Harness::with(
        APP,
        1.0,
        serde_json::Value::Null,
        vec!["--settings".into()],
        move |start, cx| Monitor::with(start, cx, Ok(held.clone()), Hands::default()),
    );
    let mut pipe = fs::OpenOptions::new().write(true).open(&path).unwrap();
    app.settle();
    for claim in ["builds.where", "builds.set-up", "builds.enable"] {
        assert!(!app.has(claim), "{claim} shows before anything is known");
    }
    fs::rename(&real, &path).unwrap();
    std::io::Write::write_all(&mut pipe, &said).unwrap();
    drop(pipe);
    app.wait_until("the settings", |app| app.has("builds.where"));
    let says = app.node("builds.where").name;
    assert!(says.contains("use the build server on this"), "{says}");
    app.wait();
    // Build Monitor still gets its reports, although this window read none.
    write(&state, &sample(1));
    app.click("builds.monitor");
    app.wait_until("the reports", |app| app.has("builds.history"));
}
