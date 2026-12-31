//! Guarded local assembly of a Folder system. Cargo's outputs are already
//! checked, staged and included in the flake before the evaluation begins.

use super::{Nix, Order, Plan, Progress, out_of};
use crate::error::{Error, Result};
use crate::folder::{EFI, PROGRAMS};
use crate::places::Places;
use std::collections::BTreeSet;
use std::ffi::OsString;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

fn retry(why: impl std::fmt::Display) -> Error {
    Error::build(format!(
        "Doma couldn't install the build server's programs. The running system is unchanged. Try again.\n\n{why}"
    ))
}

fn invalid() -> Error {
    retry("The build doesn't match the Doma folder or is incomplete.")
}

fn name(path: &Path) -> Result<&str> {
    path.file_name()
        .and_then(|s| s.to_str())
        .ok_or_else(invalid)
}

fn package(path: &Path) -> Result<&str> {
    name(path)?.get(33..).ok_or_else(invalid)
}

fn exact(places: &Places, path: &Path) -> Result<()> {
    // Reject redundant separators, trailing slashes and '.' before writing the hook.
    if places.in_store(path)?.as_os_str() != path.as_os_str() {
        return Err(invalid());
    }
    Ok(())
}

/// Only the small derivations that put together this machine's system. Any
/// other missing dependency needs a signed substitute or a new server recipe.
fn assembly(drv: &Path) -> Result<bool> {
    let part = package(drv)?.strip_suffix(".drv").ok_or_else(invalid)?;
    if let Some(program) = part.strip_prefix("doma-assemble-") {
        // In addition to each file, some Cargo packages group several binaries.
        return Ok(PROGRAMS.contains(&program)
            || matches!(
                program,
                EFI | "doma-build-server-package"
                    | "doma-key-helpers-package"
                    | "doma-keys-1password-package"
                    | "doma-keys-app-package"
                    | "doma-keys-commands-package"
                    | "doma-keys-service-package"
                    | "doma-lock-package"
                    | "doma-project-package"
                    | "doma-room-package"
                    | "doma-vm-app-package"
            ));
    }
    Ok(matches!(
        part,
        "activate"
            | concat!("doma-", env!("CARGO_PKG_VERSION"))
            | "doma-share"
            | "doma-sounds"
            | "doma-dress"
            | "doma-splash"
            // Switching from release archives to local programs changes the
            // paths of the fonts, pointer theme and boot artwork throughout
            // the system, even when their bytes are identical.
            | "X11-fonts"
            | "fc-00-nixos-cache.conf"
            | "fc-cache"
            | "font-dirs"
            | "fontconfig-conf"
            | "fontconfig-etc"
            | "fonts.conf"
            // Steam's two filesystem layouts include Doma's fonts. Only
            // regenerate their links and launcher scripts. Recheck these
            // six names when updating the nixpkgs pin.
            | "steam-1.0.0.87-fhsenv-rootfs"
            | "steam-1.0.0.87-bwrap"
            | "steam-1.0.0.87"
            | "steam-run-1.0.0.87-fhsenv-rootfs"
            | "steam-run-1.0.0.87-bwrap"
            | "steam-run-1.0.0.87"
            | "plymouth-initrd-plugins"
            | "plymouth-initrd-themes"
            | "plymouth-themes"
            | "vm-fonts.conf"
            | "vm-inside"
            | "doma-vm-guest"
            // With newer packages, extract the signed kernel, copy its
            // modules and regenerate the scripts that refer to these tools.
            // The EFI compiler derivation has a version and stays blocked.
            | "vm-kernel"
            | "vm-modules"
            | "doma-boot-menu"
            | "doma-greeter-ready"
            | "doma-on-time.conf"
            | "doma-radio-rules"
            | "doma-root-reset"
            | "doma-whole-store"
            | "doma-catalog.bin"
            | "doma-app-pictures"
            | "boot.json"
            | "closure-info"
            | "dbus-1"
            | "etc"
            | "greetd.toml"
            | "doma-app-set"
            | "doma-apps"
            | "doma-bus-directories"
            | "doma-splash-words"
            | "doma-units"
            | "doma-before-switch"
            | "doma-seen"
            | "doma-room-tools"
            | "doma-rooms"
            | "install-boot-loader"
            | "install-systemd-boot.sh"
            | "system-generators"
            | "system-path"
            | "system-shutdown"
            | "system-units"
            | "user-generators"
            | "user-units"
            | "menu.conf"
            | "vconsole.conf"
            | "doma-apps.conf"
            | "dry-activate"
            | "hosts"
            | "hwdb.bin"
            | "initrd-crypttab"
            | "initrd-hostname"
            | "pam.d"
            | "persistence-run-create-directories"
            | "set-environment"
            | "string-hosts"
            | "system.json"
            | "tmpfiles.d"
            | "users-groups.json"
    ) || [
        "etc-",
        "X-Reload-Triggers-",
        "X-Restart-Triggers-",
        "inputDerivation-",
        "unit-",
        "initrd-linux-",
        "nixos-system-",
    ]
    .iter()
    .any(|prefix| part.starts_with(prefix)))
}

/// Nix can still build preferLocalBuild derivations with max-jobs=0.
/// Run this one store client directly, with no other builders, so its own
/// pre-build hook decides on every local build, including after a cache miss.
fn guard(places: &Places, hook: &Path, plans: &BTreeSet<PathBuf>) -> Result<()> {
    let mut script = String::from("#!/bin/sh\n");
    for plan in plans {
        exact(places, plan)?;
        if !assembly(plan)? {
            return Err(retry(format!(
                "A finished package is missing for {}.",
                package(plan)?
            )));
        }
        // The only path variable here is a checked store basename.
        script.push_str(&format!(
            "[ \"$1\" != '/nix/store/{}' ] || exit 0\n",
            name(plan)?
        ));
    }
    script.push_str("echo \"Unexpected local build: $1\" >&2\nexit 1\n");
    crate::files::write_new(hook, script.as_bytes())?;
    std::fs::set_permissions(hook, std::fs::Permissions::from_mode(0o700))
        .map_err(|error| Error::io(hook, error))
}

fn options(hook: &Path, caches: &str) -> Vec<OsString> {
    let mut args: Vec<_> = [
        "--store",
        "local",
        "--option",
        "builders",
        "",
        "--option",
        "fallback",
        "false",
        "--option",
        "require-sigs",
        "true",
        "--option",
        "sandbox",
        "true",
        "--option",
        "build-users-group",
        "nixbld",
        "--option",
        "substituters",
        caches,
        "--option",
        "pre-build-hook",
    ]
    .map(OsString::from)
    .into();
    args.push(hook.into());
    args
}

/// Even a dependency whose name resembles a system unit needs a finished
/// package. Only the exact recipe for the folder of links may run here.
fn guard_apps(places: &Places, hook: &Path, set: &Path) -> Result<()> {
    if package(set)? != "doma-apps.drv" {
        return Err(invalid());
    }
    guard(places, hook, &BTreeSet::from([set.to_owned()]))
}

impl Nix {
    /// Pin every app until the system itself keeps the set. An app that
    /// happens to have a system recipe's name still needs a signed download.
    async fn assemble_apps(
        &self,
        set: &Path,
        cache: &Path,
        caches: &str,
        progress: impl FnMut(Progress),
    ) -> Result<PathBuf> {
        let hook = cache.join("assemble-apps");
        guard_apps(&self.places, &hook, set)?;
        let link = cache.join("apps");
        let order = |options| Order {
            targets: vec![out_of(set)],
            options,
            keep_at: Some(&link),
            ..Order::default()
        };
        // Stop before fetching a compiler and its inputs. The hook also
        // covers a cache that loses a package after this check.
        let mut check = options(&hook, caches);
        check.push("--dry-run".into());
        let (done, watch) = self.make(order(check), |_| {}).await?;
        if !done.success {
            return Err(retry(watch.what_went_wrong(&done)));
        }
        if let Some(drv) = watch.builds.iter().find(|drv| *drv != set) {
            return Err(Error::build(format!(
                "A finished package is missing for your apps. The running system is unchanged. Try again.\n\n{}",
                package(drv)?
            )));
        }
        let (done, watch) = self.make(order(options(&hook, caches)), progress).await?;
        if !done.success {
            return Err(Error::build(format!(
                "Doma couldn't put your apps together from finished packages. The running system is unchanged. Try again.\n\n{}",
                watch.what_went_wrong(&done)
            )));
        }
        self.built(&done.answer)
    }

    pub(crate) async fn build_folder(
        &self,
        plan: &Plan,
        cache: &Path,
        link: &Path,
        mut progress: impl FnMut(Progress),
    ) -> Result<PathBuf> {
        if !plan
            .artifacts
            .as_ref()
            .is_some_and(|files| files.is_empty())
            || plan.listed.is_some()
        {
            return Err(invalid());
        }
        crate::files::new_folder(cache)?;
        let caches = self.signed_caches().await?;
        let set = plan.set().ok_or_else(invalid)?;
        let apps = self
            .assemble_apps(&set.path, cache, &caches, &mut progress)
            .await?;
        let hook = cache.join("assemble");
        let mut order = Order {
            targets: vec![out_of(&plan.path)],
            options: options(&hook, &caches),
            keep_at: Some(link),
            ..Order::default()
        };
        order.options.push("--dry-run".into());
        let (done, watch) = self.make(order, |_| {}).await?;
        if !done.success {
            return Err(retry(watch.what_went_wrong(&done)));
        }
        guard(&self.places, &hook, &watch.builds)?;
        let order = Order {
            targets: vec![out_of(&plan.path)],
            options: options(&hook, &caches),
            keep_at: Some(link),
            ..Order::default()
        };
        let (done, watch) = self.make(order, &mut progress).await?;
        if !done.success {
            return Err(retry(watch.what_went_wrong(&done)));
        }
        let system = self.built(&done.answer)?;
        if std::fs::read_link(system.join("doma/apps")).as_ref().ok() != Some(&apps) {
            let _ = std::fs::remove_file(link);
            return Err(invalid());
        }
        Ok(system)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_folder_can_refresh_theme_users_but_not_build_their_tools() {
        let allowed = |name: &str| {
            let drv = format!("/nix/store/{:032}-{name}.drv", 1);
            assembly(Path::new(&drv)).unwrap()
        };
        for name in [
            "X11-fonts",
            "fc-00-nixos-cache.conf",
            "fc-cache",
            "font-dirs",
            "fontconfig-conf",
            "fontconfig-etc",
            "fonts.conf",
            "plymouth-initrd-plugins",
            "plymouth-initrd-themes",
            "plymouth-themes",
            "vm-fonts.conf",
            "vm-inside",
            "doma-vm-guest",
            "vm-kernel",
            "vm-modules",
            "doma-boot-menu",
            "doma-greeter-ready",
            "doma-on-time.conf",
            "doma-radio-rules",
            "doma-root-reset",
            "doma-whole-store",
            // The rules of polkit name the guard by its path in the store.
            "X-Reload-Triggers-polkit",
        ] {
            assert!(allowed(name), "{name}");
        }
        for name in [
            "fontconfig",
            "fc-cache-2",
            "plymouth",
            "vm-builder",
            "doma-vm",
            "doma-boot-menu-0.2.6",
            "linux",
            "kmod",
        ] {
            assert!(!allowed(name), "{name}");
        }
    }

    #[test]
    fn folder_steam_can_relink_its_wrappers_but_never_build_their_inputs() {
        let tmp = tempfile::tempdir().unwrap();
        let hook = tmp.path().join("assemble");
        let places = Places::default();
        let drv = |part: &str| PathBuf::from(format!("/nix/store/{:032}-{part}.drv", 1));
        let wrappers = ["steam", "steam-run"]
            .into_iter()
            .flat_map(|program| {
                ["-fhsenv-rootfs", "-bwrap", ""]
                    .map(|suffix| drv(&format!("{program}-1.0.0.87{suffix}")))
            })
            .collect::<BTreeSet<_>>();
        for extra in [
            "steam-unwrapped-1.0.0.87",
            "steam-1.0.0.87-init",
            "steam-run-1.0.0.87-fhsenv-profile",
            "steam-1.0.0.88-fhsenv-rootfs",
            "steam-run-1.0.0.87-bwrap-tools",
            "bubblewrap-0.13.1",
            "fhs-rootfs-bulder",
            "rustc",
        ] {
            let mut plans = wrappers.clone();
            plans.insert(drv(extra));
            assert!(guard(&places, &hook, &plans).is_err(), "{extra}");
            assert!(!hook.exists());
        }
        guard(&places, &hook, &wrappers).unwrap();
    }

    #[test]
    fn only_installed_cargo_recipe_names_can_be_assembled() {
        let plan = |part: &str| PathBuf::from(format!("/nix/store/{:032}-{part}.drv", 1));
        for &program in PROGRAMS.iter().chain([&EFI]) {
            assert!(assembly(&plan(&format!("doma-assemble-{program}"))).unwrap());
        }
        for part in [
            "doma-assemble-doma-room-package",
            "doma-sounds",
            "doma-app-pictures",
            "doma-share",
            "doma-dress",
            "doma-splash",
            "doma-catalog.bin",
            concat!("doma-", env!("CARGO_PKG_VERSION")),
        ] {
            assert!(assembly(&plan(part)).unwrap(), "{part}");
        }
        for part in [
            "doma-assemble-cargo",
            "doma-assemble-doma-unknown",
            "doma-release-doma",
            "rustc",
            "cargo",
            "doma-release",
        ] {
            assert!(!assembly(&plan(part)).unwrap(), "{part}");
        }
    }

    /// `released` in `nix/package.nix` links the programs of such a package into one folder. Without its name here, no Folder can be installed.
    #[test]
    fn every_package_with_several_programs_can_be_assembled() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let folders = ["apps", "crates", "services"]
            .into_iter()
            .flat_map(|part| std::fs::read_dir(root.join(part)).unwrap())
            .map(|entry| entry.unwrap().path())
            .chain([root.join("cli"), root.join("compositor")]);
        let mut seen = 0;
        for folder in folders {
            let text = std::fs::read_to_string(folder.join("Cargo.toml")).unwrap();
            let mut parts = text.split("[[bin]]").map(|part| {
                let line = part.lines().find_map(|line| line.strip_prefix("name = "));
                line.unwrap().trim_matches('"').to_owned()
            });
            let package = parts.next().unwrap();
            let mut programs: BTreeSet<_> = parts.collect();
            if programs.is_empty() && folder.join("src/main.rs").exists() {
                programs.insert(package.clone());
            }
            for file in std::fs::read_dir(folder.join("src/bin"))
                .into_iter()
                .flatten()
            {
                let file = file.unwrap().path();
                programs.insert(file.file_stem().unwrap().to_str().unwrap().to_owned());
            }
            programs.retain(|name| PROGRAMS.contains(&name.as_str()));
            if programs.len() > 1 {
                let plan = format!("/nix/store/{:032}-doma-assemble-{package}-package.drv", 1);
                assert!(
                    assembly(Path::new(&plan)).unwrap(),
                    "{package}: {programs:?}"
                );
                seen += 1;
            }
        }
        assert!(seen > 0);
    }

    #[test]
    fn only_the_exact_folder_app_set_can_build_after_a_cache_miss() {
        let tmp = tempfile::tempdir().unwrap();
        let script = tmp.path().join("hook");
        let places = Places::default();
        let drv = |id: usize, part: &str| PathBuf::from(format!("/nix/store/{id:032}-{part}.drv"));
        let set = drv(1, "doma-apps");
        assert!(guard_apps(&places, &script, &drv(1, "etc")).is_err());
        guard_apps(&places, &script, &set).unwrap();
        for path in [
            set.clone(),
            drv(2, "doma-apps"),
            drv(3, "unit-tool"),
            drv(4, "hello"),
        ] {
            let done = std::process::Command::new("/bin/sh")
                .arg(&script)
                .arg(&path)
                .output()
                .unwrap();
            assert_eq!(done.status.success(), path == set, "{path:?}");
        }
    }

    #[tokio::test]
    async fn folder_apps_can_use_signed_downloads_but_never_retry_with_fallback() {
        use std::fs;
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let places = crate::places::tests::inside(root);
        fs::create_dir(&places.nix).unwrap();
        fs::create_dir(&places.store).unwrap();
        let fake = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/common/bin/nix");
        fs::copy(fake, places.nix.join("nix")).unwrap();
        let plan = places
            .store
            .join("00000000000000000000000000000001-doma-apps.drv");
        fs::write(&plan, r#"{"apps":["hello"]}"#).unwrap();
        let dry_run = root.join("app-plan");
        fs::write(&dry_run, "").unwrap();
        let nix = Nix::new(places);
        let caches = nix.other_caches(false).await.unwrap();
        let cache = root.join("first");
        fs::create_dir(&cache).unwrap();
        let set = nix
            .assemble_apps(&plan, &cache, &caches, |_| {})
            .await
            .unwrap();
        assert_eq!(fs::read_link(cache.join("apps")).unwrap(), set);
        fs::write(root.join("github-is-down"), "").unwrap();
        let cache = root.join("second");
        fs::create_dir(&cache).unwrap();
        let error = nix
            .assemble_apps(&plan, &cache, &caches, |_| {})
            .await
            .unwrap_err();
        assert!(error.text.contains("finished packages"));
        fs::write(&dry_run, r#"@nix {"action":"msg","level":3,"msg":"  /nix/store/00000000000000000000000000000002-hello.drv"}"#).unwrap();
        let cache = root.join("third");
        fs::create_dir(&cache).unwrap();
        let error = nix
            .assemble_apps(&plan, &cache, &caches, |_| {})
            .await
            .unwrap_err();
        assert!(error.text.contains("hello.drv"));
        let builds = fs::read_to_string(root.join("builds")).unwrap();
        assert_eq!(builds.lines().count(), 5, "{builds}");
        assert!(builds.lines().last().unwrap().contains("--dry-run"));
        for call in builds.lines() {
            assert!(call.contains("--store local"));
            assert!(
                call.contains(
                    "--option substituters https://cache.nixos.org/ https://cache.example"
                )
            );
            assert!(call.contains("--option require-sigs true"));
            assert!(call.contains("--option pre-build-hook "));
            assert!(call.contains("--option fallback false"));
            assert!(!call.contains("--fallback") && !call.contains("trusted="));
        }
    }

    #[test]
    fn assembly_cannot_start_an_unplanned_build_even_when_nix_prefers_local() {
        let tmp = tempfile::tempdir().unwrap();
        let script = tmp.path().join("hook");
        let places = Places::default();
        let drv = |part: &str| {
            PathBuf::from(format!(
                "/nix/store/22frcg7gw20ixnxq1aa8mp41swhn8vyb-{part}.drv"
            ))
        };
        for bad in [
            "doma-1",
            "doma-explorer-1",
            "doma-release-toolkit",
            "openssl",
            "cargo",
        ] {
            assert!(guard(&places, &script, &BTreeSet::from([drv(bad)])).is_err());
        }
        guard(&places, &script, &BTreeSet::from([drv("etc")])).unwrap();
        for (part, allowed) in [("etc", true), ("system-path", false), ("doma-1", false)] {
            let done = std::process::Command::new("/bin/sh")
                .arg(&script)
                .arg(drv(part))
                .output()
                .unwrap();
            assert_eq!(done.status.success(), allowed);
        }
        let args = options(&script, "https://cache.nixos.org");
        for pair in [
            ["--store", "local"],
            ["builders", ""],
            ["fallback", "false"],
            ["require-sigs", "true"],
        ] {
            assert!(args.windows(2).any(|a| a[0] == pair[0] && a[1] == pair[1]));
        }
    }
}
