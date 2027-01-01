//! Lists as earlier versions left them.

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
