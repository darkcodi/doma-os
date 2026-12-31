//! A new mount, process, user and network namespace for each command. Cargo may
//! write a lock file or a test may edit the source, but it only changes a private
//! overlay. A separate, trusted fetch sees the network and never runs project code.

use crate::request::Request;
use crate::tools::{Tools, find};
use crate::{
    Cancellation, Config, Event, Job, Linker, Report, Span, cache, output::Output, process,
    seed::Seed, selection::Selection,
};
use anyhow::{Context, Result};
use std::env;
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use tempfile::TempDir;

const VARIABLES: &[&str] = &[
    "AR",
    "BINDGEN_EXTRA_CLANG_ARGS",
    "CC",
    "CFLAGS",
    "CMAKE_PREFIX_PATH",
    "CPATH",
    "CXX",
    "CXXFLAGS",
    "C_INCLUDE_PATH",
    "FONTCONFIG_FILE",
    "LD",
    "LDFLAGS",
    "LD_LIBRARY_PATH",
    "LIBCLANG_PATH",
    "LIBGL_DRIVERS_PATH",
    "LIBRARY_PATH",
    "LOCALE_ARCHIVE",
    "NIX_SSL_CERT_FILE",
    "RUST_SRC_PATH",
    "SSL_CERT_FILE",
    "XKB_CONFIG_ROOT",
    "__EGL_VENDOR_LIBRARY_DIRS",
];
const PREFIXES: &[&str] = &[
    "NIX_CFLAGS",
    "NIX_LDFLAGS",
    "NIX_CC",
    "NIX_BINTOOLS",
    "NIX_PKG_CONFIG",
    "PKG_CONFIG",
];

pub(crate) struct Sandbox<'a> {
    pub scratch: TempDir,
    state: &'a Path,
    job: &'a Job,
    request: &'a Request,
    tools: &'a Tools,
    worker: PathBuf,
    selection: &'a Selection,
    build_dir: String,
    pub cache: bool,
    cache_gib: u32,
}

fn variable(command: &mut Command, key: &str, value: impl AsRef<OsStr>) {
    command.arg("--setenv").arg(key).arg(value);
}

pub(super) fn system_files(sandbox: &mut Command, exists: impl Fn(&Path) -> bool) {
    for name in [
        "/bin",
        "/usr",
        "/sbin",
        "/lib",
        "/lib64",
        "/lib32",
        "/nix/store",
        "/run/current-system/sw",
        "/run/opengl-driver",
        "/etc/ld.so.cache",
        "/etc/fonts",
        "/etc/localtime",
        // Doma keeps named time zones here instead of under /usr.
        "/etc/zoneinfo",
        "/etc/os-release",
        "/etc/protocols",
        "/etc/services",
        "/etc/nsswitch.conf",
        "/etc/ssl/certs/ca-bundle.crt",
        "/etc/ssl/certs/ca-certificates.crt",
    ] {
        if exists(Path::new(name)) {
            sandbox.args(["--ro-bind", name, name]);
        }
    }
}

impl<'a> Sandbox<'a> {
    pub fn new(
        state: &'a Path,
        config: &Config,
        job: &'a Job,
        request: &'a Request,
        tools: &'a Tools,
        selection: &'a Selection,
        report: &Report,
    ) -> Result<Self> {
        let scratch = tempfile::Builder::new()
            .prefix("job-")
            .tempdir_in(state.join("scratch"))?;
        for dir in ["changed", "fetch", "build", "measure", "entries", "writing"] {
            fs::create_dir(scratch.path().join(dir))?;
        }
        let uid = rustix::process::getuid().as_raw();
        let gid = rustix::process::getgid().as_raw();
        fs::write(
            scratch.path().join("passwd"),
            format!("build:x:{uid}:{gid}:Build:/home/build:/bin/sh\n"),
        )?;
        fs::write(scratch.path().join("group"), format!("build:x:{gid}:\n"))?;
        if selection.cranelift() {
            fs::write(
                scratch.path().join("profile.toml"),
                format!(
                    "[unstable]\ncodegen-backend = true\n{}",
                    selection.cargo_config()?
                ),
            )?;
        }
        let cache = config.cache_gib > 0
            && tools.cache.is_some()
            && !(request.check && request.custom_sources)
            && crate::broker::available();
        Ok(Self {
            scratch,
            state,
            job,
            request,
            tools,
            worker: crate::tools::worker(&config.worker)?,
            selection,
            build_dir: selection.build_dir(report)?,
            cache,
            cache_gib: config.cache_gib,
        })
    }

    fn basic(&self, fetching: bool) -> Result<Command> {
        let mut command =
            Command::new(find("bwrap").context("The build server needs Bubblewrap.")?);
        let sandbox = command.args([
            "--die-with-parent",
            "--unshare-all",
            "--new-session",
            "--hostname",
            "doma-build",
            "--clearenv",
        ]);
        let network = if fetching {
            !self.request.offline
        } else {
            self.job.permissions.network
        };
        if network {
            sandbox.arg("--share-net");
        }
        system_files(sandbox, Path::exists);
        if network {
            for name in ["/etc/hosts", "/etc/resolv.conf"] {
                sandbox.args(["--ro-bind-try", name, name]);
            }
        }
        let temp = self.scratch.path();
        sandbox
            .args([
                "--proc",
                "/proc",
                "--dev",
                "/dev",
                "--tmpfs",
                "/tmp",
                "--tmpfs",
                "/home",
                "--perms",
                "0700",
                "--dir",
                "/home/build",
                "--perms",
                "0700",
                "--dir",
                "/runtime",
                "--dir",
                "/cargo",
            ])
            .arg("--ro-bind")
            .arg(temp.join("passwd"))
            .arg("/etc/passwd")
            .arg("--ro-bind")
            .arg(temp.join("group"))
            .arg("/etc/group")
            .arg("--bind")
            .arg(temp.join("measure"))
            .arg("/measure")
            .arg("--ro-bind")
            .arg(&self.worker)
            .arg("/tools/worker")
            .arg("--overlay-src")
            .arg(&self.job.workspace)
            .arg("--overlay")
            .arg(temp.join("changed"))
            .arg(temp.join(if fetching { "fetch" } else { "build" }))
            .arg("/workspace");
        if !fetching {
            for (allowed, name) in [
                (self.job.permissions.kvm, "/dev/kvm"),
                (self.job.permissions.fuse, "/dev/fuse"),
            ] {
                if allowed {
                    sandbox.args(["--dev-bind", name, name]);
                }
            }
        }
        if let Some(root) = &self.tools.root {
            sandbox.arg("--ro-bind").arg(root).arg("/toolchain");
            // The Nix rustup linker wrapper also embeds the original toolchain path.
            sandbox.arg("--ro-bind").arg(root).arg(root);
        }
        for (name, value) in [
            ("HOME", "/home/build"),
            ("USER", "build"),
            ("LOGNAME", "build"),
            ("SHELL", "/bin/sh"),
            ("LANG", "C.UTF-8"),
            ("TZ", "UTC"),
            ("XDG_RUNTIME_DIR", "/runtime"),
            ("CARGO_HOME", "/cargo"),
            ("CARGO_TARGET_DIR", "/target"),
            ("CARGO_TERM_COLOR", "never"),
            ("GIT_TERMINAL_PROMPT", "0"),
        ] {
            variable(sandbox, name, value);
        }
        variable(sandbox, "RUSTC", &self.tools.rustc);
        variable(sandbox, "RUSTDOC", &self.tools.rustdoc);
        for (name, value) in env::vars_os() {
            if let Some(name) = name.to_str()
                && (VARIABLES.contains(&name)
                    || PREFIXES.iter().any(|prefix| name.starts_with(prefix)))
            {
                variable(sandbox, name, value);
            }
        }
        for (name, value) in crate::young::known(&self.job.young) {
            variable(sandbox, name, value);
        }
        Ok(command)
    }

    pub fn fetch(&self) -> Result<Command> {
        let mut command = self.basic(true)?;
        for entry in ["registry", "git", ".package-cache", ".package-cache-mutate"] {
            command
                .arg("--bind")
                .arg(self.state.join(entry))
                .arg(format!("/cargo/{entry}"));
        }
        variable(&mut command, "PATH", &self.tools.path);
        // Cargo searches for configuration from its current directory, independent
        // of --manifest-path. Do not read untrusted .cargo/config in this step.
        command
            .args(["--dir", "/empty", "--chdir", "/empty"])
            .args(["--symlink", "/tools/worker", "/tools/fetch-in-sandbox"])
            .args(["--", "/tools/fetch-in-sandbox"])
            .arg(&self.tools.cargo)
            .args(self.request.fetch(&self.tools.host));
        Ok(command)
    }

    pub fn build(&self, processors: usize, threads: usize, zero: u64) -> Result<Command> {
        let mut command = self.basic(false)?;
        for entry in ["registry", "git"] {
            command
                .arg("--overlay-src")
                .arg(self.state.join(entry))
                .arg("--tmp-overlay")
                .arg(format!("/cargo/{entry}"));
        }
        let temp = self.scratch.path();
        command
            .arg("--ro-bind")
            .arg(self.state.join("slots"))
            .arg("/slots")
            .arg("--bind")
            .arg(&self.job.target)
            .arg("/target");
        for name in [
            "cc",
            "rustdoc",
            "test",
            "cargo-in-sandbox",
            "automatic-tests",
        ] {
            command
                .args(["--symlink", "/tools/worker"])
                .arg(format!("/tools/{name}"));
        }
        let mut path = std::ffi::OsString::from("/tools:");
        path.push(&self.tools.path);
        variable(&mut command, "PATH", path);
        variable(&mut command, "DOMA_BUILD_ZERO", zero.to_string());
        variable(&mut command, "DOMA_BUILD_SLOTS", processors.to_string());
        variable(&mut command, "CARGO_BUILD_JOBS", threads.to_string());
        // Ask Cargo itself for the numerator and denominator. The output reader
        // removes just its temporary terminal line, keeping diagnostics intact.
        variable(&mut command, "CARGO_TERM_PROGRESS_WHEN", "always");
        variable(&mut command, "CARGO_TERM_PROGRESS_WIDTH", "100");
        variable(&mut command, "RUST_TEST_THREADS", threads.to_string());
        variable(&mut command, "RUSTC_WRAPPER", "/tools/worker");
        variable(&mut command, "DOMA_REAL_CC", &self.tools.cc);
        variable(&mut command, "DOMA_REAL_RUSTDOC", &self.tools.rustdoc);
        variable(&mut command, "RUSTDOC", "/tools/rustdoc");
        variable(&mut command, "CARGO_NET_OFFLINE", "true");
        if self.request.nextest {
            find("cargo-nextest")
                .context("Install cargo-nextest on the build server to run these tests.")?;
            variable(&mut command, "NEXTEST_EXPERIMENTAL_LIBTEST_JSON", "1");
        }
        if self.request.tests && !self.request.custom_runner && !self.request.nextest {
            let host = self.tools.host.to_ascii_uppercase().replace('-', "_");
            variable(
                &mut command,
                &format!("CARGO_TARGET_{host}_RUNNER"),
                "/tools/test",
            );
        }
        // Keep final executables in Cargo's usual location. Its intermediate
        // files and fingerprints belong to this exact combination of tools.
        variable(&mut command, "CARGO_BUILD_BUILD_DIR", &self.build_dir);
        if self.selection.cranelift() {
            command
                .arg("--ro-bind")
                .arg(temp.join("profile.toml"))
                .arg("/cargo/config.toml");
        }
        match self.selection.linker {
            Linker::Mold => variable(&mut command, "DOMA_USE_MOLD", "1"),
            Linker::Wild => {
                let wild = self.tools.wild.as_ref().context("Wild is unavailable.")?;
                command.arg("--symlink").arg(wild).arg("/tools/wild/ld");
                variable(&mut command, "DOMA_USE_WILD", "1");
            }
            Linker::Project => {}
        }
        if self.cache {
            command
                .arg("--overlay-src")
                .arg(self.state.join("cache"))
                .arg("--overlay")
                .arg(temp.join("entries"))
                .arg(temp.join("writing"))
                .arg("/cache");
            variable(
                &mut command,
                "DOMA_SCCACHE",
                self.tools.cache.as_ref().unwrap(),
            );
            if self.request.check {
                // Clippy wraps the workspace compiler. Only ordinary rustc
                // calls for dependencies can use the cache during a check.
                variable(&mut command, "DOMA_CHECK_RUSTC", &self.tools.rustc);
            }
            variable(&mut command, "SCCACHE_DIR", "/cache");
            variable(
                &mut command,
                "SCCACHE_CACHE_SIZE",
                format!("{}G", self.cache_gib),
            );
            variable(&mut command, "SCCACHE_ALLOW_INCREMENTAL", "1");
            command.args(["--perms", "0700", "--dir", "/cache-control"]);
            variable(&mut command, "SCCACHE_SERVER_UDS", "/cache-control/sccache");
        }
        for (name, value) in &self.job.env {
            if name != "CARGO_NET_OFFLINE" {
                variable(&mut command, name, value);
            }
        }
        command
            .arg("--chdir")
            .arg(Path::new("/workspace").join(&self.job.cwd))
            .arg("--")
            .arg("/tools/cargo-in-sandbox");
        if self.request.automatic {
            command.arg("/tools/automatic-tests");
        }
        command.arg(&self.tools.cargo).args(&self.request.args);
        Ok(command)
    }

    /// Keep the dependency build's Cargo messages and files out of the
    /// caller's output. Only progress and resource use belong to both phases.
    pub fn warm_up(
        &self,
        mut command: Command,
        stop: &Cancellation,
        span: Span,
        seed: &Seed,
        output: &mut Output,
        emit: &mut impl FnMut(Event) -> Result<()>,
    ) -> Result<bool> {
        emit(Event::Stage(span.name.clone()))?;
        let mut dependencies = Output::default();
        let built = process::run(&mut command, stop, span, |update| {
            dependencies.update(self.request, false, update, &mut |event| match event {
                Event::Stage(_) | Event::Usage(_) => emit(event),
                Event::Stdout(_) | Event::Stderr(_) => Ok(()),
            })
        })?;
        let measurements = self.scratch.path().join("measure");
        output.report.build_ms += built.elapsed_ms;
        let success = built.status == 0 && dependencies.finished;
        output.account(built, &measurements);
        output.telemetry(&measurements);
        // A failed optimization must not replace Cargo's diagnostics or exit status.
        output.report.status = 0;
        if !success || stop.cancelled() {
            return Ok(false);
        }
        if self.cache {
            cache::publish(
                &self.scratch.path().join("entries"),
                &self.state.join("cache"),
                self.cache_gib,
            );
        }
        Ok(!stop.cancelled() && seed.publish(&self.job.target, &dependencies, stop))
    }
}

impl Drop for Sandbox<'_> {
    fn drop(&mut self) {
        // Overlayfs creates a private work/ with mode 000. Tests may also make
        // unreadable folders. Restore directory permissions before TempDir's
        // recursive removal. Never follow a link to a file outside this job.
        use std::os::unix::fs::PermissionsExt;
        for entry in walkdir::WalkDir::new(self.scratch.path())
            .follow_links(false)
            .into_iter()
            .flatten()
        {
            if entry.file_type().is_dir() {
                let _ = fs::set_permissions(entry.path(), fs::Permissions::from_mode(0o700));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn named_time_zones_are_read_only_without_sharing_all_of_etc() {
        for dir in ["/etc/zoneinfo", "/usr"] {
            let mut command = Command::new("bwrap");
            system_files(&mut command, |path| {
                path == Path::new(dir) || path == Path::new("/etc")
            });
            assert_eq!(
                command.get_args().collect::<Vec<_>>(),
                ["--ro-bind", dir, dir]
            );
        }
    }
}
