//! Prepare the boot menu for `prepare-programs --all`. Run from the same
//! clean checkout as the Linux build. No installation or network publishing.
mod common;

use anyhow::{Context, Result, bail, ensure};
use common::{cargo_build, checkpoint, git};
use doma_programs::{EFI, check_firmware, same_boot_inputs};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    env, fs,
    path::{Path, PathBuf},
};

// The normal boot menu in v0.2.6's nix/programs.json, independently
// checked against its published NAR. The test variant can never match.
const BASE: &str = "50fdc24be677b4b912d1e937f5749aa724697a2f";
const INSTALLED: &str =
    "/nix/store/n8f741al6hw8brjlggdi6447ba5rlmxg-doma-boot-menu-0.2.6/doma-boot-menu.efi";
const SHA256: &str = "56ec5e6fd4842ff8964d2abd4a39e5c7770c81a9aa988406aa7a754769a2bef9";
const TARGET: &str = "x86_64-unknown-uefi";

fn check_result(data: &[u8], expected: &Path) -> Result<()> {
    let mut found = false;
    let mut done = false;
    for line in data.split(|b| *b == b'\n').filter(|s| !s.is_empty()) {
        let msg: Value = serde_json::from_slice(line)?;
        ensure!(!done, "messages after the end of the firmware build");
        match msg["reason"].as_str() {
            Some("compiler-artifact") if msg["target"]["kind"][0] == "bin" => {
                ensure!(
                    !found
                        && msg["target"]["name"] == "doma-boot-menu"
                        && msg["profile"]["test"] == false
                        && msg["profile"]["debug_assertions"] == false
                        && msg["features"] == json!([])
                        && msg["executable"].as_str().map(Path::new) == Some(expected),
                    "wrong firmware artifact"
                );
                found = true;
            }
            Some("build-finished") => {
                ensure!(msg["success"] == true, "unsuccessful firmware build");
                done = true;
            }
            _ => {}
        }
    }
    ensure!(found && done, "missing firmware result");
    Ok(())
}

// Both paths are on the selected build computer. Do not search its store,
// use a path in the checkout, or forward an arbitrary Cargo option.
fn store_root(path: &str) -> bool {
    let Some((hash, name)) = path
        .strip_prefix("/nix/store/")
        .and_then(|part| part.split_once('-'))
    else {
        return false;
    };
    hash.len() == 32
        && hash
            .bytes()
            .all(|b| b"0123456789abcdfghijklmnpqrsvwxyz".contains(&b))
        && !name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"+-._?=".contains(&b))
}

fn build(head: &str, target: &Path, tools: Option<(&str, &str)>) -> Result<PathBuf> {
    let mut args = vec![
        "build".into(),
        "--locked".into(),
        "--release".into(),
        format!("--target={TARGET}"),
        "-p".into(),
        "doma-boot-menu".into(),
        "--bin".into(),
        "doma-boot-menu".into(),
    ];
    if let Some((sysroot, linker)) = tools {
        ensure!(
            store_root(sysroot) && linker.strip_suffix("/bin/lld-link").is_some_and(store_root),
            "expected the server's UEFI sysroot and lld-link in the Nix store"
        );
        args.extend([
            "--config".into(),
            format!("target.{TARGET}.linker=\"{linker}\""),
            "--config".into(),
            format!("target.{TARGET}.rustflags=[\"--sysroot\",\"{sysroot}\"]"),
        ]);
    }
    args.push("--message-format=json-render-diagnostics".into());
    let messages = cargo_build(head, args, target, &[("CARGO_PROFILE_RELEASE_LTO", "off")])
        .context("the selected server needs the pinned compiler's x86_64-unknown-uefi libraries and linker")?;
    let file = target.join(TARGET).join("release").join(EFI);
    check_result(&messages, &file)?;
    Ok(file)
}

fn main() -> Result<()> {
    let args: Vec<_> = env::args().skip(1).collect();
    let (out, reuse, tools) = match args.as_slice() {
        [out] if !out.starts_with('-') => (out, Some(INSTALLED), None),
        [flag, path, out] if flag == "--from" => (out, Some(path.as_str()), None),
        [flag, out] if flag == "--build" => (out, None, None),
        [flag, sysroot, linker, out] if flag == "--build" => {
            (out, None, Some((sysroot.as_str(), linker.as_str())))
        }
        _ => bail!("usage: prepare-firmware [--from V0.2.6_EFI | --build [SYSROOT LLD_LINK]] OUT"),
    };
    let root = env::current_dir()?;
    ensure!(
        Path::new(git(&["rev-parse", "--show-toplevel"])?.trim()) == root,
        "run from the checkout root"
    );
    let out = root.join(out);
    let parent = out
        .parent()
        .context("missing output parent")?
        .canonicalize()?;
    ensure!(
        !parent.starts_with(&root) && !out.try_exists()?,
        "choose a new output folder outside the checkout"
    );
    let head = git(&["rev-parse", "HEAD"])?.trim().to_owned();
    let original = checkpoint(&head)?;
    let tmp = tempfile::tempdir_in(parent)?;
    let stage = tmp.path().join("firmware");
    fs::create_dir(&stage)?;
    let file = stage.join(EFI);
    let expected = if let Some(path) = reuse {
        ensure!(
            same_boot_inputs(BASE, &head)?,
            "boot menu inputs changed or history is missing. Use prepare-firmware --build"
        );
        fs::copy(path, &file).context("supply the v0.2.6 boot menu with --from or use --build")?;
        SHA256.to_owned()
    } else {
        let built = build(&head, &tmp.path().join("target"), tools)?;
        ensure!(
            built.symlink_metadata()?.is_file(),
            "missing firmware executable"
        );
        fs::copy(&built, &file)?;
        hex::encode(Sha256::digest(fs::read(&file)?))
    };
    let digest = check_firmware(&file, &expected)?;
    let stamp = json!({"source": head, "sha256": digest});
    fs::write(stage.join("firmware.json"), serde_json::to_vec(&stamp)?)?;
    ensure!(
        checkpoint(&head)? == original,
        "the checkout changed during preparation"
    );
    fs::rename(stage, &out)?;
    println!("Prepared {EFI} for {head} in {}", out.display());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_only_the_production_efi_from_this_job() {
        let mut artifact = json!({
            "reason": "compiler-artifact", "target": {"kind":["bin"], "name":"doma-boot-menu"},
            "features":[], "profile":{"test":false,"debug_assertions":false}, "executable":"/new/doma-boot-menu.efi"
        });
        let done = json!({"reason":"build-finished", "success":true});
        let check =
            |data: String| check_result(data.as_bytes(), Path::new("/new/doma-boot-menu.efi"));
        assert!(check(format!("{artifact}\n{done}")).is_ok());
        assert!(check(format!("{artifact}")).is_err());
        assert!(check(format!("{artifact}\n{done}").replace("/new/", "/old/")).is_err());
        artifact["features"] = json!(["trouble"]);
        assert!(check(format!("{artifact}\n{done}")).is_err());
    }
}
