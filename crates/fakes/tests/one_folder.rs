//! `tests/commit.sh` and `tests/head.sh`: several agents work in one folder.

use std::fs;
use std::path::Path;
use std::process::{Command, Output};

use tempfile::TempDir;

struct Folder(TempDir);

impl Folder {
    fn new() -> Self {
        let folder = Self(TempDir::new().unwrap());
        folder.git(&["init", "--quiet", "--initial-branch=main"]);
        folder.git(&["config", "user.name", "Amber"]);
        folder.git(&["config", "user.email", "amber@example.com"]);
        folder
    }

    fn write(&self, name: &str, text: &str) {
        let path = self.0.path().join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn git(&self, arguments: &[&str]) -> String {
        let output = Command::new("git")
            .args(arguments)
            .current_dir(self.0.path())
            .output()
            .unwrap();
        assert!(output.status.success(), "{arguments:?}: {output:?}");
        String::from_utf8(output.stdout).unwrap()
    }

    fn script(&self, name: &str, arguments: &[&str]) -> Output {
        Command::new("bash")
            .arg(
                Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("../../tests")
                    .join(name),
            )
            .args(arguments)
            .current_dir(self.0.path())
            .env("DOMA_QUEUE_DIR", self.0.path().join(".git/queue"))
            .env("CARGO_TARGET_DIR", self.0.path().join("target"))
            .env("CARGO_NET_OFFLINE", "true")
            .output()
            .expect("this test needs bash")
    }
}

#[test]
fn a_commit_takes_only_the_named_files_and_leaves_the_others_as_they_were() {
    let folder = Folder::new();
    folder.write("mine", "old");
    folder.write("gone", "old");
    folder.git(&["add", "."]);
    folder.git(&["commit", "--quiet", "-m", "Start"]);

    folder.write("mine", "new");
    folder.write("my folder/new", "new");
    fs::remove_file(folder.0.path().join("gone")).unwrap();
    folder.write("staged by somebody else", "half");
    folder.git(&["add", "staged by somebody else"]);
    folder.write("not staged", "half");

    let output = folder.script(
        "commit.sh",
        &["-m", "Mine", "-m", "Why", "mine", "my folder", "gone"],
    );
    assert!(output.status.success(), "{output:?}");
    assert_eq!(
        folder.git(&["log", "-1", "--format=%B"]).trim(),
        "Mine\n\nWhy"
    );
    let changed = folder.git(&["show", "--format=", "--name-status", "HEAD"]);
    assert_eq!(changed, "D\tgone\nM\tmine\nA\tmy folder/new\n");
    let left = folder.git(&["status", "--short"]);
    assert_eq!(left, "A  \"staged by somebody else\"\n?? \"not staged\"\n");
}

#[test]
fn a_commit_that_misses_a_file_does_not_compile_although_the_folder_does() {
    let folder = Folder::new();
    // As in a repository that is a few days old: Git has packed what is older.
    folder.write(".gitignore", "target\n");
    folder.write("docs/page", "text");
    folder.git(&["add", "."]);
    folder.git(&["commit", "--quiet", "-m", "Start"]);
    folder.git(&["repack", "-a", "-d", "--quiet", "--write-midx"]);

    folder.write(
        "Cargo.toml",
        "[workspace]\n[package]\nname = \"small\"\nversion = \"1.0.0\"\nedition = \"2024\"\n",
    );
    folder.write(
        "Cargo.lock",
        "version = 4\n\n[[package]]\nname = \"small\"\nversion = \"1.0.0\"\n",
    );
    folder.write("src/lib.rs", "mod other;\n");
    folder.write("src/other.rs", "");
    folder.git(&["add", "Cargo.toml", "Cargo.lock", "src/lib.rs"]);
    folder.git(&["commit", "--quiet", "-m", "Without the other file"]);
    let before = folder.git(&["status", "--short"]);

    let output = folder.script("head.sh", &[]);
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    assert!(
        String::from_utf8_lossy(&output.stdout).contains("file not found for module"),
        "{output:?}"
    );
    assert_eq!(folder.git(&["status", "--short"]), before);

    folder.git(&["add", "src/other.rs"]);
    folder.git(&["commit", "--quiet", "-m", "With it"]);
    let output = folder.script("head.sh", &["HEAD"]);
    assert!(output.status.success(), "{output:?}");
}
