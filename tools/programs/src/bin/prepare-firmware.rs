//! Prepare the boot menu for `prepare-programs --all`. Run from the same
//! clean checkout as the Linux build. No installation or network publishing.
mod common;

use anyhow::{Context, Result, bail, ensure};
use common::{cargo_build, checkpoint, git, output};
use doma_programs::{EFI, check_firmware, same_boot_inputs};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
};

// The normal boot menu in v0.2.6's nix/programs.json, independently
// checked against its published NAR. The test variant can never match.
const BASE: &str = "50fdc24be677b4b912d1e937f5749aa724697a2f";
const INSTALLED: &str =
    "/nix/store/n8f741al6hw8brjlggdi6447ba5rlmxg-doma-boot-menu-0.2.6/doma-boot-menu.efi";
const SHA256: &str = "56ec5e6fd4842ff8964d2abd4a39e5c7770c81a9aa988406aa7a754769a2bef9";
const TARGET: &str = "x86_64-unknown-uefi";
const SYSTEM: &str = "x86_64-linux";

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

#[derive(Debug, PartialEq)]
struct Tools {
    sysroot: String,
    linker: String,
}

#[derive(Debug, PartialEq)]
enum Menu {
    Copy(String),
    /// Without tools, Nix gets them.
    Build(Option<Tools>),
}

const USAGE: &str = "usage: prepare-firmware [--from V0.2.6_EFI | --build [SYSROOT LLD_LINK]] OUT";

fn arguments(args: &[&str]) -> Result<(Menu, PathBuf)> {
    let (menu, out) = match *args {
        [out] => (Menu::Copy(INSTALLED.into()), out),
        ["--from", path, out] => (Menu::Copy(path.into()), out),
        ["--build", out] => (Menu::Build(None), out),
        ["--build", sysroot, linker, out] => {
            let (sysroot, linker) = (sysroot.into(), linker.into());
            (Menu::Build(Some(Tools { sysroot, linker })), out)
        }
        _ => bail!(USAGE),
    };
    ensure!(!out.is_empty() && !out.starts_with('-'), USAGE);
    Ok((menu, out.into()))
}

/// Where the two links in `boot-menu-tools` (nix/boot-menu) lead.
fn linked(tools: &Path) -> Result<Tools> {
    let follow = |name: &str| -> Result<String> {
        let path = fs::read_link(tools.join(name))
            .with_context(|| format!("Nix made no {name} for the boot menu"))?;
        Ok(path.to_str().context("unexpected store path")?.into())
    };
    Ok(Tools {
        sysroot: follow("sysroot")?,
        linker: follow("linker")? + "/bin/lld-link",
    })
}

/// Whether the selected build server is this computer, so that it has the same
/// Nix store.
fn builds_here() -> Result<bool> {
    let status = output("doma-build-server", &["status"])?;
    here(&status).with_context(|| format!("select a Doma build server first:\n{status}"))
}

fn here(status: &str) -> Option<bool> {
    status.lines().find_map(|line| match line {
        "Builds use the local build server." => Some(true),
        _ => line.starts_with("Remote builds on ").then_some(false),
    })
}

/// The library and the linker that go with this checkout. Garbage collection
/// spares them for as long as `link` exists.
fn get_tools(link: &Path) -> Result<Tools> {
    ensure!(
        builds_here()?,
        "The selected build server is another computer, and its Nix store may lack the library and the linker for the boot menu. \
         In a checkout of this commit on that computer, run\n  \
         nix build --out-link ~/boot-menu-tools .#boot-menu-tools\n\
         and keep that link until the end. Then name here what these two print there:\n  \
         readlink ~/boot-menu-tools/sysroot\n  \
         echo \"$(readlink ~/boot-menu-tools/linker)/bin/lld-link\"\n\
         prepare-firmware --build SYSROOT LLD_LINK OUT"
    );
    let status = Command::new("tests/queue.sh")
        .args(["nix", "--extra-experimental-features", "nix-command flakes"])
        .args(["build", "--no-write-lock-file", "--out-link"])
        .arg(link)
        .arg(format!(".#packages.{SYSTEM}.boot-menu-tools"))
        .status()?;
    ensure!(
        status.success(),
        "Nix could not get the library and the linker for the boot menu. It says above why."
    );
    linked(link)
}

fn cargo_arguments(tools: &Tools) -> Result<Vec<String>> {
    let Tools { sysroot, linker } = tools;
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
    ensure!(
        store_root(sysroot) && linker.strip_suffix("/bin/lld-link").is_some_and(store_root),
        "expected the server's UEFI sysroot and lld-link in the Nix store"
    );
    args.extend([
        "--config".into(),
        format!("target.{TARGET}.linker=\"{linker}\""),
        "--config".into(),
        format!("target.{TARGET}.rustflags=[\"--sysroot\",\"{sysroot}\"]"),
        "--message-format=json-render-diagnostics".into(),
    ]);
    Ok(args)
}

fn build(head: &str, target: &Path, tools: &Tools) -> Result<PathBuf> {
    let args = cargo_arguments(tools)?;
    let messages = cargo_build(head, args, target, &[("CARGO_PROFILE_RELEASE_LTO", "off")])
        .with_context(|| {
            format!(
                "could not build the boot menu. The build server's compiler has to be the one of rust-toolchain.toml, \
                 and its store needs {} and {} for it",
                tools.sysroot, tools.linker
            )
        })?;
    let file = target.join(TARGET).join("release").join(EFI);
    check_result(&messages, &file)?;
    Ok(file)
}

fn main() -> Result<()> {
    let args: Vec<_> = env::args().skip(1).collect();
    let (menu, out) = arguments(&args.iter().map(String::as_str).collect::<Vec<_>>())?;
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
    let expected = match menu {
        Menu::Copy(path) => {
            ensure!(
                same_boot_inputs(BASE, &head)?,
                "boot menu inputs changed or history is missing. Use prepare-firmware --build"
            );
            fs::copy(path, &file)
                .context("supply the v0.2.6 boot menu with --from or use --build")?;
            SHA256.to_owned()
        }
        Menu::Build(tools) => {
            let tools = match tools {
                Some(tools) => tools,
                None => get_tools(&tmp.path().join("tools"))?,
            };
            let built = build(&head, &tmp.path().join("target"), &tools)?;
            ensure!(
                built.symlink_metadata()?.is_file(),
                "missing firmware executable"
            );
            fs::copy(&built, &file)?;
            hex::encode(Sha256::digest(fs::read(&file)?))
        }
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
    use std::os::unix::fs::symlink;

    const LIBRARY: &str =
        "/nix/store/00000000000000000000000000000000-rust-for-x86_64-unknown-uefi";
    const LLD: &str = "/nix/store/11111111111111111111111111111111-lld-1";

    #[test]
    fn a_build_takes_named_tools_or_has_nix_get_them() -> Result<()> {
        let linker = format!("{LLD}/bin/lld-link");
        let named = Tools {
            sysroot: LIBRARY.into(),
            linker: linker.clone(),
        };
        let out = PathBuf::from("out");
        assert_eq!(
            arguments(&["--build", "out"])?,
            (Menu::Build(None), out.clone())
        );
        assert_eq!(
            arguments(&["--build", LIBRARY, &linker, "out"])?,
            (Menu::Build(Some(named)), out.clone())
        );
        assert_eq!(
            arguments(&["--from", "old", "out"])?,
            (Menu::Copy("old".into()), out.clone())
        );
        assert_eq!(arguments(&["out"])?, (Menu::Copy(INSTALLED.into()), out));
        for wrong in [
            &[][..],
            &[""],
            &["--build"],
            &["--build", "--from"],
            &["--build", LIBRARY, "out"],
            &["--other", "out"],
        ] {
            assert!(arguments(wrong).is_err(), "{wrong:?}");
        }
        Ok(())
    }

    #[test]
    fn only_a_local_build_server_has_the_store_of_this_computer() {
        let on = "Build server is enabled.\n";
        assert_eq!(
            here(&format!(
                "{on}Builds use the local build server.\nPaired computers can send builds here.\n"
            )),
            Some(true)
        );
        assert_eq!(
            here(&format!("{on}Remote builds on studio (100.101.102.103).\n")),
            Some(false)
        );
        assert_eq!(
            here("Build server is off.\nCargo runs normally on this computer.\n"),
            None
        );
    }

    #[test]
    fn cargo_gets_the_store_paths_behind_the_links() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        assert!(linked(tmp.path()).is_err());
        symlink(LIBRARY, tmp.path().join("sysroot"))?;
        symlink(LLD, tmp.path().join("linker"))?;
        let tools = linked(tmp.path())?;
        let args = cargo_arguments(&tools)?;
        for config in [
            format!("target.{TARGET}.linker=\"{LLD}/bin/lld-link\""),
            format!("target.{TARGET}.rustflags=[\"--sysroot\",\"{LIBRARY}\"]"),
        ] {
            assert!(args.windows(2).any(|w| w == ["--config", &config]));
        }
        // Nothing beside the store, and nothing that TOML would read.
        for (sysroot, linker) in [
            ("/home/me/sysroot", tools.linker.as_str()),
            (LIBRARY, "/usr/bin/lld-link"),
            (LIBRARY, LLD),
            (&format!("{LIBRARY}\"]"), &tools.linker),
        ] {
            let (sysroot, linker) = (sysroot.into(), linker.into());
            assert!(cargo_arguments(&Tools { sysroot, linker }).is_err());
        }
        Ok(())
    }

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
