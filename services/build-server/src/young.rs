//! No version younger than a few days (docs/SECURITY.md). Cargo itself holds young versions back, as `/.cargo/config.toml` says
//! (`nix/modules/packages.nix`). Two things are left for the launcher: the build server has to go by the same rule, and Cargo
//! has no list of exceptions, so those of the profile are let in here.

use anyhow::{Context, Result, bail, ensure};
use doma_build_engine::young::{ALLOW, GLOBAL, RULES};
use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::{ErrorKind, IsTerminal, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

/// The settings of Cargo in the order of `RULES`, whose names they have in the environment.
const KEYS: [[&str; 3]; 3] = [
    ["registry", "global-min-publish-age", ""],
    ["registries", "crates-io", "min-publish-age"],
    ["resolver", "incompatible-publish-age", ""],
];

/// What a file of Cargo's settings says. It may be a link into the Nix store, unlike a file that is sent away.
fn settings(path: &Path) -> Option<toml::Value> {
    let mut text = String::new();
    let file = fs::File::open(path).ok()?;
    if !file.metadata().ok()?.is_file() {
        return None;
    }
    file.take(1024 * 1024).read_to_string(&mut text).ok()?;
    toml::from_str(&text).ok()
}

/// The rule in the folder `cwd`, as Cargo finds it: the environment, each folder up to the root, then Cargo's own folder.
fn found(
    cwd: &Path,
    home: Option<PathBuf>,
    variable: impl Fn(&str) -> Option<String>,
) -> BTreeMap<String, String> {
    let mut rule: BTreeMap<String, String> = RULES
        .iter()
        .filter_map(|name| Some(((*name).to_owned(), variable(name)?)))
        .collect();
    for folder in cwd.ancestors().map(|dir| dir.join(".cargo")).chain(home) {
        // If both exist, Cargo takes the one without the ending.
        let path = ["config", "config.toml"].map(|name| folder.join(name));
        let Some(settings) = path
            .iter()
            .find(|path| path.is_file())
            .and_then(|path| settings(path))
        else {
            continue;
        };
        for (name, key) in RULES.iter().zip(KEYS) {
            let value = key
                .iter()
                .filter(|part| !part.is_empty())
                .try_fold(&settings, |value, part| value.get(part))
                .and_then(toml::Value::as_str);
            if let Some(value) = value {
                rule.entry((*name).into()).or_insert_with(|| value.into());
            }
        }
    }
    rule
}

/// What the build server has to go by for a build that starts here.
pub(crate) fn rule() -> BTreeMap<String, String> {
    let home = env::var_os("CARGO_HOME")
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".cargo")));
    let cwd = env::current_dir().unwrap_or_default();
    let mut rule = found(&cwd, home, |name| env::var(name).ok());
    // Says that there is none, or the server would take its own. A task can't see this computer's settings, so it leaves
    // that to the server.
    if env::var_os(crate::TASK_CHANNEL).is_none() {
        rule.entry(GLOBAL.into()).or_insert_with(|| "0".into());
    }
    rule
}

/// The rule for a job. A client that is older, or a task, says nothing, and then that of this computer counts.
pub(crate) fn for_job(sent: BTreeMap<String, String>) -> BTreeMap<String, String> {
    if sent.is_empty() {
        found(Path::new("/"), None, |_| None)
    } else {
        sent
    }
}

/// `cargo update`, or `cargo update zbus --precise 6.10.0`.
#[derive(Debug, PartialEq)]
struct Update {
    /// By their names, without a version. Empty for all.
    packages: Vec<String>,
    version: Option<String>,
    /// The options that have to stay for another command about the same project.
    place: Vec<OsString>,
}

impl Update {
    fn parse(args: &[OsString]) -> Option<Self> {
        let mut words = args.iter().map(|arg| arg.to_str());
        let mut place = Vec::new();
        let (mut packages, mut version, mut update) = (Vec::new(), None, false);
        while let Some(word) = words.next() {
            let word = word?;
            let (key, inline) = word
                .split_once('=')
                .filter(|_| word.starts_with("--"))
                .map_or((word, None), |(key, value)| (key, Some(value)));
            match key {
                "--manifest-path" | "--config" | "-Z" | "-C" | "--color" => {
                    place.push(word.into());
                    if inline.is_none() {
                        place.push(words.next()??.into());
                    }
                }
                "--locked" | "--offline" | "--frozen" => place.push(word.into()),
                "--precise" | "--package" | "-p" if update => {
                    let value = match inline {
                        Some(value) => value,
                        None => words.next()??,
                    };
                    if key == "--precise" {
                        version = Some(value.to_owned());
                    } else {
                        packages.push(value);
                    }
                }
                _ if word.starts_with('+') && place.is_empty() && !update => {
                    place.push(word.into());
                }
                "-v" | "-vv" | "--verbose" | "-q" | "--quiet" => {}
                // Anything else, such as `--dry-run` or `--recursive`, stays between Cargo and whoever typed it.
                _ if word.starts_with('-') => return None,
                "update" if !update => update = true,
                _ if update => packages.push(word),
                _ => return None,
            }
        }
        let name = |package: &str| package.split('@').next().unwrap_or(package).to_owned();
        update.then(|| Self {
            packages: packages.into_iter().map(name).collect(),
            version,
            place,
        })
    }
}

/// The names in `packages.exceptions` of this computer's profile, such as `zbus@6.10.0`.
fn exceptions() -> Result<BTreeSet<String>> {
    let home = env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    let or = |name: &str, usual: &str| env::var_os(name).map_or(home.join(usual), PathBuf::from);
    let root = or("DOMA_PROFILE", ".config/doma");
    let local = or("DOMA_STATE", ".local/state/doma").join("local.toml");
    if !root.is_dir() {
        return Ok(BTreeSet::new());
    }
    let folder = doma_profile::local_profile(&root, &local)?;
    let setup = doma_profile::Profile::load(&folder, None)?.setup(None)?;
    Ok(setup.packages.exceptions.into_keys().collect())
}

type Packages = BTreeSet<(String, String)>;

fn as_lock(text: Option<&[u8]>) -> Result<toml::Table> {
    let text = std::str::from_utf8(text.unwrap_or_default())?;
    Ok(toml::from_str(text)?)
}

/// The name and version of a package in a `Cargo.lock`, if `from` accepts where it is from. A part of the project has no source.
fn id(package: &toml::Value, from: impl Fn(&str) -> bool) -> Option<(String, String)> {
    let field = |name| package.get(name).and_then(toml::Value::as_str);
    from(field("source")?).then_some((field("name")?.to_owned(), field("version")?.to_owned()))
}

/// Only a registry says when it published something.
fn registry(source: &str) -> bool {
    source.starts_with("registry+") || source.starts_with("sparse+")
}

fn packages(lock: &toml::Table, from: impl Fn(&str) -> bool) -> Packages {
    let all = lock.get("package").and_then(toml::Value::as_array);
    let all = all.into_iter().flatten();
    all.filter_map(|package| id(package, &from)).collect()
}

/// `zbus@6.10.0`, as Cargo and the profile write it.
fn spec((name, version): &(String, String)) -> String {
    format!("{name}@{version}")
}

/// 6.10.0 is more than 6.9.0. What comes behind a hyphen makes no difference here.
fn numbers(version: &str) -> Vec<u64> {
    let numbers = version.split(['-', '+']).next().unwrap_or_default();
    numbers.split('.').map_while(|n| n.parse().ok()).collect()
}

/// A project whose `Cargo.lock` is about to change.
struct Project<'a> {
    cargo: &'a OsStr,
    /// What says which project it is, and which toolchain.
    place: &'a [OsString],
    lock: PathBuf,
}

impl<'a> Project<'a> {
    fn find(cargo: &'a OsStr, place: &'a [OsString]) -> Result<Self> {
        let mut project = Self {
            cargo,
            place,
            lock: PathBuf::new(),
        };
        let found = project
            .command(&["locate-project", "--workspace", "--message-format=plain"])
            .stderr(Stdio::inherit())
            .output()?;
        ensure!(found.status.success(), "Cargo can't find the project.");
        let manifest = PathBuf::from(std::str::from_utf8(&found.stdout)?.trim_end());
        project.lock = manifest.with_file_name("Cargo.lock");
        Ok(project)
    }

    fn command(&self, words: &[&str]) -> Command {
        let toolchain = self
            .place
            .iter()
            .take_while(|word| word.as_encoded_bytes().starts_with(b"+"));
        let mut command = Command::new(self.cargo);
        command
            .args(toolchain.clone())
            .args(words)
            .args(self.place.iter().skip(toolchain.count()));
        command
    }

    /// Runs Cargo and keeps what it says, which looks as it would have on the terminal.
    fn quietly(command: &mut Command) -> Result<Output> {
        if std::io::stderr().is_terminal() && env::var_os("NO_COLOR").is_none() {
            command.env("CARGO_TERM_COLOR", "always");
        }
        Ok(command.output()?)
    }

    fn read(&self) -> Result<Option<Vec<u8>>> {
        match fs::read(&self.lock) {
            Ok(text) => Ok(Some(text)),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
            Err(error) => {
                Err(error).with_context(|| format!("Cannot read {}", self.lock.display()))
            }
        }
    }

    /// In place, so that the file keeps its rights.
    fn write(&self, text: Option<&[u8]>) -> Result<()> {
        match text {
            Some(text) => Ok(fs::write(&self.lock, text)?),
            None => crate::state::remove(&self.lock),
        }
    }

    fn packages(&self) -> Result<Packages> {
        Ok(packages(&as_lock(self.read()?.as_deref())?, registry))
    }

    /// Has these packages chosen again, by the usual rule. For that they first leave `Cargo.lock`, because Cargo keeps
    /// whatever is in there.
    fn choose_again(&self, these: &Packages) -> Result<Output> {
        let mut lock = as_lock(self.read()?.as_deref())?;
        if let Some(all) = lock.get_mut("package").and_then(toml::Value::as_array_mut) {
            all.retain(|package| id(package, registry).is_none_or(|id| !these.contains(&id)));
        }
        self.write(Some(toml::to_string(&lock)?.as_bytes()))?;
        Self::quietly(self.command(&["update", "--workspace"]).env_remove(ALLOW))
    }

    /// Which of these packages there is no old enough version for. Tries one after the other.
    fn needed(&self, others: &Packages) -> Result<Packages> {
        for package in others {
            let now = self.read()?;
            let one = Packages::from([package.clone()]);
            if !self.choose_again(&one)?.status.success() {
                self.write(now.as_deref())?;
            }
        }
        // One that only another young one needed is gone by now.
        Ok(self.packages()?.intersection(others).cloned().collect())
    }
}

/// `cargo update` with the exceptions of the profile. `None` is for all other commands, which go to Cargo as they are.
pub(crate) fn update(cargo: &OsStr, args: &[OsString]) -> Result<Option<i32>> {
    let Some(update) = Update::parse(args) else {
        return Ok(None);
    };
    let exceptions = match exceptions() {
        Ok(exceptions) => exceptions,
        Err(error) => {
            eprintln!(
                "warning: Doma can't read the exceptions in your profile, so none counts: {error:#}"
            );
            return Ok(None);
        }
    };
    if exceptions.is_empty() {
        return Ok(None);
    }
    let project = || Project::find(cargo, &update.place);
    match (&update.packages[..], &update.version) {
        ([], None) => update_all(&project()?, args, &exceptions),
        ([package], Some(version)) if exceptions.contains(&format!("{package}@{version}")) => {
            update_one(&project()?, args, package, version, &exceptions)
        }
        _ => Ok(None),
    }
}

/// Without a package, Cargo forgets what is locked and takes only what is old enough. A fix that the profile let in would be
/// gone again. If that happens, every other package is updated by its name instead.
fn update_all(
    project: &Project,
    args: &[OsString],
    exceptions: &BTreeSet<String>,
) -> Result<Option<i32>> {
    let before = project.read()?;
    let old = as_lock(before.as_deref())?;
    let let_in = packages(&old, registry);
    let let_in: Vec<_> = let_in
        .into_iter()
        .filter(|package| exceptions.contains(&spec(package)))
        .collect();
    if let_in.is_empty() {
        return Ok(None);
    }
    let output = Project::quietly(Command::new(project.cargo).args(args))?;
    let now = project.packages()?;
    // One that has moved on is old enough by now, and nothing has to hold it.
    let back: Packages = let_in
        .into_iter()
        .filter(|(name, version)| {
            !now.iter()
                .any(|(other, now)| other == name && numbers(now) >= numbers(version))
        })
        .collect();
    if !output.status.success() || back.is_empty() {
        std::io::stderr().write_all(&output.stderr)?;
        return Ok(Some(output.status.code().unwrap_or(101)));
    }
    project.write(before.as_deref())?;
    let others: Vec<String> = packages(&old, |_| true)
        .difference(&back)
        .map(spec)
        .collect();
    if others.is_empty() {
        return Ok(Some(0));
    }
    let mut words = vec!["update"];
    words.extend(others.iter().map(String::as_str));
    let status = project.command(&words).status()?;
    Ok(Some(status.code().unwrap_or(101)))
}

/// Updates one package to a version that the profile lets in although it is young.
///
/// Cargo can only let in every version or none. So it may do that for this one command, and right afterwards every other
/// package that came along is chosen again. If one of them has nothing old enough, `Cargo.lock` is as before.
fn update_one(
    project: &Project,
    args: &[OsString],
    package: &str,
    version: &str,
    exceptions: &BTreeSet<String>,
) -> Result<Option<i32>> {
    let before = project.read()?;
    let status = Command::new(project.cargo)
        .args(args)
        .env(ALLOW, "allow")
        .status()?;
    if !status.success() {
        return Ok(Some(status.code().unwrap_or(101)));
    }
    let old = packages(&as_lock(before.as_deref())?, registry);
    let young = project.read()?;
    let others: Packages = project
        .packages()?
        .difference(&old)
        .filter(|package| !exceptions.contains(&spec(package)))
        .cloned()
        .collect();
    if others.is_empty() {
        return Ok(Some(0));
    }
    let needed = project.choose_again(&others).and_then(|output| {
        if output.status.success() {
            std::io::stderr().write_all(&output.stderr)?;
            return Ok(None);
        }
        project.write(young.as_deref())?;
        let needed = project.needed(&others)?;
        if needed.is_empty() {
            // Something else is wrong, such as the way to the registry.
            std::io::stderr().write_all(&output.stderr)?;
        }
        Ok(Some(needed))
    });
    if let Ok(None) = needed {
        return Ok(Some(0));
    }
    project.write(before.as_deref())?;
    let needed = needed?.unwrap_or_default();
    ensure!(
        !needed.is_empty(),
        "Cargo.lock is as it was before, because Cargo couldn't choose the other versions."
    );
    let lines: String = needed
        .iter()
        .map(|other| {
            format!(
                "    doma profile set packages.exceptions.{} '{package} {version} needs it'\n",
                spec(other)
            )
        })
        .collect();
    let others = match needed.len() {
        1 => "another version that is".to_owned(),
        n => format!("{n} other versions that are"),
    };
    bail!(
        "{package} {version} can't come alone, so Cargo.lock is as it was before. It also needs {others} too new. \
         If they are right, let them in and update again:\n{lines}    cargo update {package} --precise {version}"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(line: &str) -> Option<Update> {
        let args: Vec<_> = line.split_whitespace().map(OsString::from).collect();
        Update::parse(&args)
    }

    #[test]
    fn an_update_says_which_packages_and_version_it_is_about() {
        for line in [
            "update zbus --precise 6.10.0",
            "update --precise=6.10.0 zbus@6.8.0",
            "update -p zbus --precise 6.10.0",
            "update --package=zbus --precise 6.10.0 --quiet",
        ] {
            let found = parse(line).unwrap_or_else(|| panic!("{line}"));
            assert_eq!(found.packages, ["zbus"]);
            assert_eq!(found.version.as_deref(), Some("6.10.0"));
            assert!(found.place.is_empty(), "{line}");
        }
        let found = parse("+nightly update --manifest-path a/Cargo.toml -v").unwrap();
        assert!(found.packages.is_empty() && found.version.is_none());
        assert_eq!(found.place, ["+nightly", "--manifest-path", "a/Cargo.toml"]);
        for line in [
            "update --dry-run",
            "update --workspace",
            "update --recursive zbus --precise 6.10.0",
            "update zbus --precise",
            "add zbus@6.10.0",
            "build --precise 6.10.0",
            "",
        ] {
            assert_eq!(parse(line), None, "{line}");
        }
    }

    #[test]
    fn versions_go_by_their_numbers() {
        assert!(numbers("6.10.0") > numbers("6.9.12"));
        assert!(numbers("1.0.0") < numbers("1.0.1"));
        assert!(numbers("6.10.0-rc.1") >= numbers("6.10.0+1"));
    }

    #[test]
    fn the_rule_is_the_one_that_cargo_finds() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let write = |folder: &str, text: &str| {
            let folder = root.join(folder);
            fs::create_dir_all(&folder).unwrap();
            fs::write(folder.join("config.toml"), text).unwrap();
        };
        // The system's file is a link into the Nix store.
        write("store", "[registry]\nglobal-min-publish-age = \"7 days\"\n");
        fs::create_dir(root.join(".cargo")).unwrap();
        std::os::unix::fs::symlink(
            root.join("store/config.toml"),
            root.join(".cargo/config.toml"),
        )
        .unwrap();
        fs::create_dir_all(root.join("home/shop")).unwrap();
        let rule = |cwd: &str, allow: Option<&str>| {
            found(&root.join(cwd), Some(root.join("home/.cargo")), |name| {
                allow.filter(|_| name == ALLOW).map(str::to_owned)
            })
        };
        assert_eq!(rule("home/shop", None)[GLOBAL], "7 days");
        // The owner's own file goes first, and what they type goes before every file.
        write(
            "home/.cargo",
            "[registry]\nglobal-min-publish-age = \"1 day\"\n[registries.crates-io]\nmin-publish-age = \"0\"\n\
             [resolver]\nincompatible-publish-age = \"deny\"\n",
        );
        let own = rule("home/shop", None);
        assert_eq!(own.values().collect::<Vec<_>>(), ["0", "1 day", "deny"]);
        assert_eq!(rule("home/shop", Some("allow"))[ALLOW], "allow");
    }
}
