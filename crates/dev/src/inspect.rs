//! From a control on the screen to its source, its profile key and the closest case (docs/DEVELOPMENT.md), and from
//! what somebody did on a test screen to a new case.

use crate::changes::everything;
use crate::check::cases;
use crate::engine::Engine;
use crate::error::{Error, Result, did_you_mean};
use crate::git::Git;
use crate::map::{MAP, Map};
use crate::task::Task;
use rustix::fs::{Mode, OFlags, mkdirat, open, openat};
use rustix::io::Errno;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};

/// A control as `doma screen tree` prints it, as far as it matters here.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Control {
    pub id: String,
    pub role: String,
    pub name: String,
    pub value: Option<String>,
    /// `apps/explorer/src/view.rs:120`, in development builds only.
    pub source: Option<String>,
    pub key: Option<String>,
    pub children: Vec<Control>,
}

impl Control {
    /// Looks through a whole tree.
    pub fn find(&self, id: &str) -> Option<&Control> {
        if self.id == id {
            return Some(self);
        }
        self.children.iter().find_map(|child| child.find(id))
    }
}

/// What `inspect` prints.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Inspected {
    pub id: String,
    pub role: Option<String>,
    pub value: Option<String>,
    pub source: Option<String>,
    /// More places that name this control, if the running app didn't say which one made it.
    pub also: Vec<String>,
    pub key: Option<String>,
    #[serde(rename = "crate")]
    pub package: Option<String>,
    /// The closest one first.
    pub cases: Vec<String>,
}

/// Steps that somebody did on a test screen, as a case.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct NewCase {
    /// `explorer.persistence`
    pub name: String,
    pub title: String,
    /// The made-up data it started with.
    pub fixture: String,
    /// Actions, as the screen received them.
    pub steps: Vec<Value>,
    /// What has to be true at the end.
    pub expect: Vec<Value>,
}

/// Actions that belong into a case. The others only look at the screen.
const STEPS: &[&str] = &[
    "run", "click", "open", "hover", "drag", "scroll", "type", "press", "invoke", "wait",
];

impl Engine {
    /// `control` comes from the running app. Without one, the source is searched for its ID.
    pub fn inspect(&self, task: &Task, id: &str, control: Option<&Control>) -> Result<Inspected> {
        let git = self.git(task)?;
        let scratch = self.scratch(&task.task)?;
        let tree = everything(&git, &self.tip(&git, task)?, &scratch.path().join("index"))?;
        let map = map(&git, &tree)?;
        let control = control.and_then(|control| control.find(id));
        let mut places = match control.and_then(|control| control.source.clone()) {
            Some(source) => vec![source],
            None => named_in(&git, &tree, id)?,
        };
        let key = control.and_then(|control| control.key.clone());
        let cases = closest(&git, &tree, &map, id, key.as_deref())?;
        if places.is_empty() && control.is_none() && cases.is_empty() {
            return Err(Error::NotFound(format!(
                "There is no control {id}, neither in the source nor in a case. Look for its name with: doma screen tree"
            )));
        }
        let source = (!places.is_empty()).then(|| places.remove(0));
        let package = source
            .as_deref()
            .map(|source| package_of(&git, &tree, source))
            .transpose()?
            .flatten();
        Ok(Inspected {
            id: id.into(),
            role: control.map(|control| control.role.clone()),
            value: control.and_then(|control| control.value.clone()),
            source,
            also: places,
            key,
            package,
            cases,
        })
    }

    /// Writes a new case into the worktree. An existing one is never replaced.
    pub fn record_case(&self, task: &Task, case: &NewCase) -> Result<PathBuf> {
        let fits = |part: &str| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        };
        if !case.name.contains('.') || !case.name.split('.').all(fits) {
            return Err(Error::refused(format!(
                "\"{}\" can't be the name of a case. Name its folder and what it shows, such as explorer.persistence.",
                case.name
            )));
        }
        let git = self.git(task)?;
        let scratch = self.scratch(&task.task)?;
        let tree = everything(&git, &self.tip(&git, task)?, &scratch.path().join("index"))?;
        let map = map(&git, &tree)?;
        let fixtures = map.cases.fixtures.trim_end_matches('/');
        // The owner's own files must not end up in a test, so it has to start from data that somebody made up.
        if !fits(&case.fixture)
            || git
                .id(&tree, &format!("{fixtures}/{}", case.fixture))?
                .is_none()
        {
            let known = git.list(&tree, fixtures)?;
            let known = known
                .iter()
                .filter_map(|path| path.strip_prefix(fixtures)?.split('/').nth(1));
            return Err(Error::NotFound(format!(
                "There is no fixture {}.{} Record a case on a screen that was made with one.",
                case.fixture,
                did_you_mean(&case.fixture, known)
            )));
        }
        let text = case_text(case)?;
        let path = map.case_file(&case.name);
        write_new(&task.worktree, Path::new(&path), text.as_bytes())?;
        Ok(task.worktree.join(path))
    }
}

fn map(git: &Git, tree: &str) -> Result<Map> {
    match git.file(tree, MAP)? {
        Some(text) => Map::read(&String::from_utf8_lossy(&text)),
        None => Ok(Map::default()),
    }
}

/// `file:line` wherever the ID is written out in Rust code.
fn named_in(git: &Git, tree: &str, id: &str) -> Result<Vec<String>> {
    let quoted = format!("\"{id}\"");
    let args = ["grep", "-n", "-z", "-F", "-e", &quoted, tree, "--"];
    let found = git.call("search the source").args(args).output()?;
    let text = String::from_utf8_lossy(&found.stdout).into_owned();
    let mut places: Vec<String> = text
        .lines()
        .filter_map(|line| {
            let (file, rest) = line.split_once('\0')?;
            let (number, code) = rest.split_once('\0')?;
            if code.trim_start().starts_with("//") {
                return None;
            }
            let (_, file) = file.split_once(':')?;
            file.ends_with(".rs").then(|| format!("{file}:{number}"))
        })
        .collect();
    // Tests name controls too, but they don't make them.
    places.sort_by_key(|place| place.starts_with("tests/") || place.contains("/tests/"));
    Ok(places)
}

/// The package around a file, from the closest manifest above it.
fn package_of(git: &Git, tree: &str, source: &str) -> Result<Option<String>> {
    #[derive(Deserialize)]
    struct Manifest {
        package: Name,
    }
    #[derive(Deserialize)]
    struct Name {
        name: String,
    }
    let file = source.split(':').next().unwrap_or_default();
    for folder in Path::new(file).ancestors().skip(1) {
        let manifest = folder.join("Cargo.toml");
        if let Some(text) = git.file(tree, &manifest.to_string_lossy())?
            && let Ok(manifest) = toml::from_str::<Manifest>(&String::from_utf8_lossy(&text))
        {
            return Ok(Some(manifest.package.name));
        }
    }
    Ok(None)
}

/// Cases that have to do with a control, the closest first: those that name it, those that check its profile key, the
/// one with its name, and then the others in its folder.
fn closest(git: &Git, tree: &str, map: &Map, id: &str, key: Option<&str>) -> Result<Vec<String>> {
    let area = id.split('.').next().unwrap_or_default();
    let mut found = Vec::new();
    for case in cases(git, tree, map)? {
        let text = git
            .file(tree, &map.case_file(&case.name))?
            .unwrap_or_default();
        let value: toml::Value = match toml::from_str(&String::from_utf8_lossy(&text)) {
            Ok(value) => value,
            Err(_) => continue,
        };
        let distance = if names(&value, "id", id) {
            0
        } else if key.is_some_and(|key| names(&value, "key", key) || names(&value, "changed", key))
        {
            1
        } else if case.name == id {
            2
        } else if crate::map::case_in(&case.name, area) {
            3
        } else {
            continue;
        };
        found.push((distance, case.name != id, case.name));
    }
    found.sort();
    Ok(found.into_iter().map(|(_, _, name)| name).collect())
}

/// Whether `field` has this text anywhere inside.
fn names(value: &toml::Value, field: &str, text: &str) -> bool {
    let is = |value: &toml::Value| match value {
        toml::Value::String(string) => string == text,
        toml::Value::Array(list) => list.iter().any(|item| item.as_str() == Some(text)),
        _ => false,
    };
    match value {
        toml::Value::Table(table) => table
            .iter()
            .any(|(name, value)| (name == field && is(value)) || names(value, field, text)),
        toml::Value::Array(list) => list.iter().any(|value| names(value, field, text)),
        _ => false,
    }
}

fn case_text(case: &NewCase) -> Result<String> {
    let mut table = toml::Table::new();
    table.insert("schema".into(), 1.into());
    table.insert("title".into(), case.title.clone().into());
    table.insert("fixture".into(), case.fixture.clone().into());
    let action = |step: &Value| step.get("do").and_then(Value::as_str).map(str::to_string);
    let steps = case
        .steps
        .iter()
        .filter(|step| action(step).is_some_and(|name| STEPS.contains(&name.as_str())));
    let steps: Vec<_> = steps.filter_map(to_toml).collect();
    if steps.is_empty() {
        return Err(Error::refused(
            "Nothing was done on this screen yet, so there is no case to record.",
        ));
    }
    table.insert("step".into(), steps.into());
    let expect: Vec<_> = case
        .expect
        .iter()
        .filter(|step| action(step).is_some())
        .filter_map(to_toml)
        .collect();
    if !expect.is_empty() {
        table.insert("expect".into(), expect.into());
    }
    toml::to_string(&table)
        .map_err(|error| Error::refused(format!("These steps can't be written down: {error}")))
}

/// Without what is empty, and without frame numbers, which differ every time.
fn to_toml(value: &Value) -> Option<toml::Value> {
    Some(match value {
        Value::Null => return None,
        Value::Bool(value) => (*value).into(),
        Value::Number(number) => match number.as_i64() {
            Some(whole) => whole.into(),
            None => number.as_f64()?.into(),
        },
        Value::String(text) => text.clone().into(),
        Value::Array(list) if list.is_empty() => return None,
        Value::Array(list) => list.iter().filter_map(to_toml).collect::<Vec<_>>().into(),
        Value::Object(fields) => {
            let fields = fields.iter().filter(|(name, _)| *name != "seen");
            let table: toml::Table = fields
                .filter_map(|(name, value)| Some((name.clone(), to_toml(value)?)))
                .collect();
            table.into()
        }
    })
}

/// Creates a file below `root` without following any link. An agent can put one anywhere in its worktree, and this
/// program may write where the agent may not.
fn write_new(root: &Path, relative: &Path, content: &[u8]) -> Result<()> {
    let shown = root.join(relative);
    let failed = |error: Errno| match error {
        Errno::EXIST => Error::refused(format!(
            "{} exists already. Choose another name.",
            shown.display()
        )),
        error => Error::writing(&shown)(error.into()),
    };
    let folder_flags = OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::RDONLY;
    let mut folder = open(root, folder_flags, Mode::empty()).map_err(failed)?;
    let parts: Vec<_> = relative.iter().collect();
    let Some((name, folders)) = parts.split_last() else {
        return Ok(());
    };
    for part in folders {
        match mkdirat(&folder, *part, Mode::from_raw_mode(0o755)) {
            Ok(()) | Err(Errno::EXIST) => {}
            Err(error) => return Err(failed(error)),
        }
        folder =
            openat(&folder, *part, folder_flags, Mode::empty()).map_err(|error| match error {
                Errno::NOTDIR | Errno::LOOP => Error::refused(format!(
                    "There is a link or a file in the way of {}.",
                    shown.display()
                )),
                error => failed(error),
            })?;
    }
    let flags = OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::WRONLY;
    let file = openat(&folder, *name, flags, Mode::from_raw_mode(0o644)).map_err(failed)?;
    File::from(file)
        .write_all(content)
        .map_err(Error::writing(&shown))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_case_holds_what_somebody_did() {
        let case = NewCase {
            name: "explorer.keep".into(),
            title: "Keep Sample".into(),
            fixture: "temporary-home".into(),
            steps: vec![
                json!({"do": "run", "command": ["explorer"], "wait-ready": true}),
                json!({"do": "tree", "window": null}),
                json!({"do": "click", "target": {"role": "folder", "name": "Sample", "seen": 12, "at": null}, "held": []}),
            ],
            expect: vec![
                json!({"do": "wait", "target": {"id": "explorer.persistence"}, "until": {"value": "persistent"}, "timeout-ms": 10000}),
            ],
        };
        let text = case_text(&case).unwrap();
        let value: toml::Table = toml::from_str(&text).unwrap();
        let steps = value["step"].as_array().unwrap();
        assert_eq!(steps.len(), 2, "{text}");
        assert_eq!(steps[1]["target"].as_table().unwrap().len(), 2);
        assert_eq!(value["expect"][0]["timeout-ms"].as_integer(), Some(10000));
        assert!(names(&value.into(), "id", "explorer.persistence"));
        assert!(case_text(&NewCase::default()).is_err());
    }

    #[test]
    fn writing_never_follows_a_link() {
        let folder = tempfile::tempdir().unwrap();
        let (root, outside) = (folder.path().join("root"), folder.path().join("outside"));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        std::os::unix::fs::symlink(&outside, root.join("tests")).unwrap();
        let error = write_new(&root, Path::new("tests/x.toml"), b"x").unwrap_err();
        assert!(error.to_string().contains("link"), "{error}");
        assert_eq!(std::fs::read_dir(&outside).unwrap().count(), 0);
        write_new(&root, Path::new("a/b/x.toml"), b"x").unwrap();
        assert!(write_new(&root, Path::new("a/b/x.toml"), b"y").is_err());
        assert_eq!(std::fs::read(root.join("a/b/x.toml")).unwrap(), b"x");
    }

    #[test]
    fn a_control_is_found_anywhere_in_the_tree() {
        let tree = json!({"role": "window", "bounds": {"x": 0}, "children": [
            {"id": "explorer.list", "children": [{"id": "explorer.persistence", "value": "inherited", "source": "apps/explorer/src/view.rs:120"}]},
        ]});
        let tree: Control = serde_json::from_value(tree).unwrap();
        assert_eq!(
            tree.find("explorer.persistence").unwrap().value.as_deref(),
            Some("inherited")
        );
        assert!(tree.find("explorer.gone").is_none());
    }
}
