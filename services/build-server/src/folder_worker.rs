//! A Folder request names outputs, never a command, an expression or a store.
//! Only the installed recipe sees the frozen workspace. The private store and
//! its roots live under the authenticated client's exclusive Folder lease.
//! Bubblewrap keeps Nix away from the session and daemon. Inside it Nix must
//! also sandbox each builder, including every build script and compiler plug-in.

use crate::folder::{Plan, Work, WorkerEvent, store_parts};
use anyhow::{Context, Result, ensure};
use doma_build_engine::{Cancellation, Span, run_folder_command};
use serde::Deserialize;
use std::collections::BTreeSet;
use std::env;
use std::fs::{self, File};
use std::io::Seek;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Instant;
use walkdir::WalkDir;

mod progress;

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

// Only the signed public cache and fixed-output downloads from the installed
// inputs have a network. A kernel that cannot isolate builders must refuse.
const CONFIG: &str = "experimental-features = nix-command
build-users-group =
sandbox = true
sandbox-fallback = false
require-drop-supplementary-groups = false
builders =
allow-import-from-derivation = false
substituters = https://cache.nixos.org/
require-sigs = true
fallback = false
connect-timeout = 5
stalled-download-timeout = 30
ssl-cert-file = /etc/ssl/certs/ca-bundle.crt
keep-outputs = true
keep-derivations = true
";

struct Installed {
    source: PathBuf,
    recipe: PathBuf,
    nix: PathBuf,
    bwrap: PathBuf,
}

impl Installed {
    fn get() -> Result<Self> {
        let path = |key| {
            env::var_os(key)
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
                .context(
                    "This build server needs an update before it can build Doma from a folder.",
                )
        };
        Ok(Self {
            source: path("DOMA_FOLDER_SOURCE")?,
            recipe: path("DOMA_FOLDER_RECIPE")?,
            nix: path("DOMA_FOLDER_NIX")?,
            bwrap: path("DOMA_FOLDER_BWRAP")?,
        })
    }
}

// Manifests can change download locations, paths read by the recipe and
// generated shell fragments. Never let a client supply any of those choices.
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
    Ok(())
}

#[derive(Deserialize)]
struct Package {
    path: String,
    plan: String,
}

fn requested<'a>(all: &'a [Package], outputs: &[String]) -> Result<Vec<&'a Package>> {
    let mut unique = BTreeSet::new();
    ensure!(
        !outputs.is_empty() && outputs.len() <= all.len(),
        "Invalid list of Doma programs."
    );
    outputs
        .iter()
        .map(|path| {
            ensure!(unique.insert(path), "A Doma program was requested twice.");
            all.iter()
                .find(|pkg| &pkg.path == path)
                .context("The build server uses a different Doma recipe. Update it and try again.")
        })
        .collect()
}

struct Job<'a> {
    installed: &'a Installed,
    private: &'a Path,
    stop: &'a Cancellation,
    emit: &'a mut dyn FnMut(WorkerEvent) -> Result<()>,
    work: Work,
}

impl<'a> Job<'a> {
    fn new(
        installed: &'a Installed,
        private: &'a Path,
        stop: &'a Cancellation,
        emit: &'a mut dyn FnMut(WorkerEvent) -> Result<()>,
    ) -> Result<Self> {
        crate::state::private(private)?;
        Ok(Self {
            installed,
            private,
            stop,
            emit,
            work: Work {
                reused: Vec::new(),
                cpu_ms: Some(0),
                peak_kib: 0,
                spans: Vec::new(),
            },
        })
    }

    fn sandbox(&self, network: bool) -> Command {
        let mut cmd = Command::new(&self.installed.bwrap);
        cmd.env_clear()
            .args([
                "--unshare-all",
                "--die-with-parent",
                "--new-session",
                "--clearenv",
                "--ro-bind",
                "/nix/store",
                "/nix/store",
                "--proc",
                "/proc",
                "--dev",
                "/dev",
                "--tmpfs",
                "/tmp",
                "--setenv",
                "HOME",
                "/tmp",
                "--setenv",
                "NIX_CONFIG",
                CONFIG,
            ])
            .arg("--bind")
            .arg(self.private)
            .arg("/private");
        if network {
            let cert = "/etc/ssl/certs/ca-bundle.crt";
            cmd.args([
                "--share-net",
                "--ro-bind",
                "/etc/resolv.conf",
                "/etc/resolv.conf",
                "--ro-bind",
                cert,
                cert,
                "--setenv",
                "NIX_SSL_CERT_FILE",
                cert,
                "--setenv",
                "SSL_CERT_FILE",
                cert,
            ]);
        }
        cmd
    }

    fn nix(&self, action: &str) -> Command {
        let mut cmd = Command::new(self.installed.nix.join("nix"));
        cmd.args([action, "--store", "local?root=/private"]);
        cmd
    }

    fn evaluate(&mut self, source: &Path, heic: bool) -> Result<Vec<Package>> {
        let mut sandbox = self.sandbox(false);
        sandbox.args(["--dir", "/project"]);
        for name in INPUTS {
            sandbox
                .arg("--ro-bind")
                .arg(source.join(name))
                .arg(Path::new("/project").join(name));
        }
        sandbox
            .arg("--ro-bind")
            .arg(self.installed.source.join("nix"))
            .arg("/project/nix")
            .arg("--ro-bind")
            .arg(&self.installed.recipe)
            .arg("/recipe.nix");
        let mut cmd = self.nix("eval");
        cmd.args(["--impure", "--json", "--expr"]).arg(if heic {
            "import /recipe.nix { heic = true; }"
        } else {
            "import /recipe.nix { heic = false; }"
        });
        let mut file = tempfile::tempfile()?;
        self.run("nix eval", sandbox, &cmd, file.try_clone()?)?;
        file.rewind()?;
        Ok(serde_json::from_reader(file)?)
    }

    fn run(
        &mut self,
        name: &str,
        mut sandbox: Command,
        command: &Command,
        stdout: impl Into<Stdio>,
    ) -> Result<()> {
        ensure!(!self.stop.cancelled(), "The Folder build was stopped.");
        let mut watch = progress::Watch::default();
        let start = Instant::now();
        let report =
            run_folder_command(&mut sandbox, command, stdout.into(), self.stop, |event| {
                watch.update(event, self.emit)
            })?;
        let elapsed_ms = start.elapsed().as_millis() as u64;
        ensure!(!self.stop.cancelled(), "The Folder build was stopped.");
        ensure!(
            report.status == 0,
            "The build server couldn't make the Doma programs. {}",
            watch.diagnostic()
        );
        self.work.cpu_ms = self
            .work
            .cpu_ms
            .filter(|_| !report.cpu_incomplete)
            .and_then(|cpu| cpu.checked_add(report.cpu_ms));
        self.work.peak_kib = self.work.peak_kib.max(report.peak_kib);
        self.work.spans.push((
            start,
            Span {
                kind: "Nix".into(),
                name: name.into(),
                elapsed_ms,
                cpu_ms: report.cpu_ms,
                peak_kib: report.peak_kib,
                status: report.status,
                ..Default::default()
            },
        ));
        if name == "nix build" {
            self.work.spans.extend(watch.spans);
        }
        Ok(())
    }

    // Keep a single generation of build inputs, including compiled libraries.
    // Even the paths used for roots come from the fixed recipe, never the peer.
    fn keep(&mut self, packages: &[Package]) -> Result<()> {
        let roots = self.private.join("nix/var/nix/gcroots/doma");
        fs::create_dir_all(&roots)?;
        let mut old = fs::read_dir(&roots)?
            .map(|entry| entry.map(|v| v.file_name()))
            .collect::<std::io::Result<BTreeSet<_>>>()?;
        for pkg in packages {
            let name = Path::new(&pkg.plan)
                .file_name()
                .context("Missing Doma build plan.")?;
            if !old.remove(name) {
                symlink(&pkg.plan, roots.join(name))?;
            }
        }
        for obsolete in old {
            fs::remove_file(roots.join(obsolete))?;
        }
        let mut cmd = self.nix("store");
        cmd.arg("gc");
        self.run("nix store gc", self.sandbox(false), &cmd, Stdio::null())
    }
}

pub(crate) fn build(
    source: &Path,
    cache: &Path,
    plan: &Plan,
    output: &Path,
    threads: usize,
    stop: &Cancellation,
    emit: &mut dyn FnMut(WorkerEvent) -> Result<()>,
) -> Result<Work> {
    ensure!(
        plan.system == format!("{}-linux", env::consts::ARCH),
        "The build server and this computer need different kinds of Doma programs."
    );
    let installed = Installed::get()?;
    emit(WorkerEvent::Stage("Checking the Doma source"))?;
    check_workspace(source, &installed.source)?;
    let private = cache.join("nix-v1");
    let mut job = Job::new(&installed, &private, stop, emit)?;
    let packages = job.evaluate(source, plan.heic)?;
    let wanted = requested(&packages, &plan.outputs)?;
    for pkg in &wanted {
        if private.join(pkg.path.trim_start_matches('/')).exists() {
            job.work.reused.push(pkg.path.clone());
        }
    }
    (job.emit)(WorkerEvent::Stage("Building Doma programs"))?;
    let mut cmd = job.nix("build");
    cmd.args([
        "--log-format",
        "internal-json",
        "--no-link",
        "--max-jobs",
        "1",
        "--cores",
    ])
    .arg(threads.max(1).to_string());
    cmd.args(wanted.iter().map(|pkg| format!("{}^out", pkg.plan)));
    job.run("nix build", job.sandbox(true), &cmd, Stdio::null())?;
    (job.emit)(WorkerEvent::Stage(
        "Preparing the Doma programs for transfer",
    ))?;
    let mut info = job.nix("path-info");
    info.args(["--json", "--json-format", "1"])
        .args(&plan.outputs);
    job.run(
        "nix path-info",
        job.sandbox(false),
        &info,
        File::create_new(output.join("paths.json"))?,
    )?;
    for pkg in wanted {
        let (hash, name) = store_parts(&pkg.path).context("Unexpected program name.")?;
        let mut dump = Command::new(installed.nix.join("nix-store"));
        dump.args(["--store", "local?root=/private", "--dump"])
            .arg(format!("/private/{}", pkg.path.trim_start_matches('/')));
        job.run(
            &format!("nix-store --dump {name}"),
            job.sandbox(false),
            &dump,
            File::create_new(output.join(format!("{hash}.nar")))?,
        )?;
    }
    job.keep(&packages)?;
    Ok(job.work)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn workspace(root: &Path) -> Result<()> {
        for name in &INPUTS[..4] {
            fs::write(root.join(name), name)?;
        }
        for top in [
            "apps/editor",
            "cli",
            "compositor",
            "crates/library",
            "services/helper",
        ] {
            fs::create_dir_all(root.join(top))?;
            fs::write(root.join(top).join("Cargo.toml"), top)?;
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
    fn only_exact_independently_evaluated_outputs_can_be_built() -> Result<()> {
        let packages = [
            Package {
                path: "/nix/store/first".into(),
                plan: "first.drv".into(),
            },
            Package {
                path: "/nix/store/second".into(),
                plan: "second.drv".into(),
            },
        ];
        assert_eq!(
            requested(&packages, &["/nix/store/second".into()])?[0].plan,
            "second.drv"
        );
        assert!(requested(&packages, &[]).is_err());
        assert!(requested(&packages, &["--expr".into()]).is_err());
        assert!(requested(&packages, &["/nix/store/other".into()]).is_err());
        assert!(
            requested(
                &packages,
                &["/nix/store/first".into(), "/nix/store/first".into()]
            )
            .is_err()
        );
        Ok(())
    }

    #[test]
    #[ignore = "needs the installed worker and a fresh Bubblewrap namespace"]
    fn silent_folder_command_reports_private_usage_until_cancelled() -> Result<()> {
        let name =
            "folder_worker::tests::silent_folder_command_reports_private_usage_until_cancelled";
        let exe = env::current_exe()?;
        if exe == Path::new("/probe") {
            loop {
                std::thread::park();
            }
        }
        let installed = Installed::get()?;
        let dir = tempfile::tempdir()?;
        let stop = Cancellation::default();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::scope(|scope| -> Result<()> {
            let cancel = stop.clone();
            let task = scope.spawn(move || -> Result<()> {
                let mut active = false;
                let mut emit = |event| {
                    if let WorkerEvent::Usage(sample) = event {
                        active = sample.is_some();
                        if let Some(sample) = sample
                            && sample.cpu_hundredths.is_some()
                            && sample.memory_bytes.is_some_and(|n| n > 0)
                        {
                            let _ = tx.send(());
                        }
                    }
                    Ok(())
                };
                let mut job = Job::new(&installed, dir.path(), &cancel, &mut emit)?;
                let mut sandbox = job.sandbox(false);
                sandbox.arg("--ro-bind").arg(exe).arg("/probe");
                let mut cmd = Command::new("/probe");
                cmd.args(["--ignored", "--exact", name]);
                let result = job.run("probe", sandbox, &cmd, Stdio::null());
                ensure!(
                    cancel.cancelled() && result.is_err(),
                    "Unexpected exit: {result:?}"
                );
                ensure!(!active, "The finished command kept its readings.");
                Ok(())
            });
            let sample = rx.recv_timeout(std::time::Duration::from_secs(10));
            stop.cancel();
            task.join().unwrap()?;
            sample.context("Missing live Folder usage")
        })
    }

    // Run with the installed worker environment and a plan from an independent
    // Folder evaluation. Exercise the real sandbox with the cheap identity file,
    // including garbage collection, reuse and NAR transport, without compiling.
    #[test]
    #[ignore = "needs a configured Folder builder and DOMA_TEST_FOLDER_PLAN"]
    fn installed_recipe_returns_the_same_nar_after_collection() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let installed = Installed::get()?;
        let files = crate::folder::snapshot(&installed.source)?;
        let state = crate::State::new(dir.path().join("state"), dir.path().join("cache"));
        let client = "a".repeat(64);
        let stop = Cancellation::default();
        let frozen = File::open(&installed.source)?;
        let view = crate::store::Store::acquire(&state, &client, &client, &frozen, || Ok(()))?;
        view.prepare_view(&files, Some(&frozen))?;
        let mut plan: Plan =
            serde_json::from_reader(File::open(env::var("DOMA_TEST_FOLDER_PLAN")?)?)?;
        // Every output has to match the full local source after the transport
        // filtered the workspace and reconstructed all the executable bits.
        let private = view.target.join("nix-v1");
        let mut ignore = |_| Ok(());
        let mut job = Job::new(&installed, &private, &stop, &mut ignore)?;
        let all = job.evaluate(&view.source, plan.heic)?;
        assert_eq!(
            plan.outputs,
            all.into_iter().map(|pkg| pkg.path).collect::<Vec<_>>()
        );
        plan.outputs
            .retain(|path| path.ends_with("-doma-folder-base"));
        assert_eq!(plan.outputs.len(), 1);
        let folder = plan.outputs[0].strip_prefix("/nix/store/").unwrap();
        let mut previous = None;
        for attempt in 0..2 {
            let output = tempfile::tempdir()?;
            let mut saw_progress = false;
            let work = build(
                &view.source,
                &view.target,
                &plan,
                output.path(),
                1,
                &stop,
                &mut |event| {
                    if let WorkerEvent::Progress { done, total } = event {
                        assert!(done < total);
                        saw_progress = true;
                    }
                    Ok(())
                },
            )?;
            assert!(saw_progress || attempt > 0, "No Nix package counts.");
            assert!(work.cpu_ms.is_some() && work.peak_kib > 0);
            assert_eq!(work.reused.len(), attempt);
            let commands = work
                .spans
                .iter()
                .map(|(_, span)| span)
                .filter(|s| s.kind == "Nix");
            assert_eq!(
                commands
                    .clone()
                    .map(|s| s.name.as_str())
                    .collect::<Vec<_>>(),
                [
                    "nix eval",
                    "nix build",
                    "nix path-info",
                    "nix-store --dump doma-folder-base",
                    "nix store gc"
                ]
            );
            assert_eq!(work.cpu_ms, Some(commands.map(|s| s.cpu_ms).sum()));
            assert_eq!(
                work.spans
                    .iter()
                    .any(|(_, s)| s.kind == "Build" && s.name == "doma-folder-base"),
                attempt == 0
            );
            let info: serde_json::Value =
                serde_json::from_reader(File::open(output.path().join("paths.json"))?)?;
            let nar = fs::read(output.path().join(format!("{}.nar", &folder[..32])))?;
            assert_eq!(info[&plan.outputs[0]]["narSize"], nar.len());
            assert_eq!(info[&plan.outputs[0]]["references"], serde_json::json!([]));
            if let Some(before) = previous {
                assert_eq!(nar, before);
            }
            previous = Some(nar);
        }
        Ok(())
    }
}
