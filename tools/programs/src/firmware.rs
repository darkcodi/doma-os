//! Compare immutable commits, never a checked-out historical build script.
//! Use the same Cargo dependency closure as the Folder fingerprint.
use anyhow::{Context, Result, ensure};
use std::{ffi::OsStr, fs, path::Path, process::Command};

/// What an expression says that only reads files.
fn evaluate(expr: &str, variables: &[(&str, &OsStr)]) -> Result<serde_json::Value> {
    // Build-server sandboxes expose the system tools outside PATH. An
    // in-memory evaluator needs no Nix daemon or writable store.
    let installed = Path::new("/run/current-system/sw/bin/nix");
    let output = Command::new(if installed.is_file() {
        installed
    } else {
        Path::new("nix")
    })
    .envs(variables.iter().copied())
    .args([
        "--offline",
        "--store",
        "dummy://",
        "--extra-experimental-features",
        "nix-command",
        "--option",
        "allow-import-from-derivation",
        "false",
        "eval",
        "--impure",
        "--json",
        "--expr",
        expr,
    ])
    .output()
    .context("could not compare the boot menu dependencies")?;
    ensure!(
        output.status.success(),
        "cannot check boot menu dependencies: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(serde_json::from_slice(&output.stdout)?)
}

fn cargo_inputs_match(old: &Path, new: &Path) -> Result<bool> {
    // Embed our own evaluator. Both historical trees are only data, and
    // Nix has no reason to fetch or build anything here.
    let expr = format!(
        "let inputs = {}; in inputs (builtins.toPath (builtins.getEnv \"OLD_ROOT\")) == inputs (builtins.toPath (builtins.getEnv \"NEW_ROOT\"))",
        include_str!("../../../nix/archives/boot-cargo.nix")
    );
    Ok(serde_json::from_value(evaluate(
        &expr,
        &[("OLD_ROOT", old.as_os_str()), ("NEW_ROOT", new.as_os_str())],
    )?)?)
}

/// What the boot menu is drawn from. Its build reads nothing else in
/// `crates/look/assets`, so a new icon there keeps the boot menu.
const ASSETS: [&str; 4] = [
    "look.toml",
    "icons/64/doma.svg",
    "fonts/tahoma.ttf",
    "fonts/tahomabd.ttf",
];

pub fn same_boot_inputs(previous: &str, source: &str) -> Result<bool> {
    same_in(Path::new("."), previous, source)
}

fn same_in(checkout: &Path, previous: &str, source: &str) -> Result<bool> {
    let git = || {
        let mut git = Command::new("git");
        git.current_dir(checkout);
        git
    };
    for sha in [previous, source] {
        ensure!(
            sha.len() == 40 && sha.bytes().all(|b| b.is_ascii_hexdigit()),
            "expected a full Git commit"
        );
    }
    let status = git()
        .args(["merge-base", "--is-ancestor", previous, source])
        .status()?;
    if !status.success() {
        return Ok(false);
    }
    let unchanged = |files: &[&str]| -> Result<bool> {
        let status = git()
            .args([
                "diff",
                "--quiet",
                "--no-ext-diff",
                "--no-textconv",
                previous,
                source,
                "--",
            ])
            .args(files)
            .status()?;
        ensure!(
            matches!(status.code(), Some(0 | 1)),
            "cannot compare boot menu sources"
        );
        Ok(status.success())
    };
    let assets = ASSETS.map(|part| format!("crates/look/assets/{part}"));
    let mut sources = vec![
        "rust-toolchain.toml",
        ".cargo",
        "crates/boot-menu",
        "crates/splash",
    ];
    sources.extend(assets.iter().map(String::as_str));
    if !unchanged(&sources)? {
        return Ok(false);
    }
    let files = ["Cargo.toml", "Cargo.lock"];
    if unchanged(&files)? {
        return Ok(true);
    }
    let tmp = tempfile::tempdir()?;
    let old = tmp.path().join("before");
    let new = tmp.path().join("after");
    for (root, sha) in [(&old, previous), (&new, source)] {
        fs::create_dir(root)?;
        for file in files {
            let output = git().args(["show", &format!("{sha}:{file}")]).output()?;
            ensure!(output.status.success(), "cannot read {sha}:{file}");
            fs::write(root.join(file), output.stdout)?;
        }
    }
    cargo_inputs_match(&old, &new)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    // Files of the boot menu, one of each kind.
    const REAL: [&str; 8] = [
        "rust-toolchain.toml",
        ".cargo/config.toml",
        "crates/boot-menu/src/menu.rs",
        "crates/splash/src/pen.rs",
        "crates/look/assets/look.toml",
        "crates/look/assets/icons/64/doma.svg",
        "crates/look/assets/fonts/tahoma.ttf",
        "crates/look/assets/fonts/tahomabd.ttf",
    ];

    #[test]
    fn only_what_the_boot_menu_reads_needs_a_new_one() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path();
        let git = |args: &[&str]| -> Result<String> {
            let output = Command::new("git")
                .current_dir(root)
                .args(["-c", "user.name=Test", "-c", "user.email=test@localhost"])
                .args([
                    "-c",
                    "commit.gpgSign=false",
                    "-c",
                    "core.hooksPath=/dev/null",
                ])
                .args(args)
                .output()?;
            ensure!(output.status.success(), "git {args:?} failed");
            Ok(String::from_utf8(output.stdout)?.trim().to_owned())
        };
        let write = |file: &str, text: &str| -> Result<String> {
            let path = root.join(file);
            fs::create_dir_all(path.parent().unwrap())?;
            fs::write(path, text)?;
            git(&["add", "--all"])?;
            git(&["commit", "--quiet", "-m", file])?;
            git(&["rev-parse", "HEAD"])
        };
        git(&["init", "--quiet"])?;
        for file in REAL {
            write(file, "before")?;
        }
        let mut before = git(&["rev-parse", "HEAD"])?;
        let icon = write("crates/look/assets/icons/16/new.svg", "an icon")?;
        assert!(same_in(root, &before, &icon)?);
        before = icon;
        for file in REAL {
            let after = write(file, "after")?;
            assert!(!same_in(root, &before, &after)?, "{file}");
            before = after;
        }
        Ok(())
    }

    /// A Folder brings no boot menu of its own. Its source compares what the
    /// running system has recorded about the installed one.
    #[test]
    fn a_folder_keeps_the_installed_boot_menu_only_with_the_same_inputs() -> Result<()> {
        // What the recipe up to 1 January 2027 says about these files.
        const BEFORE: &str = "8ee51114a4e6810efd44ea181e64b52e75ac6131df6801baed4550cd9610153c";
        let tmp = tempfile::tempdir()?;
        let root = tmp.path();
        let write = |file: &str, text: &str| -> Result<()> {
            let path = root.join(file);
            fs::create_dir_all(path.parent().unwrap())?;
            Ok(fs::write(path, text)?)
        };
        let lock = "version = 4\n[[package]]\nname = \"doma-boot-menu\"\nversion = \"1\"\n";
        write(
            "nix/archives/boot-inputs.nix",
            include_str!("../../../nix/archives/boot-inputs.nix"),
        )?;
        write(
            "nix/archives/boot-cargo.nix",
            include_str!("../../../nix/archives/boot-cargo.nix"),
        )?;
        write(
            "Cargo.toml",
            "[workspace.dependencies]\n[profile.release]\n",
        )?;
        write("Cargo.lock", lock)?;
        for file in REAL {
            write(file, "before")?;
        }
        // The new fingerprint, and whether the recorded one is good enough.
        let ask = |recorded: &str| -> Result<(String, bool)> {
            let expr = r#"let
              root = /. + builtins.getEnv "ROOT";
              inputs = import (root + "/nix/archives/boot-inputs.nix") root;
            in [ inputs.fingerprint (inputs.matches (builtins.getEnv "RECORDED")) ]"#;
            let variables = [("ROOT", root.as_os_str()), ("RECORDED", recorded.as_ref())];
            Ok(serde_json::from_value(evaluate(expr, &variables)?)?)
        };
        let (recorded, old_is_fine) = ask(BEFORE)?;
        assert!(old_is_fine && recorded != BEFORE);
        assert!(!ask("")?.1 && !ask(&"a".repeat(64))?.1);

        write("crates/look/assets/icons/16/new.svg", "an icon")?;
        assert_eq!(ask(&recorded)?, (recorded.clone(), true));
        // The old one can't say what has changed.
        assert!(!ask(BEFORE)?.1);
        fs::remove_file(root.join("crates/look/assets/icons/16/new.svg"))?;
        fs::remove_dir(root.join("crates/look/assets/icons/16"))?;

        let changes = REAL.map(|file| (file, "before", "after".to_owned()));
        let locked = ("Cargo.lock", lock, lock.replace("\"1\"", "\"2\""));
        for (file, text, other) in changes.into_iter().chain([locked]) {
            write(file, &other)?;
            let (changed, fine) = ask(&recorded)?;
            assert!(changed != recorded && !fine && !ask(BEFORE)?.1, "{file}");
            write(file, text)?;
        }
        assert!(ask(&recorded)?.1 && ask(BEFORE)?.1);
        fs::remove_file(root.join("crates/look/assets/look.toml"))?;
        assert!(ask(&recorded).is_err());
        Ok(())
    }

    /// An input that is missing in the list would ship an old boot menu
    /// without a word. These sources say what the build reads.
    #[test]
    fn the_list_has_every_file_that_the_build_reads() {
        // The text after each `start`, up to `end`.
        fn between<'a>(text: &'a str, start: &str, end: &str) -> Vec<&'a str> {
            text.split(start)
                .skip(1)
                .filter_map(|rest| Some(rest.split_once(end)?.0))
                .collect()
        }
        let ours = BTreeSet::from(ASSETS.map(String::from));
        let build = include_str!("../../../crates/boot-menu/build.rs");
        let worker = include_str!("../../../services/build-server/src/folder_worker.rs");
        let folder = include_str!("../../../nix/archives/boot-inputs.nix");
        for (name, text, start) in [
            ("build.rs", build, "for part in ["),
            ("folder_worker.rs", worker, "for part in ["),
            ("boot-inputs.nix", folder, "pictures = ["),
        ] {
            let list = between(text, start, "]");
            assert_eq!(list.len(), 1, "{name}");
            let theirs = list[0].split('"').skip(1).step_by(2).map(String::from);
            assert_eq!(theirs.collect::<BTreeSet<_>>(), ours, "{name}");
        }
        // What `doma-splash` opens for it, whatever build.rs says.
        let assets = include_str!("../../../crates/splash/src/assets.rs");
        let firmware = include_str!("../../../crates/splash/src/firmware.rs");
        assert_eq!(assets.matches("fs::read").count(), 3);
        let mut read = BTreeSet::from(["look.toml".to_owned()]);
        for name in between(assets, "letters(\"", "\"") {
            read.insert(format!("fonts/{name}"));
        }
        for name in between(firmware, ".icon(\"", "\"") {
            read.insert(format!("icons/{name}.svg"));
        }
        assert_eq!(read, ours);
    }

    #[test]
    fn only_the_boot_menu_dependency_closure_counts() -> Result<()> {
        let old = tempfile::tempdir()?;
        let new = tempfile::tempdir()?;
        let manifest = r#"
[workspace.dependencies]
ink = "1"
unrelated = "1"
[profile.release]
panic = "abort"
"#;
        let lock = r#"
version = 4
[[package]]
name = "doma-boot-menu"
version = "1"
dependencies = ["ink 1.0"]
[[package]]
name = "ink"
version = "1.0"
dependencies = ["transitive"]
[[package]]
name = "ink"
version = "2.0"
checksum = "ignored"
[[package]]
name = "transitive"
version = "1.2"
checksum = "used"
"#;
        for path in [old.path(), new.path()] {
            fs::write(path.join("Cargo.toml"), manifest)?;
            fs::write(path.join("Cargo.lock"), lock)?;
        }
        fs::write(
            new.path().join("Cargo.toml"),
            manifest.replace("unrelated", "another"),
        )?;
        fs::write(
            new.path().join("Cargo.lock"),
            lock.replace("ignored", "other"),
        )?;
        assert!(cargo_inputs_match(old.path(), new.path())?);
        fs::write(
            new.path().join("Cargo.lock"),
            lock.replace("used", "changed"),
        )?;
        assert!(!cargo_inputs_match(old.path(), new.path())?);
        fs::write(new.path().join("Cargo.lock"), lock)?;
        fs::write(
            new.path().join("Cargo.toml"),
            manifest.replace("ink", "paper"),
        )?;
        assert!(!cargo_inputs_match(old.path(), new.path())?);
        Ok(())
    }
}
