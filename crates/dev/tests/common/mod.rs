//! A small Doma: a schema that two apps use, a crate on its own, a look, a map and a case.
#![allow(dead_code)]

use doma_dev::{
    Cancel, CheckOptions, Engine, Places, Programs, Progress, RunResult, Selection, StartOptions,
    Task,
};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

pub struct Project {
    pub folder: tempfile::TempDir,
    pub engine: Engine,
}

const FILES: &[(&str, &str)] = &[
    (".gitignore", "target/\n*.secret\n"),
    (
        "Cargo.toml",
        "[workspace]\nresolver = \"3\"\nmembers = [\"apps/*\", \"crates/*\"]\n",
    ),
    (
        "crates/schema/Cargo.toml",
        "[package]\nname = \"schema\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    ),
    (
        "crates/schema/src/lib.rs",
        "/// How long a folder stays.\npub fn state() -> &'static str {\n    \"temporary\"\n}\n\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn has_a_state() {\n        assert!(!super::state().is_empty());\n    }\n}\n",
    ),
    (
        "apps/explorer/Cargo.toml",
        "[package]\nname = \"explorer\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[dependencies]\nschema = { path = \"../../crates/schema\" }\n",
    ),
    (
        "apps/explorer/src/main.rs",
        "fn main() {\n    // The control \"explorer.persistence\"\n    let id = \"explorer.persistence\";\n    println!(\"{id}={}\", schema::state());\n}\n\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn shows_a_state() {\n        assert!(schema::state().len() > 3);\n    }\n}\n",
    ),
    (
        "apps/greeter/Cargo.toml",
        "[package]\nname = \"greeter\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[dependencies]\nschema = { path = \"../../crates/schema\" }\n",
    ),
    (
        "apps/greeter/src/main.rs",
        "fn main() {}\n\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn greets() {\n        assert_ne!(schema::state(), \"broken\");\n    }\n}\n",
    ),
    (
        "crates/alone/Cargo.toml",
        "[package]\nname = \"alone\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    ),
    (
        "crates/alone/src/lib.rs",
        "pub fn one() -> u32 {\n    1\n}\n\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn is_one() {\n        assert_eq!(super::one(), 1);\n    }\n}\n",
    ),
    ("crates/schema/look/colors.toml", "accent = \"#ffcb00\"\n"),
    ("docs/README.md", "# Doma\n"),
    (
        "tests/map.toml",
        r#"schema = 1

[cases]
command = ["sh", "tests/run-case.sh", "{case}"]

[uses]
explorer = ["explorer"]

[[map]]
files = ["crates/schema/look/**"]
why = "colors"
compiled = false
reload = true
cases = ["explorer"]

[[map]]
files = ["docs/**", "tests/run-case.sh"]
why = "text for people"
"#,
    ),
    // Says what the program shows, like `doma test` does.
    (
        "tests/run-case.sh",
        r#"out=$(cargo run --quiet --locked --package explorer) || exit 8
actual=${out#explorer.persistence=}
if [ "$actual" = inherited ]; then
    echo '{"passed":true,"screen":"files-test","frame":1}'
else
    echo '{"passed":false,"cases":[{"case":"explorer.persistence","passed":false,"failure":{"step":2,"code":"timeout","message":"It is '"$actual"'","expected":"inherited","actual":"'"$actual"'"}}]}'
    exit 1
fi
"#,
    ),
    (
        "tests/cases/explorer/persistence.toml",
        "schema = 1\ntitle = \"A subfolder is kept with its parent\"\nfixture = \"temporary-home\"\n\n[[expect]]\ndo = \"wait\"\ntarget = { id = \"explorer.persistence\" }\nuntil = { value = \"inherited\" }\n",
    ),
    ("tests/fixtures/temporary-home/fixture.toml", "schema = 1\n"),
];

/// Instead of `tests/run-case.sh`: a case that fails and leaves a picture and a bundle, like `doma test` does.
pub const LEAVES_FILES: &str = r#"run=$DOMA_STATE/runs/run-1
mkdir -p $run $DOMA_STATE/snapshots/one/source
chmod -R a-w $DOMA_STATE/snapshots
echo picture > $run/a.png
echo input events > $run/explorer.persistence.doma
echo '{"passed":false,"bundle":"'$run/explorer.persistence.doma'","cases":[{"case":"explorer.persistence","passed":false,"failure":{"at":"'$PWD'/tests/a.toml:3","step":1,"code":"timeout","message":"No","picture":"'$run/a.png'"}}]}'
exit 1
"#;

pub const FIXED: &str = "pub fn state() -> &'static str {\n    \"inherited\"\n}\n";

impl Project {
    pub fn new() -> Project {
        let folder = tempfile::tempdir().unwrap();
        let engine = engine(&folder.path().join("state"));
        let project = Project { folder, engine };
        fs::create_dir(project.owner()).unwrap();
        for (path, text) in FILES {
            write(&project.owner().join(path), text);
        }
        project.git(&["init", "--quiet", "--initial-branch=main"]);
        project.git(&["config", "user.name", "Amber"]);
        project.git(&["config", "user.email", "amber@example.org"]);
        let lock = Command::new("cargo")
            .args(["generate-lockfile", "--offline"])
            .current_dir(project.owner())
            .output()
            .unwrap();
        assert!(lock.status.success(), "{lock:?}");
        project.git(&["add", "--all"]);
        project.git(&["commit", "--quiet", "-m", "Start"]);
        // Hooks belong to the owner, and nothing here may run them.
        for hook in [
            "post-checkout",
            "pre-commit",
            "post-commit",
            "reference-transaction",
            "post-index-change",
        ] {
            let path = project.owner().join(".git/hooks").join(hook);
            write(&path, "#!/bin/sh\necho ran >> \"$(dirname \"$0\")/ran\"\n");
            let mode = std::os::unix::fs::PermissionsExt::from_mode(0o755);
            fs::set_permissions(&path, mode).unwrap();
        }
        project
    }

    /// The folder the owner works in.
    pub fn owner(&self) -> PathBuf {
        self.folder.path().join("doma")
    }

    pub fn git(&self, args: &[&str]) -> String {
        git(&self.owner(), args)
    }

    /// Everything about the owner's folder that must not change.
    pub fn owner_state(&self) -> (Vec<u8>, String, String, bool) {
        (
            fs::read(self.owner().join(".git/index")).unwrap(),
            git_quiet(&self.owner(), &["status", "--porcelain=v2"]),
            git_quiet(&self.owner(), &["rev-parse", "HEAD"]),
            self.owner().join(".git/hooks/ran").exists(),
        )
    }

    pub fn start(&self, name: &str, case: Option<&str>) -> Task {
        let options = StartOptions {
            name: name.into(),
            case: case.map(Into::into),
            ..StartOptions::default()
        };
        let started = self
            .engine
            .start(&self.owner(), &options, &mut |_| {}, &Cancel::new());
        started.unwrap().task
    }

    pub fn check(&self, task: &Task, include: &[&str], exclude: &[&str]) -> RunResult {
        self.check_with(task, &options(include, exclude)).0
    }

    pub fn check_with(&self, task: &Task, options: &CheckOptions) -> (RunResult, Vec<Progress>) {
        let mut said = Vec::new();
        let result = self.engine.check(
            task,
            options,
            &mut |progress| said.push(progress),
            &Cancel::new(),
        );
        (result.unwrap(), said)
    }
}

pub fn options(include: &[&str], exclude: &[&str]) -> CheckOptions {
    let list = |paths: &[&str]| paths.iter().map(|path| path.to_string()).collect();
    CheckOptions {
        selection: Selection {
            include: list(include),
            exclude: list(exclude),
        },
        ..CheckOptions::default()
    }
}

pub fn engine(state: &Path) -> Engine {
    let programs = Programs {
        git: "git".into(),
        bwrap: "bwrap".into(),
        nextest: "cargo-nextest".into(),
        nix: "/nowhere/nix".into(),
        cargo_launcher: None,
        slot: env!("CARGO_BIN_EXE_doma-slot").into(),
        doma: None,
    };
    Engine::new(
        Places {
            state: state.into(),
        },
        programs,
    )
    .unwrap()
}

pub fn write(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

pub fn git(folder: &Path, args: &[&str]) -> String {
    // Without the hooks of the test, which are there to catch Doma.
    run_git(
        folder,
        &[&["-c", "core.hooksPath=/dev/null"], args].concat(),
    )
}

/// Looks without refreshing the index.
pub fn git_quiet(folder: &Path, args: &[&str]) -> String {
    run_git(folder, &[&["--no-optional-locks"], args].concat())
}

fn run_git(folder: &Path, args: &[&str]) -> String {
    let output: Output = Command::new("git")
        .args(args)
        .current_dir(folder)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim_end().into()
}
