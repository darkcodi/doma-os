//! What a test did to a profile. Compares the TOML files themselves and doesn't use Doma's own profile library: that
//! is part of what is being tested.

use crate::error::{Error, Result};
use crate::files::{Contents, read_below};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// Every file of a profile at one moment, without its Git folder.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ProfileFiles(Contents);

/// One setting that is different.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct ProfileDifference {
    /// `doma.toml`, or another file of the profile.
    pub file: String,
    /// `keep.folders`. Empty for files that aren't TOML.
    pub key: String,
    /// `null` if it wasn't there.
    pub before: Value,
    pub after: Value,
}

/// What `doma screen diff --profile` prints.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct ProfileChanges {
    /// As `diff -u` shows it.
    pub diff: String,
    pub differences: Vec<ProfileDifference>,
}

impl ProfileFiles {
    /// Reads the profile in this folder.
    pub fn read(folder: &Path) -> Result<ProfileFiles> {
        read_below(folder, Path::new("")).map(ProfileFiles)
    }

    /// Reads a profile in a home folder that a hostile program may have prepared.
    pub fn read_in(home: &Path, relative: &Path) -> Result<ProfileFiles> {
        read_below(home, relative).map(ProfileFiles)
    }

    /// Every file, relative to the profile and in alphabetical order.
    pub fn paths(&self) -> impl Iterator<Item = &str> {
        self.0.keys().map(String::as_str)
    }

    /// What is in a file. For a link, `-> ` and where it leads.
    pub fn bytes(&self, path: &str) -> Option<&[u8]> {
        self.0.get(path).map(Vec::as_slice)
    }

    /// Every setting in one TOML file by its dotted key. Lists count as one setting.
    fn settings(&self, path: &str) -> Result<BTreeMap<String, Value>> {
        let Some(bytes) = self.0.get(path) else {
            return Ok(BTreeMap::new());
        };
        let text = String::from_utf8_lossy(bytes);
        let table: toml::Table = toml::from_str(&text)
            .map_err(|e| Error::refused(crate::case::toml_problem(Path::new(path), &text, &e)))?;
        let mut found = BTreeMap::new();
        collect(&table, "", &mut found);
        Ok(found)
    }

    /// The value of a setting for one computer: lists add up, everything else is replaced by the computer's own.
    pub fn value(&self, key: &str, computer: Option<&str>) -> Result<Option<Value>> {
        let key = canonical_key(key)?;
        let own = computer.map(|name| format!("hosts/{name}/"));
        let mut value: Option<Value> = None;
        for shared in [true, false] {
            for path in self.toml_files() {
                let counts = match (&own, path.starts_with("hosts/")) {
                    (_, false) => shared,
                    (Some(own), true) => !shared && path.starts_with(own.as_str()),
                    (None, true) => false,
                };
                if !counts {
                    continue;
                }
                let Some(found) = self.settings(path)?.remove(&key) else {
                    continue;
                };
                value = Some(match (value, found) {
                    (Some(Value::Array(mut all)), Value::Array(more)) => {
                        all.extend(more);
                        Value::Array(all)
                    }
                    (_, found) => found,
                });
            }
        }
        Ok(value)
    }

    fn toml_files(&self) -> impl Iterator<Item = &str> {
        self.paths().filter(|path| path.ends_with(".toml"))
    }

    /// Everything that is different in `after`.
    pub fn changes(&self, after: &ProfileFiles) -> Result<ProfileChanges> {
        let mut changes = ProfileChanges::default();
        let paths: BTreeSet<&str> = self.paths().chain(after.paths()).collect();
        for path in paths {
            let (old, new) = (self.bytes(path), after.bytes(path));
            if old == new {
                continue;
            }
            if path.ends_with(".toml") {
                let (before, now) = (self.settings(path)?, after.settings(path)?);
                let keys: BTreeSet<&String> = before.keys().chain(now.keys()).collect();
                for key in keys {
                    if before.get(key) != now.get(key) {
                        changes.differences.push(ProfileDifference {
                            file: path.into(),
                            key: key.clone(),
                            before: before.get(key).cloned().unwrap_or(Value::Null),
                            after: now.get(key).cloned().unwrap_or(Value::Null),
                        });
                    }
                }
            } else {
                let size = |bytes: Option<&[u8]>| {
                    bytes.map_or(Value::Null, |b| format!("{} bytes", b.len()).into())
                };
                changes.differences.push(ProfileDifference {
                    file: path.into(),
                    key: String::new(),
                    before: size(old),
                    after: size(new),
                });
            }
            changes.diff.push_str(&unified(path, old, new));
        }
        Ok(changes)
    }
}

fn collect(table: &toml::Table, prefix: &str, found: &mut BTreeMap<String, Value>) {
    for (name, value) in table {
        let key = format!("{prefix}{}", quoted(name));
        match value {
            toml::Value::Table(inner) if !inner.is_empty() => {
                collect(inner, &format!("{key}."), found);
            }
            value => {
                found.insert(key, to_json(value));
            }
        }
    }
}

pub(crate) fn to_json(value: &toml::Value) -> Value {
    match value {
        toml::Value::String(text) => text.clone().into(),
        toml::Value::Integer(number) => (*number).into(),
        toml::Value::Float(number) => (*number).into(),
        toml::Value::Boolean(on) => (*on).into(),
        toml::Value::Datetime(time) => time.to_string().into(),
        toml::Value::Array(items) => items.iter().map(to_json).collect(),
        toml::Value::Table(table) => table
            .iter()
            .map(|(key, value)| (key.clone(), to_json(value)))
            .collect::<serde_json::Map<_, _>>()
            .into(),
    }
}

/// A name as TOML writes it in a dotted key.
fn quoted(name: &str) -> String {
    let bare = !name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    if bare {
        name.into()
    } else {
        Value::from(name).to_string()
    }
}

/// Writes a dotted key the one way we compare it: `files."~/test.txt".include`.
pub(crate) fn canonical_key(key: &str) -> Result<String> {
    let wrong = || Error::refused(format!("\"{key}\" isn't a key such as keep.folders."));
    let table: toml::Table = toml::from_str(&format!("{key} = 0")).map_err(|_| wrong())?;
    let mut found = BTreeMap::new();
    collect(&table, "", &mut found);
    match found.len() {
        1 => found.into_keys().next().ok_or_else(wrong),
        _ => Err(wrong()),
    }
}

/// What a list of changes names: a setting, or a file that has none, such as `assets/harbor.jpg`.
pub(crate) fn changed_name(name: &str) -> Result<String> {
    let path = Path::new(name);
    let below = path
        .components()
        .all(|part| matches!(part, std::path::Component::Normal(_)));
    match canonical_key(name) {
        Err(_) if below && name.contains('/') && !name.starts_with('~') => Ok(name.into()),
        key => key,
    }
}

/// A short unified diff of one file. Profiles are small, so the plain way of finding it is fast enough.
fn unified(path: &str, old: Option<&[u8]>, new: Option<&[u8]>) -> String {
    let text = |bytes: Option<&[u8]>| match bytes {
        None => Some(String::new()),
        Some(bytes) => String::from_utf8(bytes.to_vec()).ok(),
    };
    let from = old.map_or("/dev/null".into(), |_| format!("a/{path}"));
    let to = new.map_or("/dev/null".into(), |_| format!("b/{path}"));
    let (Some(before), Some(after)) = (text(old), text(new)) else {
        return format!("Binary files {from} and {to} differ\n");
    };
    let a: Vec<&str> = before.lines().collect();
    let b: Vec<&str> = after.lines().collect();
    let script = edits(&a, &b);
    const AROUND: usize = 3;
    let near = |at: usize| {
        script[at.saturating_sub(AROUND)..(at + AROUND + 1).min(script.len())]
            .iter()
            .any(|(sign, _)| *sign != ' ')
    };
    let mut out = format!("--- {from}\n+++ {to}\n");
    let (mut line_a, mut line_b) = (0, 0);
    let mut at = 0;
    while at < script.len() {
        if !near(at) {
            line_a += 1;
            line_b += 1;
            at += 1;
            continue;
        }
        let end = (at..script.len())
            .find(|i| !near(*i))
            .unwrap_or(script.len());
        let hunk = &script[at..end];
        let count = |without: char| hunk.iter().filter(|(sign, _)| *sign != without).count();
        let (in_a, in_b) = (count('+'), count('-'));
        // Diff counts lines from 1, and from 0 where there are none.
        let start = |before: usize, lines: usize| if lines == 0 { before } else { before + 1 };
        out.push_str(&format!(
            "@@ -{},{in_a} +{},{in_b} @@\n",
            start(line_a, in_a),
            start(line_b, in_b)
        ));
        for (sign, line) in hunk {
            out.push(*sign);
            out.push_str(line);
            out.push('\n');
        }
        line_a += in_a;
        line_b += in_b;
        at = end;
    }
    out
}

/// Lines with ` `, `-` or `+`, through the longest common subsequence.
fn edits<'a>(a: &[&'a str], b: &[&'a str]) -> Vec<(char, &'a str)> {
    let start = a.iter().zip(b).take_while(|(x, y)| x == y).count();
    let end = a[start..]
        .iter()
        .rev()
        .zip(b[start..].iter().rev())
        .take_while(|(x, y)| x == y)
        .count();
    let (x, y) = (&a[start..a.len() - end], &b[start..b.len() - end]);
    let mut script: Vec<(char, &str)> = a[..start].iter().map(|l| (' ', *l)).collect();
    if x.len().saturating_mul(y.len()) > 4_000_000 {
        // Nobody reads a diff of thousands of lines, so it needn't be the shortest one.
        script.extend(x.iter().map(|l| ('-', *l)));
        script.extend(y.iter().map(|l| ('+', *l)));
    } else {
        let width = y.len() + 1;
        let mut longest = vec![0u32; (x.len() + 1) * width];
        for i in (0..x.len()).rev() {
            for j in (0..y.len()).rev() {
                longest[i * width + j] = if x[i] == y[j] {
                    longest[(i + 1) * width + j + 1] + 1
                } else {
                    longest[(i + 1) * width + j].max(longest[i * width + j + 1])
                };
            }
        }
        let (mut i, mut j) = (0, 0);
        while i < x.len() || j < y.len() {
            if i < x.len() && j < y.len() && x[i] == y[j] {
                script.push((' ', x[i]));
                (i, j) = (i + 1, j + 1);
            } else if j == y.len()
                || (i < x.len() && longest[(i + 1) * width + j] >= longest[i * width + j + 1])
            {
                script.push(('-', x[i]));
                i += 1;
            } else {
                script.push(('+', y[j]));
                j += 1;
            }
        }
    }
    script.extend(a[a.len() - end..].iter().map(|l| (' ', *l)));
    script
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn files(list: &[(&str, &str)]) -> ProfileFiles {
        ProfileFiles(
            list.iter()
                .map(|(path, text)| ((*path).to_owned(), text.as_bytes().to_vec()))
                .collect(),
        )
    }

    #[test]
    fn a_new_rule_is_one_difference() {
        let before = files(&[("doma.toml", "schema = 1\nname = \"Test\"\n")]);
        let after = files(&[(
            "doma.toml",
            "schema = 1\nname = \"Test\"\n\n[keep]\nfolders = [\n  \"~/Sample\",\n]\n",
        )]);
        let changes = before.changes(&after).unwrap();
        assert_eq!(
            changes.differences,
            [ProfileDifference {
                file: "doma.toml".into(),
                key: "keep.folders".into(),
                before: Value::Null,
                after: json!(["~/Sample"]),
            }]
        );
        assert_eq!(
            changes.diff,
            "--- a/doma.toml\n+++ b/doma.toml\n@@ -1,2 +1,7 @@\n schema = 1\n name = \"Test\"\n+\n+[keep]\n+folders = [\n+  \"~/Sample\",\n+]\n"
        );
        assert_eq!(after.changes(&after).unwrap(), ProfileChanges::default());
    }

    #[test]
    fn comments_and_order_are_in_the_diff_and_no_difference() {
        let before = files(&[("doma.toml", "a = 1\nb = 2\n")]);
        let after = files(&[("doma.toml", "# mine\nb = 2\na = 1\n")]);
        let changes = before.changes(&after).unwrap();
        assert_eq!(changes.differences, []);
        assert!(changes.diff.contains("+# mine"));
    }

    #[test]
    fn a_computer_adds_to_lists_and_replaces_the_rest() {
        let profile = files(&[
            (
                "doma.toml",
                "[software]\napps = [\"firefox\"]\n[appearance]\nwallpaper = \"a\"\n",
            ),
            (
                "hosts/desktop/doma.toml",
                "[software]\napps = [\"blender\"]\n",
            ),
            (
                "hosts/thinkpad/doma.toml",
                "[appearance]\nwallpaper = \"b\"\n",
            ),
        ]);
        let value = |key, computer| profile.value(key, computer).unwrap();
        assert_eq!(
            value("software.apps", Some("desktop")),
            Some(json!(["firefox", "blender"]))
        );
        assert_eq!(
            value("software.apps", Some("thinkpad")),
            Some(json!(["firefox"]))
        );
        assert_eq!(
            value("appearance.wallpaper", Some("thinkpad")),
            Some(json!("b"))
        );
        assert_eq!(value("appearance.wallpaper", None), Some(json!("a")));
        assert_eq!(value("keep.folders", None), None);
    }

    #[test]
    fn keys_with_paths_in_them() {
        assert_eq!(
            canonical_key("files.'~/test.txt'.include").unwrap(),
            "files.\"~/test.txt\".include"
        );
        assert!(canonical_key("a = 1\nb").is_err());
        assert!(canonical_key("").is_err());
        for (name, is) in [
            ("files.'~/a.b'.include", "files.\"~/a.b\".include"),
            ("assets/harbor.jpg", "assets/harbor.jpg"),
        ] {
            assert_eq!(changed_name(name).unwrap(), is);
        }
        for wrong in ["../x", "/etc/passwd", "~/Sample", "a = 1", ""] {
            assert!(changed_name(wrong).is_err(), "{wrong}");
        }
        let profile = files(&[(
            "doma.toml",
            "[files]\n\"~/test.txt\" = { include = true }\n",
        )]);
        let value = profile.value("files.\"~/test.txt\".include", None).unwrap();
        assert_eq!(value, Some(json!(true)));
    }

    #[test]
    fn a_broken_profile_is_named_with_its_line() {
        let before = files(&[("doma.toml", "a = 1\n")]);
        let after = files(&[("doma.toml", "a = 1\nb = \n")]);
        let error = before.changes(&after).unwrap_err().to_string();
        assert!(error.starts_with("doma.toml:2: "), "{error}");
    }

    #[test]
    fn new_and_removed_files() {
        let before = files(&[("assets/a.jpg", "12345")]);
        let after = files(&[("assets/b.jpg", "123")]);
        let changes = before.changes(&after).unwrap();
        assert_eq!(changes.differences.len(), 2);
        assert_eq!(changes.differences[0].before, json!("5 bytes"));
        assert_eq!(changes.differences[1].after, json!("3 bytes"));
    }

    #[test]
    fn distant_changes_are_separate_hunks() {
        let lines = |n: std::ops::Range<u32>| n.map(|i| format!("k{i} = 1\n")).collect::<String>();
        let before = files(&[("doma.toml", &lines(0..30))]);
        let after = files(&[(
            "doma.toml",
            &lines(0..30)
                .replace("k2 = 1", "k2 = 2")
                .replace("k25 = 1", "k25 = 2"),
        )]);
        let diff = before.changes(&after).unwrap().diff;
        assert_eq!(diff.matches("@@ -").count(), 2);
        assert!(diff.contains("@@ -23,7 +23,7 @@"), "{diff}");
    }
}
