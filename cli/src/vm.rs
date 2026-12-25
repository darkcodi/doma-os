//! `doma test --vm`: a case on a whole computer of its own, for anything about starting and keeping files.
//!
//! Such a case is a file in `nix/tests`, a script for the test driver of NixOS. Nix builds the system, boots it in its own
//! sandbox and keeps the result. Doma's source is frozen first, so that edits and chosen new files count without a commit.

use crate::error::{Error, Result};
use crate::nix;
use crate::output::{Said, note};
use crate::paths;
use crate::testing::{freeze, from, new_run, runs};
use doma_snapshot::{Computer, DOMA_SOURCE, Source};
use serde_json::json;
use std::collections::{BTreeSet, VecDeque};
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Instant;

/// The last lines of a failed run. They say what was expected, and the whole log is in a file.
const LAST: usize = 40;

/// What to boot and what to try on it.
#[derive(Debug, Clone, Copy)]
pub struct Wanted<'a> {
    /// `None`: the example that the tests bring.
    pub profile: Option<&'a str>,
    pub source: Option<&'a Path>,
    pub new_files: &'a [PathBuf],
    pub host: Option<&'a str>,
    pub cases: &'a [String],
}

pub fn test(wanted: Wanted) -> Result<Said> {
    // Even without a profile of one's own, something has to be frozen together with the source.
    let profile = match wanted.profile {
        Some(profile) => from(profile)?,
        None => Source::File {
            path: bare_profile()?,
        },
    };
    let computer = wanted.host.map_or(Computer::Common, Computer::Named);
    let freeze = |source: Option<&Path>| freeze(&profile, computer, source, wanted.new_files);
    let named = wanted.source.map(paths::absolute).transpose()?;
    // Without a folder, the build that the profile names counts. A release doesn't bring its source along, so the nearest
    // one has to do.
    let mut snapshot = freeze(named.as_deref())?;
    if !snapshot.folder.join(DOMA_SOURCE).is_dir() {
        snapshot = freeze(Some(&nearest()?))?;
    }
    let source = snapshot.folder.join(DOMA_SOURCE);
    let tests = source.join("nix/tests");
    let cases = choose(&cases_in(&tests)?, wanted.cases)?;
    let run = new_run()?;
    let folder = runs()?.join(&run);
    fs::create_dir_all(&folder).map_err(Error::writing(&folder))?;

    let mut results = Vec::new();
    let mut started = true;
    for case in &cases {
        let began = Instant::now();
        let log = folder.join(format!("{case}.log"));
        let own = wanted.profile.map(|_| snapshot.folder.as_path());
        let failure = boot(&source, case, own, &log)?;
        started &= failure.as_ref().is_none_or(|failed| failed.started);
        results.push(json!({
            "case": case,
            "passed": failure.is_none(),
            "ms": u64::try_from(began.elapsed().as_millis()).unwrap_or(u64::MAX),
            "attempts": 1,
            "failure": failure.map(|failed| json!({
                "at": format!("nix/tests/{case}.nix"),
                "code": if failed.started { "not-true" } else { "build-failed" },
                "message": failed.last,
                "log": log,
            })),
            "folder": folder,
        }));
    }
    let passed = results.iter().all(|result| result["passed"] == true);
    let result = json!({
        "run": run,
        "snapshot": wanted.profile.map(|_| &snapshot.id),
        "build": named,
        "tree": null,
        "passed": passed,
        "cases": results,
        "left-out": [],
        "why": [],
        "screen": null,
        "bundle": null,
    });
    let path = folder.join("result.json");
    fs::write(&path, format!("{result:#}\n")).map_err(Error::writing(&path))?;
    Ok(Said::new(&result, "").exit(match (passed, started) {
        (true, _) => 0,
        (false, true) => 1,
        // Nothing was tested. As when Doma doesn't compile for a virtual screen.
        (false, false) => 8,
    }))
}

fn nearest() -> Result<PathBuf> {
    let here = paths::absolute(Path::new("."))?;
    let found = here
        .ancestors()
        .find(|folder| folder.join("nix/tests").is_dir());
    found.map(Path::to_owned).ok_or_else(|| {
        Error::not_found("There are no tests for a VM here. Go to a folder with Doma's source, or name one with --source.")
    })
}

/// Every file in `nix/tests` is a case.
fn cases_in(tests: &Path) -> Result<BTreeSet<String>> {
    let entries = fs::read_dir(tests)
        .map_err(|_| Error::not_found("This build of Doma has no tests for a VM."))?;
    let names = entries
        .flatten()
        .filter_map(|entry| entry.file_name().into_string().ok());
    let cases = names.filter_map(|name| name.strip_suffix(".nix").map(String::from));
    Ok(cases.collect())
}

fn choose(known: &BTreeSet<String>, wanted: &[String]) -> Result<Vec<String>> {
    if wanted.is_empty() {
        return Ok(known.iter().cloned().collect());
    }
    for name in wanted {
        if !known.contains(name) {
            let list: Vec<&str> = known.iter().map(String::as_str).collect();
            return Err(Error::not_found(format!(
                "There is no case {name} for a VM. In nix/tests there is {}.",
                list.join(", ")
            )));
        }
    }
    Ok(wanted.to_vec())
}

/// The smallest profile there is.
fn bare_profile() -> Result<PathBuf> {
    let folder = paths::state()?.join("builds/no-profile");
    fs::create_dir_all(&folder).map_err(Error::writing(&folder))?;
    let path = folder.join("doma.toml");
    let text = "schema = 1\nname = \"Doma\"\nbuild = \"1.0\"\n";
    fs::write(&path, text).map_err(Error::writing(&path))?;
    Ok(path)
}

/// How a case ended that didn't pass.
struct Failed {
    /// The VM ran. Otherwise something couldn't be built before that.
    started: bool,
    /// The last lines of its log.
    last: String,
}

/// Nix puts the name of what it builds before each line, and this is how NixOS calls a test that runs.
const RUNNING: &str = "vm-test-run-";

/// Builds the result of one case, which means running it. `None` if it passed.
fn boot(source: &Path, case: &str, setup: Option<&Path>, log: &Path) -> Result<Option<Failed>> {
    let system = format!("{}-linux", std::env::consts::ARCH);
    let flake = nix::flake(source);
    let mut command = nix::build(&nix::program());
    match setup {
        None => {
            command.arg(format!("{flake}#checks.{system}.vm-{case}"));
        }
        Some(folder) => {
            let expression = format!(
                "let doma = builtins.getFlake {}; in if doma.lib ? vmTest then doma.lib.vmTest {{ system = {}; folder = {}; name = {}; }} else throw \"this build of Doma can't boot another profile in its tests\"",
                quoted(&flake),
                quoted(&system),
                quoted(&folder.to_string_lossy()),
                quoted(case),
            );
            command.args(["--impure", "--expr", &expression]);
        }
    }
    note(&format!(
        "Booting a VM for {case}. The first time, this builds a whole system."
    ));
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    let mut child = nix::start(&mut command, "Tests in a VM need it.")?;
    let mut file = fs::File::create(log).map_err(Error::writing(log))?;
    let mut last = VecDeque::new();
    let mut started = false;
    for text in child
        .stderr
        .take()
        .into_iter()
        .flat_map(|err| BufReader::new(err).split(b'\n'))
    {
        let Ok(text) = text else { break };
        let text = String::from_utf8_lossy(&text).into_owned();
        started |= text.starts_with(RUNNING) && text.contains("> ");
        // Whoever waits for minutes wants to see that something goes on.
        note(&text);
        let _ = writeln!(file, "{text}");
        if last.len() == LAST {
            last.pop_front();
        }
        last.push_back(text);
    }
    let status = child.wait().map_err(|e| Error::failed(e.to_string()))?;
    if status.success() {
        return Ok(None);
    }
    Ok(Some(Failed {
        started,
        last: Vec::from(last).join("\n"),
    }))
}

/// A string in the language of Nix.
fn quoted(text: &str) -> String {
    let text = text
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace("${", "\\${");
    format!("\"{text}\"")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_in_a_path_is_nix_code() {
        assert_eq!(quoted("/a \"b\" ${c} \\"), r#""/a \"b\" \${c} \\""#);
    }

    #[test]
    fn a_wrong_name_gets_the_right_ones() {
        let known = BTreeSet::from(["kept".to_owned(), "power-cut".to_owned()]);
        assert_eq!(choose(&known, &[]).unwrap().len(), 2);
        let error = choose(&known, &["reboot".into()]).unwrap_err();
        assert!(
            error.message.contains("kept, power-cut"),
            "{}",
            error.message
        );
    }
}
