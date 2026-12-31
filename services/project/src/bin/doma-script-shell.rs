//! The shell that npm and pnpm run scripts with (`NPM_CONFIG_SCRIPT_SHELL`). For everything that somebody has asked for by its name, such as
//! `npm run dev`, it turns into the usual shell at once. Before the scripts of an install, it asks `doma-project`. If anything goes wrong
//! here, the script runs, as it would without Doma.

use std::ffi::OsStr;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};

fn main() -> ExitCode {
    let words: Vec<_> = std::env::args_os().skip(1).collect();
    let event = std::env::var("npm_lifecycle_event").unwrap_or_default();
    let package = std::env::var_os("npm_package_json").map(PathBuf::from);
    // The scripts of installed packages aren't those of the project.
    let own = package.filter(|file| {
        !file
            .components()
            .any(|part| part.as_os_str() == "node_modules")
    });
    if let (Some(package), Some(line)) = (&own, words.last())
        && doma_project_starts::node::is_event(&event)
        && is_refused(["script".as_ref(), package.as_os_str(), line])
    {
        return ExitCode::SUCCESS;
    }
    let shell = chosen(own.as_deref()).unwrap_or_else(|| "sh".into());
    let error = Command::new(&shell).args(&words).exec();
    eprintln!("{}: {error}", shell.display());
    ExitCode::from(127)
}

/// Whether `doma-project` says no.
fn is_refused<const N: usize>(order: [&OsStr; N]) -> bool {
    let Ok(program) = doma_beside::program() else {
        return false;
    };
    let mut ask = Command::new(program.with_file_name("doma-project"));
    let status = ask.args(order).stdin(Stdio::null()).status();
    status.is_ok_and(|status| status.code() == Some(3))
}

/// The shell that `.npmrc` names, in the project or in the home folder. npm would have taken that one without us.
fn chosen(package: Option<&Path>) -> Option<PathBuf> {
    let prefix = std::env::var_os("npm_config_local_prefix").map(PathBuf::from);
    let project = prefix.or_else(|| Some(package?.parent()?.to_owned()));
    let own = project.and_then(|folder| Some((named(&folder)?, folder)));
    if let Some((shell, folder)) = own
        && !is_refused(["shell".as_ref(), folder.as_os_str()])
    {
        return Some(shell);
    }
    named(&std::env::home_dir()?)
}

fn named(folder: &Path) -> Option<PathBuf> {
    let settings = std::fs::read_to_string(folder.join(".npmrc")).ok()?;
    settings.lines().find_map(|line| {
        let (name, shell) = line.split_once('=')?;
        let shell = shell.trim().trim_matches(['"', '\'']);
        (name.trim() == "script-shell" && !shell.is_empty()).then(|| shell.into())
    })
}
