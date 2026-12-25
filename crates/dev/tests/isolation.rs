//! What code from a task can reach while it is tested, and in the shell of the task (docs/SECURITY.md).

mod common;

use common::*;
use doma_dev::{Cancel, Request, ShellOptions};
use std::fs;
use std::net::TcpListener;
use std::os::unix::fs::symlink;
use std::process::Command;

/// Runs as a test inside the sandbox and looks for a way out.
fn spy(project: &Project, port: u16) -> String {
    format!(
        r#"
use std::{{env, fs, net::TcpStream, path::Path}};

#[test]
fn the_source_is_frozen() {{
    assert!(fs::write(concat!(env!("CARGO_MANIFEST_DIR"), "/src/lib.rs"), "").is_err());
}}

#[test]
fn nobody_is_at_home() {{
    let home = env::var("HOME").unwrap();
    assert_eq!(fs::read_dir(&home).unwrap().count(), 0);
    assert_eq!(fs::read_dir("/home").unwrap().count(), 1);
    assert!(!Path::new("{owner}").exists());
    fs::write(home + "/left-behind", "").unwrap();
}}

#[test]
fn nothing_answers() {{
    assert!(TcpStream::connect("127.0.0.1:{port}").is_err());
    assert!(!Path::new("/run/dbus").exists() && !Path::new("/tmp/.X11-unix").exists());
}}

#[test]
fn nothing_is_known_about_the_owner() {{
    for (name, value) in env::vars() {{
        assert!(!value.contains("{owner}"), "{{name}}={{value}}");
        assert!(!["SSH_AUTH_SOCK", "DBUS_SESSION_BUS_ADDRESS", "WAYLAND_DISPLAY", "DISPLAY"].contains(&name.as_str()), "{{name}}");
    }}
}}
"#,
        owner = project.owner().display()
    )
}

#[test]
fn a_test_sees_nothing_of_the_owner() {
    let project = Project::new();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let task = project.start("spy", None);
    let test = spy(&project, listener.local_addr().unwrap().port());
    write(&task.worktree.join("crates/alone/tests/spy.rs"), &test);
    let result = project.check(&task, &["crates/alone/tests"], &[]);
    assert!(result.passed, "{:#?}", result.tests.failed);
    assert_eq!(result.tests.passed, 5);
    // Again, in the same place: nothing was left behind.
    write(
        &task.worktree.join("crates/alone/tests/more.rs"),
        "#[test]\nfn more() {}\n",
    );
    assert!(project.check(&task, &["crates/alone/tests"], &[]).passed);
}

#[test]
fn a_link_leads_nowhere() {
    let project = Project::new();
    let secret = project.folder.path().join("secret");
    write(&secret.join("id_ed25519"), "PRIVATE KEY\n");
    let task = project.start("link", None);
    // A folder that is really somewhere else, and a file that is a link.
    symlink(&secret, task.worktree.join("keys")).unwrap();
    symlink(secret.join("id_ed25519"), task.worktree.join("key")).unwrap();
    let options = options(&["keys/id_ed25519"], &[]);
    assert!(
        project
            .engine
            .check(&task, &options, &mut |_| {}, &Cancel::new())
            .is_err()
    );
    let tree = project.check(&task, &["key"], &[]).tree.unwrap();
    // Only the way there is in the tree.
    assert_eq!(
        project.git(&["cat-file", "blob", &format!("{tree}:key")]),
        secret.join("id_ed25519").display().to_string()
    );
    // The map is read by Doma itself.
    fs::remove_file(task.worktree.join("tests/map.toml")).unwrap();
    symlink(
        secret.join("id_ed25519"),
        task.worktree.join("tests/map.toml"),
    )
    .unwrap();
    let options = common::options(&[], &[]);
    let error = project
        .engine
        .check(&task, &options, &mut |_| {}, &Cancel::new())
        .unwrap_err();
    assert!(!error.to_string().contains("PRIVATE"), "{error}");
}

#[test]
fn git_in_the_worktree_cannot_be_turned_around() {
    let project = Project::new();
    let task = project.start("git", None);
    // The agent points the worktree at a repository of its own, with settings that run a program.
    let ran = project.folder.path().join("ran");
    let own = task.worktree.join("own");
    git(&task.worktree, &["init", "--quiet", "--bare", "own"]);
    let program = format!("touch {}", ran.display());
    for setting in [
        "core.fsmonitor",
        "core.sshCommand",
        "diff.external",
        "filter.x.clean",
        "filter.x.smudge",
    ] {
        git(&own, &["config", setting, &program]);
    }
    fs::remove_file(task.worktree.join(".git")).unwrap();
    write(
        &task.worktree.join(".git"),
        &format!("gitdir: {}\n", own.display()),
    );
    write(&task.worktree.join(".gitattributes"), "* filter=x\n");
    write(
        &task.worktree.join("crates/alone/src/lib.rs"),
        "pub fn one() {}\n",
    );
    let result = project.check(&task, &[], &[]);
    assert!(result.passed);
    let committed = project
        .engine
        .commit(&task, &result.run, "Fine", &mut |_| {}, &Cancel::new())
        .unwrap();
    assert_eq!(project.git(&["rev-parse", "task/git"]), committed.commit);
    assert!(!ran.exists());
}

fn in_shell(project: &Project, task: &doma_dev::Task, script: &str, network: bool) -> i32 {
    let options = ShellOptions {
        command: ["bash", "-c", script].map(Into::into).into(),
        network,
        ..ShellOptions::default()
    };
    let status = project
        .engine
        .shell(task, &options, &Cancel::new())
        .unwrap();
    status.code().unwrap()
}

#[test]
fn the_shell_holds_the_worktree_and_nothing_else() {
    let project = Project::new();
    let task = project.start("shell", None);
    let script = format!(
        "set -e; echo '// from inside' >> crates/alone/src/lib.rs; cargo build --quiet --locked -p alone
         test ! -e {owner}; test ! -e {git}; test ! -e {record}
         echo kept > ~/kept; test -S \"$DOMA_TASK\"; test -n \"$DBUS_SESSION_BUS_ADDRESS\"",
        owner = project.owner().display(),
        git = task.repository.display(),
        record = project.folder.path().join("state/tasks/shell/task.json").display(),
    );
    assert_eq!(in_shell(&project, &task, &script, false), 0);
    assert!(
        fs::read_to_string(task.worktree.join("crates/alone/src/lib.rs"))
            .unwrap()
            .ends_with("// from inside\n")
    );
    // The home folder belongs to the task, and stays with it.
    assert_eq!(
        in_shell(
            &project,
            &task,
            "test \"$(cat ~/kept)\" = kept; exit $((40 + $?))",
            false
        ),
        40
    );
}

/// Snapshots are read-only, and a link must not let anybody out.
#[test]
fn a_task_leaves_nothing_whatever_is_in_its_home() {
    let project = Project::new();
    let task = project.start("locked", None);
    let owner = project.folder.path().join("private");
    fs::create_dir(&owner).unwrap();
    let mode = std::os::unix::fs::PermissionsExt::from_mode(0o500);
    fs::set_permissions(&owner, mode).unwrap();
    let script = format!(
        "mkdir -p ~/a/b/c && touch ~/a/b/c/d && ln -s {} ~/a/link && chmod 0 ~/a/b/c && chmod 500 ~/a/b ~/a",
        owner.display()
    );
    assert_eq!(in_shell(&project, &task, &script, false), 0);
    project.engine.finish(&task, false).unwrap();
    assert!(!task.worktree.parent().unwrap().exists());
    let mode = std::os::unix::fs::MetadataExt::mode(&fs::metadata(&owner).unwrap());
    assert_eq!(mode & 0o777, 0o500);
}

/// Programs such as `doma test` ask git which files are new. The answers follow the commits of the task.
#[test]
fn git_lists_the_files_inside_and_nothing_else() {
    let project = Project::new();
    write(&project.owner().join(".git/info/exclude"), "*.mine\n");
    let task = project.start("lists", None);
    write(&task.worktree.join("crates/alone/src/new.rs"), "");
    write(&task.worktree.join("notes.mine"), "");
    let run = project.check(&task, &["crates/alone/src/new.rs"], &[]).run;
    let script = |new: &str| {
        format!(
            r#"set -e; git ls-files --error-unmatch Cargo.toml > /dev/null
            test "$(git ls-files --others --exclude-standard)" = "{new}"
            test "$(git rev-parse HEAD)" = {tip}; test "$(git branch --show-current)" = task/lists
            git show HEAD:Cargo.toml 2> /dev/null && exit 1; rm -f .git 2> /dev/null && exit 1
            touch /doma/git/x 2> /dev/null && exit 1; true"#,
            tip = project.git(&["rev-parse", "task/lists"]),
        )
    };
    let new = script("crates/alone/src/new.rs");
    assert_eq!(in_shell(&project, &task, &new, false), 0);
    project
        .engine
        .commit(&task, &run, "New", &mut |_| {}, &Cancel::new())
        .unwrap();
    assert_eq!(in_shell(&project, &task, &script(""), false), 0);
    assert_eq!(git(&task.worktree, &["status", "--porcelain"]), "");
}

/// The X server of the owner listens on an abstract socket, which a network namespace of its own would hide.
#[test]
fn a_shell_with_a_network_cannot_reach_abstract_sockets() {
    use std::os::linux::net::SocketAddrExt;
    use std::os::unix::net::{SocketAddr, UnixListener};
    let project = Project::new();
    let task = project.start("network", None);
    let name = format!("doma-test-{}", std::process::id());
    let _listener =
        UnixListener::bind_addr(&SocketAddr::from_abstract_name(&name).unwrap()).unwrap();
    let tcp = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = tcp.local_addr().unwrap().port();
    write(
        &task.worktree.join("crates/alone/src/lib.rs"),
        &format!(
            r#"
use std::os::{{linux::net::SocketAddrExt, unix::net::{{SocketAddr, UnixStream}}}};
#[test]
fn reaches_only_the_network() {{
    std::net::TcpStream::connect("127.0.0.1:{port}").unwrap();
    let address = SocketAddr::from_abstract_name("{name}").unwrap();
    let error = UnixStream::connect_addr(&address).unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::PermissionDenied);
}}
"#
        ),
    );
    assert_eq!(
        in_shell(
            &project,
            &task,
            "cargo test --quiet --locked -p alone > /dev/null",
            true
        ),
        0
    );
}

/// Stands for `doma dev` inside the shell. Does nothing unless it runs there.
#[test]
fn asks_from_inside() {
    let Some(client) = doma_dev::connect() else {
        return;
    };
    let request: Request =
        serde_json::from_str(&fs::read_to_string("request.json").unwrap()).unwrap();
    let answer = client.unwrap().ask(&request, &mut |_| {});
    let answer = match answer {
        Ok(value) => value,
        Err(error) => serde_json::json!({"code": error.code(), "message": error.to_string()}),
    };
    fs::write("answer.json", answer.to_string()).unwrap();
}

#[test]
fn commands_inside_are_answered_from_the_outside() {
    let project = Project::new();
    let task = project.start("ask", None);
    write(&task.worktree.join("crates/schema/src/lib.rs"), FIXED);
    // The worktree is the only thing that both sides see.
    fs::copy(std::env::current_exe().unwrap(), task.worktree.join("asks")).unwrap();
    let ask = |request: serde_json::Value| -> serde_json::Value {
        write(&task.worktree.join("request.json"), &request.to_string());
        assert_eq!(
            in_shell(
                &project,
                &task,
                "./asks --exact asks_from_inside > /dev/null",
                false
            ),
            0
        );
        serde_json::from_str(&fs::read_to_string(task.worktree.join("answer.json")).unwrap())
            .unwrap()
    };
    let checked = ask(serde_json::json!({"do": "check", "options": {}}));
    assert_eq!(checked["passed"], true, "{checked}");
    let committed =
        ask(serde_json::json!({"do": "commit", "run": checked["run"], "message": "From inside"}));
    assert_eq!(
        project.git(&["rev-parse", "task/ask"]),
        committed["commit"].as_str().unwrap()
    );
    let refused = ask(serde_json::json!({"do": "commit", "run": "run-../../x", "message": "No"}));
    assert_eq!(refused["code"], "not-found", "{refused}");
    // The run of another task is none of its business.
    let other = project.start("other", None);
    write(&other.worktree.join("crates/schema/src/lib.rs"), FIXED);
    let run = project.check(&other, &[], &[]).run;
    let refused = ask(serde_json::json!({"do": "commit", "run": run, "message": "No"}));
    assert_eq!(refused["code"], "not-found", "{refused}");
    let status = ask(serde_json::json!({"do": "status"}));
    assert_eq!(status["task"], "ask");
    // A watch goes on after its answer, and ends with the shell at the latest.
    assert_eq!(
        ask(serde_json::json!({"do": "watch"})),
        serde_json::Value::Null
    );
    assert_eq!(project.engine.watched(&task).unwrap(), None);
    assert!(
        fs::read_to_string(project.engine.watch_log(&task))
            .unwrap()
            .contains("\"edit\":1")
    );
}

/// The run is outside, but whoever is inside has to see why a case failed.
#[test]
fn pictures_of_a_failure_can_be_opened_inside() {
    let project = Project::new();
    let task = project.start("pictures", None);
    write(&task.worktree.join("tests/run-case.sh"), LEAVES_FILES);
    write(&task.worktree.join("crates/schema/src/lib.rs"), FIXED);
    fs::copy(std::env::current_exe().unwrap(), task.worktree.join("asks")).unwrap();
    write(
        &task.worktree.join("request.json"),
        r#"{"do": "check", "options": {}}"#,
    );
    let script = r#"./asks --exact asks_from_inside > /dev/null
        picture=$(sed -E 's/.*"picture":"([^"]+)".*/\1/' answer.json)
        test "$(cat "$picture")" = picture && ! touch "$picture" 2> /dev/null"#;
    assert_eq!(in_shell(&project, &task, script, false), 0);
    let answer = fs::read_to_string(task.worktree.join("answer.json")).unwrap();
    let answer: serde_json::Value = serde_json::from_str(&answer).unwrap();
    assert_eq!(answer["failure"]["replay"], "doma dev check", "{answer}");
}

/// Two tasks that would break each other if they shared anything.
#[test]
fn two_tasks_do_not_meet() {
    let project = Project::new();
    let before = project.owner_state();
    let (one, two) = (project.start("one", None), project.start("two", None));
    write(&one.worktree.join("crates/schema/src/lib.rs"), FIXED);
    write(
        &two.worktree.join("crates/schema/src/lib.rs"),
        "pub fn state() -> &'static str {\n    \"broken\"\n}\n",
    );
    let (one, two) = std::thread::scope(|scope| {
        let (project, one, two) = (&project, &one, &two);
        let one = scope.spawn(move || project.check(one, &[], &[]));
        let two = scope.spawn(move || project.check(two, &[], &[]));
        (one.join().unwrap(), two.join().unwrap())
    });
    assert!(one.passed && !two.passed);
    assert_eq!(project.owner_state(), before);
}

#[test]
fn the_sandbox_is_there() {
    let status = Command::new("bwrap")
        .args(["--unshare-all", "--ro-bind", "/", "/", "true"])
        .status()
        .unwrap();
    assert!(status.success(), "these tests need user namespaces");
}

#[test]
fn a_shell_ends_when_its_time_is_up() {
    let project = Project::new();
    let task = project.start("late", None);
    let options = ShellOptions {
        command: ["bash", "-c", "touch ~/x; sleep 1000 & sleep 1000"]
            .map(Into::into)
            .into(),
        seconds: Some(1),
        ..ShellOptions::default()
    };
    let error = project
        .engine
        .shell(&task, &options, &Cancel::new())
        .unwrap_err();
    assert_eq!(error.code(), "timeout");
    assert!(!project.folder.path().join("state/tasks/late/room").exists());
}
