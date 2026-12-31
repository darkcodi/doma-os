//! Small wrappers running inside the sandbox. They forward arguments and exit status.
//! A compiler owns its slot until its linker returns. Probes such as rustc -vV
//! and calls from the same compiler skip the line.

use crate::Span;
use crate::process::{clock_ms, measure};
use crate::schedule::compiler_slot;
use anyhow::{Context, Result, ensure};
use std::env;
use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::Write;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{self, Command};
use std::time::Instant;

fn option<'a>(args: &'a [OsString], key: &str) -> Option<&'a str> {
    args.iter().enumerate().find_map(|(i, arg)| {
        let arg = arg.to_str()?;
        if arg == key {
            args.get(i + 1)?.to_str()
        } else {
            arg.strip_prefix(key)?.strip_prefix('=')
        }
    })
}

fn record(span: &Span) -> Result<()> {
    let mut data = serde_json::to_vec(span)?;
    data.push(b'\n');
    let mut file = File::options()
        .create(true)
        .append(true)
        .open("/measure/spans")?;
    file.write_all(&data)?;
    Ok(())
}

fn cacheable(args: &[OsString], check_rustc: Option<&OsStr>, primary: bool) -> bool {
    // Clippy passes clippy-driver before rustc for workspace packages.
    // Leave linting and the requested check itself entirely to Cargo.
    if let Some(rustc) = check_rustc
        && (primary || args.first().is_none_or(|compiler| compiler != rustc))
    {
        return false;
    }
    // Cargo supplies one crate type and one list of outputs. Do not guess
    // which invocation an extra flag or response file would produce.
    let mut kinds = 0;
    let mut outputs = 0;
    for arg in args.iter().skip(1) {
        let Some(arg) = arg.to_str() else {
            return false;
        };
        if arg.starts_with('@') || arg.contains("incremental=") {
            return false;
        }
        match arg.split('=').next() {
            Some("--crate-type") => kinds += 1,
            Some("--emit") => outputs += 1,
            Some("--test" | "-o") => return false,
            _ => {}
        }
    }
    // Checks still link the host libraries used by build scripts.
    kinds == 1
        && outputs == 1
        && matches!(option(args, "--crate-type"), Some("lib" | "rlib"))
        && option(args, "--emit").is_some_and(|emit| {
            emit.split(',')
                .all(|e| matches!(e, "link" | "metadata" | "dep-info"))
                && emit
                    .split(',')
                    .any(|e| e == "link" || (check_rustc.is_some() && e == "metadata"))
        })
}

pub(crate) fn run() -> Result<()> {
    let mut args = env::args_os();
    let invocation = args.next().context("Missing worker name")?;
    let args: Vec<_> = args.collect();
    ensure!(!args.is_empty(), "Expected a compiler invocation.");
    let name = Path::new(&invocation).file_name().and_then(OsStr::to_str);
    if name == Some("fetch-in-sandbox") {
        return crate::broker::supervise(&args, "fetch");
    }
    let zero: u64 = env::var("DOMA_BUILD_ZERO")
        .context("This helper runs inside a build sandbox.")?
        .parse()?;
    let mut permit = None;
    let mut span = Span::default();
    let mut command;
    match name {
        Some("automatic-tests") => return crate::automatic::run(&args),
        Some("cargo-in-sandbox") => return crate::broker::supervise(&args, "cargo"),
        Some("private-cargo") => return crate::broker::private_cargo(&args),
        Some("test") => {
            command = Command::new(&args[0]);
            command.args(&args[1..]);
            span.kind = "test".into();
            span.name = Path::new(&args[0])
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
        }
        Some("cc") => {
            command = Command::new(env::var_os("DOMA_REAL_CC").context("No system C compiler.")?);
            let compile = args.iter().any(|arg| arg == "-c");
            if !compile
                && env::var_os("DOMA_USE_WILD").is_some()
                && env::var_os("DOMA_COMPILING").is_some()
            {
                // GCC accepts only a few names in -fuse-ld. Put the selected
                // ld first and discard rustc's automatic bundled lld choice.
                command
                    .arg("-B/tools/wild/")
                    .args(args.iter().filter(|arg| *arg != "-fuse-ld=lld"));
            } else {
                command.args(&args);
            }
            span.kind = if compile { "cc" } else { "link" }.into();
            span.name = env::var("DOMA_COMPILING")
                .unwrap_or_else(|_| option(&args, "-o").unwrap_or("cc").to_string());
            if !compile
                && env::var_os("DOMA_USE_MOLD").is_some()
                && env::var_os("DOMA_COMPILING").is_some()
            {
                command.arg("-fuse-ld=mold");
            }
        }
        Some("rustdoc") => {
            command = Command::new(env::var_os("DOMA_REAL_RUSTDOC").context("No rustdoc.")?);
            command.args(&args);
            span.name = option(&args, "--crate-name")
                .unwrap_or("rustdoc")
                .to_string();
            span.kind = if args.iter().any(|arg| arg == "--test") {
                "doctest"
            } else {
                "rustdoc"
            }
            .into();
        }
        _ => {
            if option(&args, "--crate-name").is_none()
                || args
                    .iter()
                    .any(|arg| arg.to_string_lossy().starts_with("--print"))
            {
                return Err(Command::new(&args[0]).args(&args[1..]).exec().into());
            }
            if env::var_os("DOMA_COMPILING").is_none() {
                permit = Some(compiler_slot()?);
            }
            if let Some(cache) = env::var_os("DOMA_SCCACHE")
                && cacheable(
                    &args,
                    env::var_os("DOMA_CHECK_RUSTC").as_deref(),
                    env::var_os("CARGO_PRIMARY_PACKAGE").is_some(),
                )
                && crate::broker::ready()
            {
                command = Command::new(cache);
                command.args(&args);
            } else {
                command = Command::new(&args[0]);
                command.args(&args[1..]);
            }
            span.name = option(&args, "--crate-name")
                .unwrap_or_default()
                .to_string();
            if span.name == "build_script_build"
                && let Ok(pkg) = env::var("CARGO_PKG_NAME")
            {
                span.name = format!("{pkg} (build script)");
            }
            span.kind = "rustc".into();
            command.env("DOMA_COMPILING", &span.name);
        }
    }
    let started = Instant::now();
    span.start_ms = clock_ms().saturating_sub(zero);
    let mut child = command
        .spawn()
        .with_context(|| format!("Cannot run {} for {}", span.kind, span.name))?;
    let span = measure(&mut child, span, started)?;
    drop(permit);
    let _ = record(&span);
    process::exit(span.status)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn eligible(command: &str, check: bool, primary: bool) -> bool {
        let args: Vec<_> = command
            .split_ascii_whitespace()
            .map(OsString::from)
            .collect();
        cacheable(&args, check.then_some(OsStr::new("/tools/rustc")), primary)
    }

    #[test]
    fn dependency_checks_can_reuse_metadata_and_linked_host_libraries() {
        let metadata = "/tools/rustc --crate-type lib --emit=dep-info,metadata";
        let linked = "/tools/rustc --crate-type=rlib --emit dep-info,metadata,link";
        assert!(eligible(metadata, true, false));
        assert!(eligible(linked, true, false));
        assert!(!eligible(metadata, false, false));
        assert!(eligible(linked, false, true));
        assert!(!eligible(metadata, true, true));
        assert!(!eligible(linked, true, true));
        assert!(!eligible(&format!("clippy-driver {metadata}"), true, false));
        assert!(!eligible(&format!("other {linked}"), true, false));
    }

    #[test]
    fn compiler_cache_skips_executables_incremental_and_ambiguous_outputs() {
        for flags in [
            "--crate-type bin --emit=metadata",
            "--crate-type proc-macro --emit=link",
            "--crate-type lib,cdylib --emit=link",
            "--crate-type lib --crate-type dylib --emit=link",
            "--crate-type lib --emit=metadata --emit=link",
            "--crate-type lib --emit=link,obj",
            "--crate-type lib --emit=dep-info",
            "--crate-type lib --emit=metadata=/tmp/output",
            "--crate-type lib --emit=metadata -o custom",
            "--crate-type lib --emit=metadata -C incremental=target",
            "--crate-type lib --emit=link -Cincremental=target",
            "--crate-type lib --emit=link --test",
            "--crate-type lib --emit=link @other-flags",
        ] {
            let command = format!("/tools/rustc {flags}");
            assert!(!eligible(&command, true, false), "{flags}");
            assert!(!eligible(&command, false, false), "{flags}");
        }
    }
}
