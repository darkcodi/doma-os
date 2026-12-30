//! No version younger than a few days (docs/SECURITY.md). Cargo itself holds young versions back, as `/.cargo/config.toml` says
//! (`nix/modules/packages.nix`). Two things are left for the launcher: the build server has to go by the same rule, and Cargo
//! has no list of exceptions, so those of the profile are let in here.

use anyhow::{Context, Result, bail, ensure};
use doma_build_engine::young::{ALLOW, GLOBAL, RULES};
use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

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

/// `cargo update zbus --precise 6.10.0`.
#[derive(Debug, PartialEq)]
struct Precise {
    package: String,
    version: String,
    /// The options that have to stay for another command about the same project.
    place: Vec<OsString>,
}

impl Precise {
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
                    place.push(word.into())
                }
                "-v" | "-vv" | "--verbose" | "-q" | "--quiet" => {}
                // Anything else, such as `--recursive`, is a command that isn't about one version.
                _ if word.starts_with('-') => return None,
                "update" if !update => update = true,
                _ if update => packages.push(word),
                _ => return None,
            }
        }
        let [package] = packages[..] else {
            return None;
        };
        Some(Self {
            package: package
                .split_once('@')
                .map_or(package, |(name, _)| name)
                .into(),
            version: version?,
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

/// The name and version of a package in a `Cargo.lock`, if it is from a registry.
fn id(package: &toml::Value) -> Option<(String, String)> {
    let field = |name| package.get(name).and_then(toml::Value::as_str);
    let source = field("source")?;
    (source.starts_with("registry+") || source.starts_with("sparse+"))
        .then_some((field("name")?.to_owned(), field("version")?.to_owned()))
}

fn as_lock(text: Option<&[u8]>) -> Result<toml::Table> {
    let text = std::str::from_utf8(text.unwrap_or_default())?;
    Ok(toml::from_str(text)?)
}

fn packages(lock: &toml::Table) -> Packages {
    let all = lock.get("package").and_then(toml::Value::as_array);
    all.into_iter().flatten().filter_map(id).collect()
}

fn read(path: &Path) -> Result<Option<Vec<u8>>> {
    match fs::read(path) {
        Ok(text) => Ok(Some(text)),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error).with_context(|| format!("Cannot read {}", path.display())),
    }
}

/// Runs `cargo update` for a version that the profile lets in although it is young. `None` is for all other commands, which go to
/// Cargo as they are.
///
/// Cargo can only let in every version or none. So it may do that for this one command, and right afterwards each other
/// package that came along is chosen again, by the usual rule. For that it first leaves `Cargo.lock`, because Cargo keeps
/// whatever is in there. If nothing else is old enough, `Cargo.lock` is as before.
pub(crate) fn update(cargo: &OsStr, args: &[OsString]) -> Result<Option<i32>> {
    let Some(wanted) = Precise::parse(args) else {
        return Ok(None);
    };
    let Precise {
        package,
        version,
        place,
    } = &wanted;
    let exceptions = match exceptions() {
        Ok(exceptions) => exceptions,
        Err(error) => {
            eprintln!(
                "warning: Doma can't read the exceptions in your profile, so none counts: {error:#}"
            );
            return Ok(None);
        }
    };
    if !exceptions.contains(&format!("{package}@{version}")) {
        return Ok(None);
    }
    let again = |words: &[&str]| {
        let toolchain = place
            .iter()
            .take_while(|word| word.as_encoded_bytes().starts_with(b"+"));
        let mut command = Command::new(cargo);
        command
            .args(toolchain.clone())
            .args(words)
            .args(place.iter().skip(toolchain.count()));
        command
    };
    let found = again(&["locate-project", "--workspace", "--message-format=plain"])
        .stderr(Stdio::inherit())
        .output()?;
    ensure!(found.status.success(), "Cargo can't find the project.");
    let manifest = PathBuf::from(std::str::from_utf8(&found.stdout)?.trim_end());
    let lock = manifest.with_file_name("Cargo.lock");
    let before = read(&lock)?;

    let status = Command::new(cargo)
        .args(args)
        .env(ALLOW, "allow")
        .status()?;
    if !status.success() {
        return Ok(Some(status.code().unwrap_or(101)));
    }
    let old = packages(&as_lock(before.as_deref())?);
    let mut now = as_lock(read(&lock)?.as_deref())?;
    let others: Packages = packages(&now)
        .difference(&old)
        .filter(|(name, version)| !exceptions.contains(&format!("{name}@{version}")))
        .cloned()
        .collect();
    if others.is_empty() {
        return Ok(Some(0));
    }
    if let Some(all) = now.get_mut("package").and_then(toml::Value::as_array_mut) {
        all.retain(|package| id(package).is_none_or(|id| !others.contains(&id)));
    }
    // Written in place, so that the file keeps its rights.
    fs::write(&lock, toml::to_string(&now)?)?;
    let kept = again(&["update", "--workspace"]).env_remove(ALLOW).status();
    if kept.as_ref().is_ok_and(|status| status.success()) {
        return Ok(Some(0));
    }
    match before {
        Some(text) => fs::write(&lock, text)?,
        None => crate::state::remove(&lock)?,
    }
    kept?;
    bail!(
        "{package} {version} may be new, but it needs another version that is too new as well. Cargo.lock is as it was before. \
         If that version is right, too, let it in with:\n    doma profile set packages.exceptions.NAME@VERSION 'REASON'"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(line: &str) -> Option<Precise> {
        let args: Vec<_> = line.split_whitespace().map(OsString::from).collect();
        Precise::parse(&args)
    }

    #[test]
    fn only_an_update_of_one_package_to_one_version_can_be_an_exception() {
        for line in [
            "update zbus --precise 6.10.0",
            "update --precise=6.10.0 zbus@6.8.0",
            "update -p zbus --precise 6.10.0",
            "update --package=zbus --precise 6.10.0 --quiet",
        ] {
            let found = parse(line).unwrap_or_else(|| panic!("{line}"));
            assert_eq!((&*found.package, &*found.version), ("zbus", "6.10.0"));
            assert!(found.place.is_empty(), "{line}");
        }
        let found = parse("+nightly update zbus --precise 6.10.0 --manifest-path a/Cargo.toml");
        assert_eq!(
            found.unwrap().place,
            ["+nightly", "--manifest-path", "a/Cargo.toml"]
        );
        for line in [
            "update",
            "update zbus",
            "update zbus serde --precise 6.10.0",
            "update --recursive zbus --precise 6.10.0",
            "add zbus@6.10.0",
            "build --precise 6.10.0",
            "update zbus --precise",
        ] {
            assert_eq!(parse(line), None, "{line}");
        }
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
