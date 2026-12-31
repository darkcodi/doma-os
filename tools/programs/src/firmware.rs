//! Compare immutable commits, never a checked-out historical build script.
//! Use the same Cargo dependency closure as the Folder fingerprint.
use anyhow::{Context, Result, ensure};
use std::{fs, path::Path, process::Command};

fn cargo_inputs_match(old: &Path, new: &Path) -> Result<bool> {
    // Embed our own evaluator. Both historical trees are only data, and
    // Nix has no reason to fetch or build anything here.
    let expr = format!(
        "let inputs = {}; in inputs (builtins.toPath (builtins.getEnv \"OLD_ROOT\")) == inputs (builtins.toPath (builtins.getEnv \"NEW_ROOT\"))",
        include_str!("../../../nix/archives/boot-cargo.nix")
    );
    // Build-server sandboxes expose the system tools outside PATH. An
    // in-memory evaluator needs no Nix daemon or writable store.
    let installed = Path::new("/run/current-system/sw/bin/nix");
    let output = Command::new(if installed.is_file() {
        installed
    } else {
        Path::new("nix")
    })
    .env("OLD_ROOT", old)
    .env("NEW_ROOT", new)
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
        &expr,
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

pub fn same_boot_inputs(previous: &str, source: &str) -> Result<bool> {
    for sha in [previous, source] {
        ensure!(
            sha.len() == 40 && sha.bytes().all(|b| b.is_ascii_hexdigit()),
            "expected a full Git commit"
        );
    }
    let status = Command::new("git")
        .args(["merge-base", "--is-ancestor", previous, source])
        .status()?;
    if !status.success() {
        return Ok(false);
    }
    let unchanged = |files: &[&str]| -> Result<bool> {
        let status = Command::new("git")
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
    if !unchanged(&[
        "rust-toolchain.toml",
        ".cargo",
        "crates/boot-menu",
        "crates/splash",
        "crates/look/assets",
    ])? {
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
            let output = Command::new("git")
                .args(["show", &format!("{sha}:{file}")])
                .output()?;
            ensure!(output.status.success(), "cannot read {sha}:{file}");
            fs::write(root.join(file), output.stdout)?;
        }
    }
    cargo_inputs_match(&old, &new)
}

#[cfg(test)]
mod tests {
    use super::*;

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
