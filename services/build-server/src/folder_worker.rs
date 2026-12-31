//! One installed Cargo recipe for the authenticated client's frozen workspace.
//! The ordinary build engine owns admission, isolation, tool selection,
//! dependency downloads, incremental compilation, cancellation and accounting.

use crate::{
    Service, files,
    folder::{Plan, recipe},
    store::Store,
};
use anyhow::{Context, Result, ensure};
use doma_build_engine::{Cancellation, Event, Job, Outcome};
use std::collections::BTreeSet;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use walkdir::WalkDir;

const INPUTS: [&str; 9] = [
    "Cargo.toml",
    "Cargo.lock",
    "rust-toolchain.toml",
    "flake.lock",
    "apps",
    "cli",
    "compositor",
    "crates",
    "services",
];

// The running release supplies the firmware application. Changing what it
// draws or links requires a matching firmware build, even if it also changes
// a Linux program. Check additions and deletions as well as modified files.
fn firmware_inputs(source: &Path) -> Result<BTreeSet<PathBuf>> {
    let mut pinned = BTreeSet::new();
    for dir in ["crates/boot-menu", "crates/splash"] {
        for file in WalkDir::new(source.join(dir)).follow_root_links(false) {
            let file = file?;
            if file.file_type().is_file() && file.path().extension().is_some_and(|ext| ext == "rs")
            {
                pinned.insert(file.path().strip_prefix(source)?.into());
            }
        }
    }
    for part in [
        "look.toml",
        "icons/64/doma.svg",
        "fonts/tahoma.ttf",
        "fonts/tahomabd.ttf",
    ] {
        pinned.insert(Path::new("crates/look/assets").join(part));
    }
    Ok(pinned)
}

// Manifests can change download locations and dependencies. Only the installed
// workspace selects these, even before entering the compiler sandbox.
fn check_workspace(source: &Path, installed: &Path) -> Result<()> {
    let mut pinned: BTreeSet<PathBuf> = INPUTS[..4].iter().map(PathBuf::from).collect();
    for parent in ["apps", "crates", "services"] {
        for item in fs::read_dir(installed.join(parent))? {
            let item = item?;
            if item.file_type()?.is_dir() {
                pinned.insert(Path::new(parent).join(item.file_name()).join("Cargo.toml"));
            }
        }
    }
    pinned.extend(["cli/Cargo.toml".into(), "compositor/Cargo.toml".into()]);

    for item in INPUTS
        .into_iter()
        .flat_map(|name| WalkDir::new(source.join(name)).follow_root_links(false))
    {
        let item = item?;
        let file = item.path().strip_prefix(source)?;
        let kind = item.file_type();
        ensure!(
            (kind.is_file() || kind.is_dir()) && item.file_name() != ".cargo",
            "The Doma source contains a link, a special file or custom Cargo settings."
        );
        if pinned.remove(file) {
            let expected = installed.join(file);
            ensure!(
                kind.is_file()
                    && item.metadata()?.len() == expected.metadata()?.len()
                    && fs::read(item.path())? == fs::read(&expected)?,
                "The build server uses different Doma dependencies or manifests ({}). Update it and try again.",
                file.display()
            );
        } else {
            ensure!(
                item.file_name() != "Cargo.toml",
                "The build server doesn't know this Doma package."
            );
        }
        // Cargo also discovers binaries by file name. These names are used
        // as arguments in the installed recipe.
        if file.parent().is_some_and(|p| p.ends_with("src/bin")) {
            ensure!(
                item.file_name()
                    .as_encoded_bytes()
                    .iter()
                    .all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(b)),
                "A Doma program has an unsupported file name."
            );
        }
    }
    ensure!(
        pinned.is_empty(),
        "The build server and this folder have different Doma packages."
    );
    let firmware = firmware_inputs(installed)?;
    ensure!(
        firmware == firmware_inputs(source)?
            && firmware.iter().all(|part| {
                fs::read(installed.join(part))
                    .is_ok_and(|bytes| fs::read(source.join(part)).is_ok_and(|data| bytes == data))
            }),
        "The boot menu or its pictures changed. Install a release with the matching boot menu first."
    );
    Ok(())
}

// Match the launcher's project identity for Doma's canonical Git origin.
// A compiler choice can follow a checkout. Device and network permissions
// must never follow it, and this job must not replace the owner's source path.
fn job(service: &Service, store: &Store, peer: &str) -> Result<Job> {
    let key = files::digest(b"workspace/github.com/darkcodi/doma-os\0".as_slice())?;
    let key = if peer == "local" {
        key
    } else {
        files::digest(format!("remote/{peer}/{key}").as_bytes())?
    };
    let mut settings = service.state.tool_settings()?;
    let mut job = Job {
        workspace: store.source.clone(),
        target: store.target.clone(),
        project_key: files::digest(format!("folder/v3/{peer}").as_bytes())?,
        args: recipe::arguments(false),
        env: recipe::PROFILE
            .iter()
            .map(|&(key, value)| (key.into(), value.into()))
            .collect(),
        interactive: true,
        ..Default::default()
    };
    job.tools.defaults = settings.defaults;
    job.tools.project = settings.projects.remove(&key).unwrap_or_default();
    Ok(job)
}

pub(crate) fn build(
    service: &Service,
    store: &Store,
    peer: &str,
    plan: &Plan,
    stop: &Cancellation,
    emit: &mut dyn FnMut(Event) -> Result<()>,
) -> Result<Outcome> {
    ensure!(
        plan.system == format!("{}-linux", env::consts::ARCH),
        "The build server and this computer need different kinds of Doma programs."
    );
    let installed = env::var_os("DOMA_FOLDER_SOURCE")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .context("This build server needs an update before it can build Doma from a folder.")?;
    emit(Event::Stage("Checking the Doma source".into()))?;
    check_workspace(&store.source, &installed)?;
    let job = job(service, store, peer)?;
    service.engine.run(&job, stop, emit)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    fn workspace(root: &Path) -> Result<()> {
        for name in &INPUTS[..4] {
            fs::write(root.join(name), name)?;
        }
        for top in [
            "apps/editor",
            "cli",
            "compositor",
            "crates/library",
            "crates/splash",
            "crates/boot-menu",
            "crates/look",
            "services/helper",
        ] {
            fs::create_dir_all(root.join(top))?;
            fs::write(root.join(top).join("Cargo.toml"), top)?;
        }
        for part in firmware_inputs(root)? {
            let file = root.join(part);
            fs::create_dir_all(file.parent().unwrap())?;
            fs::write(file, "asset")?;
        }
        Ok(())
    }

    #[test]
    fn accepts_source_edits_but_only_the_installed_inputs_and_safe_names() -> Result<()> {
        let trusted = tempfile::tempdir()?;
        let frozen = tempfile::tempdir()?;
        let source = frozen.path();
        workspace(trusted.path())?;
        workspace(source)?;
        let bin = source.join("apps/editor/src/bin");
        fs::create_dir_all(&bin)?;
        fs::write(bin.join("write.rs"), b"an uncommitted edit")?;
        let check = || check_workspace(source, trusted.path());
        check()?;
        for name in [
            "flake.lock",
            "Cargo.lock",
            "apps/editor/Cargo.toml",
            "crates/look/assets/look.toml",
            "rust-toolchain.toml",
        ] {
            let path = source.join(name);
            let original = fs::read(&path)?;
            fs::write(&path, vec![0; original.len()])?;
            assert!(check().is_err());
            fs::write(path, original)?;
        }
        for name in [
            "apps/editor/src/bin/x$().rs",
            "crates/splash/src/new.rs",
            "cli/src/Cargo.toml",
            "crates/.cargo/config.toml",
        ] {
            let path = source.join(name);
            fs::create_dir_all(path.parent().unwrap())?;
            fs::write(&path, [])?;
            assert!(check().is_err());
            fs::remove_file(path)?;
        }
        fs::remove_dir(source.join("crates/.cargo"))?;
        symlink("/etc/passwd", bin.join("link.rs"))?;
        assert!(check().is_err());
        fs::remove_file(bin.join("link.rs"))?;
        check()?;
        fs::remove_dir_all(source.join("apps/editor"))?;
        assert!(check().is_err());
        Ok(())
    }

    #[test]
    fn folder_cargo_avoids_simd_traps_and_keeps_the_other_project_compilers() -> Result<()> {
        use crate::{Backend, Linker, State, ToolChoice};
        let root = tempfile::tempdir()?;
        let service = Service::new(
            State::new(root.path().join("state"), root.path().join("cache")),
            Default::default(),
        )?;
        let key = files::digest(b"workspace/github.com/darkcodi/doma-os\0".as_slice())?;
        let mut tools = service.state.tool_settings()?;
        tools.projects.insert(
            key,
            ToolChoice {
                backend: Some(Backend::CraneliftWorkspace),
                linker: Some(Linker::Mold),
                packages: [("doma-lock".into(), Backend::Llvm)].into(),
            },
        );
        service.state.persist_tools(&tools)?;
        let id = "a".repeat(64);
        let socket = fs::File::open(root.path())?;
        let store = Store::acquire(&service.state, &id, &id, &socket, || Ok(()))?;
        let local = job(&service, &store, "local")?;
        assert_eq!(
            local.tools.project.backend,
            Some(Backend::CraneliftWorkspace)
        );
        assert_eq!(local.tools.project.linker, Some(Linker::Mold));
        assert_eq!(local.tools.project.packages["doma-lock"], Backend::Llvm);
        assert_eq!(local.permissions, Default::default());
        assert_eq!(local.args, recipe::arguments(false));
        let compilers = &local.args[..local.args.iter().position(|arg| arg == "build").unwrap()];
        for name in [
            "doma-archives",
            "hpke",
            "sha3",
            "x-wing",
            "filtra_kernels",
            "zip",
        ] {
            assert!(compilers.contains(&format!("--doma-package-backend={name}=llvm")));
        }
        assert!(
            compilers
                .iter()
                .all(|arg| arg.starts_with("--doma-package-backend="))
        );
        assert!(local.args.contains(&"--locked".into()));
        assert!(
            !local
                .args
                .iter()
                .any(|a| a.contains("release") || a.contains("doma-try"))
        );
        assert_eq!(local.env["CARGO_PROFILE_DEV_LTO"], "off");
        assert_eq!(local.env["CARGO_PROFILE_DEV_DEBUG_ASSERTIONS"], "false");
        assert_eq!(local.env["CARGO_PROFILE_DEV_PANIC"], "abort");
        let remote = job(&service, &store, "another-computer")?;
        assert_eq!(remote.args, local.args);
        assert_eq!(remote.tools.project, ToolChoice::default());
        assert_ne!(remote.project_key, local.project_key);
        Ok(())
    }
}
