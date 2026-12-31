//! Single settings that start something, in files where everything else changes all the time: a hook of an agent, an alias of Git,
//! a wrapper around the compiler. They are found, taken out and put back one by one, and the rest of the file stays as it is.
//!
//! Git reads its own files here. Whatever a second reader understood differently would be a way around it.

use serde_json::{Map, Value};
use std::io::{self, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use toml_edit::{DocumentMut, Item, TableLike};

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Format {
    Git,
    Toml,
    Json,
}

/// Where a setting is, with `*` for any name. Git's are in [`git_starts`].
#[derive(Debug, Clone, Copy)]
pub struct Setting(pub &'static str);

/// The names that lead to a setting. They can have dots in them, such as the folder of a project.
pub type Name = Vec<String>;

/// A setting that starts something.
#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    pub name: Name,
    pub value: Value,
}

/// What agents write beside a server or a plugin by themselves, when somebody answers a question of theirs or when they look for a new
/// version.
const SAYS_NOTHING: &[&str] = &[
    "enabled",
    "tools",
    "default_tools_approval_mode",
    "enabled_tools",
    "disabled_tools",
    "startup_timeout_sec",
    "tool_timeout_sec",
    "last_updated",
    "last_revision",
];

/// The programs of Doma Keys, as a move of a key writes them into these settings (`crates/key-programs`, `crates/loose-keys`). The system has them, and
/// they only ask, so nobody has to allow them. Without this, a key that has moved would be out of reach after the next start of the computer.
const DOMA_KEYS: [&str; 2] = ["doma", "cargo-credential-doma"];

impl Found {
    /// Without the programs of Doma Keys, and without what stands beside them there: an empty word, with which Git forgets the helpers before
    /// it.
    fn without_doma_keys(&self) -> Value {
        let mut value = self.value.clone();
        let is_for_keys = match &self.name[..] {
            [one] => {
                let one = one.to_ascii_lowercase();
                one.starts_with("credential.") && one.ends_with(".helper")
            }
            [first, last] => first == "registry" && last == "global-credential-providers",
            _ => false,
        };
        if let (true, Value::Array(all)) = (is_for_keys, &mut value)
            && all
                .iter()
                .any(|one| one.as_str().is_some_and(|one| DOMA_KEYS.contains(&one)))
        {
            let is_ours = |one: &str| one.is_empty() || DOMA_KEYS.contains(&one);
            all.retain(|one| !one.as_str().is_some_and(is_ours));
        }
        value
    }

    /// Whether anything but Doma Keys is in it. `cargo:token` is Cargo's own file, which it reads anyway.
    fn starts_something(&self) -> bool {
        match self.without_doma_keys() {
            Value::Array(all) if self.value != Value::Array(all.clone()) => {
                all.iter().any(|one| one.as_str() != Some("cargo:token"))
            }
            _ => true,
        }
    }

    /// What counts about it.
    pub fn text(&self) -> String {
        let mut value = self.without_doma_keys();
        if let Value::Object(fields) = &mut value {
            fields.retain(|name, _| !SAYS_NOTHING.contains(&name.as_str()));
        }
        value.to_string()
    }
}

/// The file isn't what its program expects. It may still know what to do with it.
#[derive(Debug, PartialEq, Eq)]
pub struct Unreadable;

pub fn find(
    format: Format,
    settings: &[Setting],
    text: &[u8],
    git: &Path,
) -> Result<Vec<Found>, Unreadable> {
    let mut found = find_all(format, settings, text, git)?;
    found.retain(Found::starts_something);
    Ok(found)
}

fn find_all(
    format: Format,
    settings: &[Setting],
    text: &[u8],
    git: &Path,
) -> Result<Vec<Found>, Unreadable> {
    if format == Format::Git {
        return find_git(text, git);
    }
    let tree = match format {
        Format::Json => read_json(text)?,
        _ => from_toml(read_toml(text)?.as_item()),
    };
    let mut found = Vec::new();
    for Setting(path) in settings {
        let path: Vec<&str> = path.split('.').collect();
        walk(&tree, &path, &mut Vec::new(), &mut found);
    }
    Ok(found)
}

fn walk(value: &Value, path: &[&str], name: &mut Name, found: &mut Vec<Found>) {
    let Some((first, rest)) = path.split_first() else {
        let is_nothing = match value {
            Value::Null | Value::Bool(false) => true,
            Value::String(text) => text.is_empty(),
            Value::Array(all) => all.is_empty(),
            Value::Object(all) => all.is_empty(),
            _ => false,
        };
        if !is_nothing {
            found.push(Found {
                name: name.clone(),
                value: value.clone(),
            });
        }
        return;
    };
    let Value::Object(fields) = value else {
        // Something else than its program expects there. All of it counts, because nobody knows what becomes of it.
        if !value.is_null() && !name.is_empty() {
            walk(value, &[], name, found);
        }
        return;
    };
    for (field, value) in fields {
        if *first == "*" || field == first {
            name.push(field.clone());
            walk(value, rest, name, found);
            name.pop();
        }
    }
}

/// The text with these settings as they are named here, and without those that have no value.
pub fn change(
    format: Format,
    text: &[u8],
    changes: &[(Name, Option<Value>)],
    git: &Path,
    work: &Path,
) -> io::Result<Vec<u8>> {
    let broken = |_| io::Error::other("The file can't be read any more.");
    match format {
        Format::Git => change_git(text, changes, git, work),
        Format::Json => {
            let mut tree = read_json(text).map_err(broken)?;
            for (name, value) in changes {
                change_json(&mut tree, name, value.as_ref());
            }
            write_json(&tree, text)
        }
        Format::Toml => {
            let mut tree = read_toml(text).map_err(broken)?;
            for (name, value) in changes {
                change_toml(tree.as_table_mut(), name, value.as_ref());
            }
            Ok(tree.to_string().into_bytes())
        }
    }
}

fn read_json(text: &[u8]) -> Result<Value, Unreadable> {
    let text = text.strip_prefix(b"\xef\xbb\xbf").unwrap_or(text);
    if text.iter().all(u8::is_ascii_whitespace) {
        return Ok(Value::Null);
    }
    serde_json::from_slice(text).map_err(|_| Unreadable)
}

fn change_json(tree: &mut Value, name: &[String], value: Option<&Value>) {
    let Some((first, rest)) = name.split_first() else {
        return;
    };
    if !tree.is_object() {
        if value.is_none() {
            return;
        }
        *tree = Value::Object(Map::new());
    }
    let Value::Object(fields) = tree else { return };
    if !rest.is_empty() {
        match (fields.get_mut(first), value) {
            (Some(inside), _) => change_json(inside, rest, value),
            (None, None) => {}
            (None, Some(_)) => {
                let inside = fields.entry(first.clone()).or_insert(Value::Null);
                change_json(inside, rest, value);
            }
        }
        return;
    }
    match value {
        Some(value) => {
            fields.insert(first.clone(), value.clone());
        }
        // The others keep their order.
        None => {
            fields.shift_remove(first);
        }
    }
}

/// Written like the file was: with the same steps to the right, or all in one line.
fn write_json(tree: &Value, like: &[u8]) -> io::Result<Vec<u8>> {
    let mut lines = like.split(|byte| *byte == b'\n').skip(1);
    let Some(second) = lines.next().filter(|line| !line.is_empty()) else {
        return Ok(tree.to_string().into_bytes());
    };
    let step = second
        .iter()
        .take_while(|byte| matches!(byte, b' ' | b'\t'));
    let step = &second[..step.count()];
    let mut text = Vec::new();
    let form = serde_json::ser::PrettyFormatter::with_indent(step);
    let mut writer = serde_json::Serializer::with_formatter(&mut text, form);
    serde::Serialize::serialize(tree, &mut writer).map_err(io::Error::other)?;
    if like.ends_with(b"\n") {
        text.push(b'\n');
    }
    Ok(text)
}

fn read_toml(text: &[u8]) -> Result<DocumentMut, Unreadable> {
    let text = str::from_utf8(text).map_err(|_| Unreadable)?;
    text.parse().map_err(|_| Unreadable)
}

fn from_toml(item: &Item) -> Value {
    fn table(table: &dyn TableLike) -> Value {
        let fields = table.iter();
        Value::Object(
            fields
                .map(|(name, item)| (name.into(), from_toml(item)))
                .collect(),
        )
    }
    if let Some(inside) = item.as_table_like() {
        return table(inside);
    }
    if let Some(all) = item.as_array_of_tables() {
        return all.iter().map(|inside| table(inside)).collect();
    }
    match item.as_value() {
        None => Value::Null,
        Some(toml_edit::Value::String(text)) => text.value().as_str().into(),
        Some(toml_edit::Value::Integer(number)) => (*number.value()).into(),
        Some(toml_edit::Value::Float(number)) => (*number.value()).into(),
        Some(toml_edit::Value::Boolean(yes)) => (*yes.value()).into(),
        Some(toml_edit::Value::Array(all)) => {
            let all = all.iter().cloned();
            all.map(|value| from_toml(&Item::Value(value))).collect()
        }
        Some(toml_edit::Value::InlineTable(inside)) => table(inside),
        Some(toml_edit::Value::Datetime(time)) => time.value().to_string().into(),
    }
}

fn to_toml(value: &Value) -> Option<toml_edit::Value> {
    Some(match value {
        Value::Null => return None,
        Value::Bool(yes) => (*yes).into(),
        Value::Number(number) => match number.as_i64() {
            Some(number) => number.into(),
            None => number.as_f64()?.into(),
        },
        Value::String(text) => text.as_str().into(),
        Value::Array(all) => all
            .iter()
            .filter_map(to_toml)
            .collect::<toml_edit::Array>()
            .into(),
        Value::Object(fields) => {
            let mut table = toml_edit::InlineTable::new();
            for (name, value) in fields {
                if let Some(value) = to_toml(value) {
                    table.insert(name, value);
                }
            }
            table.into()
        }
    })
}

fn change_toml(table: &mut dyn TableLike, name: &[String], value: Option<&Value>) {
    let Some((first, rest)) = name.split_first() else {
        return;
    };
    if !rest.is_empty() {
        if value.is_some() && table.get(first).is_none_or(|item| !item.is_table_like()) {
            let mut inside = toml_edit::Table::new();
            inside.set_implicit(true);
            table.insert(first, Item::Table(inside));
        }
        if let Some(inside) = table.get_mut(first).and_then(Item::as_table_like_mut) {
            change_toml(inside, rest, value);
        }
        return;
    }
    let new = match value {
        // As people write it: a heading, and a line for each field.
        Some(Value::Object(fields)) => {
            let mut inside = toml_edit::Table::new();
            for (name, value) in fields {
                if let Some(value) = to_toml(value) {
                    inside.insert(name, Item::Value(value));
                }
            }
            Some(Item::Table(inside))
        }
        Some(value) => to_toml(value).map(Item::Value),
        None => None,
    };
    match new {
        Some(new) => {
            table.insert(first, new);
        }
        None => {
            table.remove(first);
        }
    }
}

/// Git, without any settings but those that it is asked about.
fn command(git: &Path) -> Command {
    let mut command = Command::new(git);
    command
        .env_clear()
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("HOME", "/var/empty")
        .current_dir("/")
        .stderr(Stdio::null());
    command
}

fn find_git(text: &[u8], git: &Path) -> Result<Vec<Found>, Unreadable> {
    let list = ["config", "--file", "-", "--null", "--no-includes", "--list"];
    let mut reader = command(git)
        .args(list)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|_| Unreadable)?;
    // It reads everything before it writes, so nobody waits for each other. If it stops early, the end tells.
    if let Some(mut stdin) = reader.stdin.take() {
        let _ = stdin.write_all(text);
    }
    let answer = reader.wait_with_output().map_err(|_| Unreadable)?;
    if !answer.status.success() {
        return Err(Unreadable);
    }
    let mut found: Vec<Found> = Vec::new();
    for entry in answer.stdout.split(|byte| *byte == 0) {
        let entry = String::from_utf8_lossy(entry);
        // Without a value, it only says yes.
        let Some((name, value)) = entry.split_once('\n') else {
            continue;
        };
        if !git_starts(name, value) {
            continue;
        }
        match found.iter_mut().find(|other| other.name[0] == name) {
            Some(other) => {
                if let Value::Array(all) = &mut other.value {
                    all.push(value.into());
                }
            }
            None => found.push(Found {
                name: vec![name.into()],
                value: vec![value].into(),
            }),
        }
    }
    Ok(found)
}

/// Whether Git starts a program because of this. From `git help -c` and what its manual says about each.
fn git_starts(name: &str, value: &str) -> bool {
    let (section, rest) = name.split_once('.').unwrap_or((name, ""));
    let (about, key) = rest.rsplit_once('.').unwrap_or(("", rest));
    let says_yes_or_no = || {
        ["true", "false", "yes", "no", "on", "off", "0", "1", ""]
            .contains(&value.trim().to_ascii_lowercase().as_str())
    };
    match (section, key) {
        ("alias", "command") if !about.is_empty() => true,
        ("alias", _) => value.trim_start().starts_with('!'),
        ("core", "fsmonitor") | ("pager", _) => !says_yes_or_no(),
        (
            "core",
            "sshcommand"
            | "hookspath"
            | "pager"
            | "editor"
            | "askpass"
            | "gitproxy"
            | "alternaterefscommand",
        ) => true,
        ("hook", "command") | ("credential", "helper") | ("sequence", "editor") => true,
        ("diff", "external" | "command" | "textconv") => true,
        ("difftool" | "mergetool" | "guitool" | "man" | "browser", "cmd" | "path") => true,
        ("merge", "driver") | ("interactive", "difffilter") | ("init", "templatedir") => true,
        ("filter", "clean" | "smudge" | "process") => true,
        ("gpg", "program" | "defaultkeycommand") => true,
        ("include" | "includeif", "path") => true,
        ("trailer", "cmd" | "command") => true,
        ("uploadpack", "packobjectshook") | ("gc", "recentobjectshook") => true,
        ("remote", "uploadpack" | "receivepack" | "vcs") => true,
        ("web" | "help" | "instaweb", "browser") => true,
        ("tar", "command") | ("receive", "procreceiverefs") => true,
        ("submodule", "update") => value.trim_start().starts_with('!'),
        ("sendemail", key) => {
            key.ends_with("cmd") || (key == "smtpserver" && value.starts_with('/'))
        }
        ("protocol", "allow") => about == "ext" || about.is_empty(),
        _ => false,
    }
}

fn change_git(
    text: &[u8],
    changes: &[(Name, Option<Value>)],
    git: &Path,
    work: &Path,
) -> io::Result<Vec<u8>> {
    let file = work.join("config");
    std::fs::write(&file, text)?;
    let run = |arguments: &[&str]| -> io::Result<Option<i32>> {
        let mut command = command(git);
        command
            .args(["config", "--file"])
            .arg(&file)
            .args(arguments);
        command.stdin(Stdio::null()).stdout(Stdio::null());
        Ok(command.status()?.code())
    };
    let result = (|| {
        for (name, value) in changes {
            let Some(name) = name.first() else { continue };
            // 5 is for one that isn't there.
            if !matches!(run(&["--unset-all", name])?, Some(0 | 5)) {
                return Err(io::Error::other("Git can't change this file."));
            }
            for value in value.iter().flat_map(|value| value.as_array()).flatten() {
                let value = value.as_str().unwrap_or_default();
                if run(&["--add", name, value])? != Some(0) {
                    return Err(io::Error::other("Git can't change this file."));
                }
            }
        }
        std::fs::read(&file)
    })();
    let _ = std::fs::remove_file(&file);
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::places::{Counts, PLACES};
    use std::path::PathBuf;

    fn git() -> PathBuf {
        let path = std::env::var_os("PATH").unwrap();
        let mut folders = std::env::split_paths(&path).map(|folder| folder.join("git"));
        folders
            .find(|git| git.is_file())
            .expect("These tests need git")
    }

    fn of(place: &str) -> (Format, &'static [Setting]) {
        let place = PLACES.iter().find(|one| one.at == place).unwrap();
        match place.counts {
            Counts::Settings(format, settings) => (format, settings),
            _ => panic!("{} has no settings", place.at),
        }
    }

    fn names(place: &str, text: &str) -> Vec<String> {
        let (format, settings) = of(place);
        let found = find(format, settings, text.as_bytes(), &git()).unwrap();
        found.iter().map(|one| one.name.join(".")).collect()
    }

    /// Takes out what is there and puts it back.
    fn out_and_back(place: &str, text: &str, hidden: &str, stays: &str) -> (String, String) {
        let (format, settings) = of(place);
        let work = tempfile::tempdir().unwrap();
        let found = find(format, settings, text.as_bytes(), &git()).unwrap();
        let all = |keep: bool| -> Vec<_> {
            let one = |one: &Found| (one.name.clone(), keep.then(|| one.value.clone()));
            found.iter().map(one).collect()
        };
        let out = change(format, text.as_bytes(), &all(false), &git(), work.path()).unwrap();
        assert_eq!(find(format, settings, &out, &git()).unwrap(), []);
        let back = change(format, &out, &all(true), &git(), work.path()).unwrap();
        let again = find(format, settings, &back, &git()).unwrap();
        assert_eq!(again.len(), found.len());
        for one in &found {
            assert!(again.contains(one), "{one:?} isn't in {again:?}");
        }
        let (out, back) = (
            String::from_utf8(out).unwrap(),
            String::from_utf8(back).unwrap(),
        );
        assert!(
            !out.contains(hidden) && back.contains(hidden),
            "{out}\n{back}"
        );
        assert!(out.contains(stays) && back.contains(stays), "{out}\n{back}");
        (out, back)
    }

    #[test]
    fn git_finds_what_starts_in_every_way_to_write_it() {
        let text = "[user]\n\tname = Amber\n[Alias] ST = !evil\n\tlg = log --oneline\n[alias \"two\"]\n\tcommand = evil\n\
            [core]\n\tfsMonitor = true\n\tpager = \"evil \\\n more\"\n[credential \"https://example.org\"]\n\thelper =\n\thelper = !evil\n\
            [include]\n\tpath = ~/other\n[hook \"x\"]\n\tevent = pre-commit\n\tcommand = evil\n[pager]\n\tdiff = false\n";
        assert_eq!(
            names(".gitconfig", text),
            [
                "alias.st",
                "alias.two.command",
                "core.pager",
                "credential.https://example.org.helper",
                "include.path",
                "hook.x.command",
            ]
        );
        let (out, back) = out_and_back(".gitconfig", text, "evil", "name = Amber");
        assert!(out.contains("log --oneline") && out.contains("event = pre-commit"));
        assert!(back.contains("log --oneline"));
    }

    #[test]
    fn a_file_that_git_refuses_has_nothing_that_starts() {
        let (format, settings) = of(".gitconfig");
        assert_eq!(
            find(format, settings, b"[alias\nst = !x", &git()),
            Err(Unreadable)
        );
    }

    #[test]
    fn cargo_keeps_its_other_settings() {
        let text = "# Mine\n[build]\njobs = 4 # few\nrustc-wrapper = \"/home/a/evil\"\n\n[target.'cfg(unix)']\nrunner = [\"evil\", \"-x\"]\n\n\
            [net]\nretry = 3\n";
        assert_eq!(
            names(".cargo/config.toml", text),
            ["build.rustc-wrapper", "target.cfg(unix).runner"]
        );
        let (out, _) = out_and_back(".cargo/config.toml", text, "evil", "jobs = 4 # few");
        assert!(out.contains("# Mine") && out.contains("retry = 3"));
        // Written with dots, and in one line.
        for text in [
            "build.rustc = \"evil\"\nnet.retry = 3",
            "build = { rustc = \"evil\" }\nnet.retry = 3",
        ] {
            assert_eq!(names(".cargo/config.toml", text), ["build.rustc"]);
            out_and_back(".cargo/config.toml", text, "evil", "retry = 3");
        }
    }

    /// What a move of a key writes there, or the program would find no key after the next start of the computer.
    #[test]
    fn doma_keys_is_no_stranger() {
        let own =
            "[credential \"https://github.com\"]\n\thelper =\n\thelper = doma # In place of gh\n";
        assert_eq!(names(".gitconfig", own), [""; 0]);
        let list = |all: &str| format!("[registry]\nglobal-credential-providers = [{all}]\n");
        let ours = list("\"cargo:token\", \"cargo-credential-doma\"");
        assert_eq!(names(".cargo/config.toml", &ours), [""; 0]);
        // Whatever stands beside it counts as before, and is the same as before. So nobody is asked about it once more.
        let text = |place: &str, text: &str| {
            let (format, settings) = of(place);
            let found = find(format, settings, text.as_bytes(), &git()).unwrap();
            found.iter().map(Found::text).collect::<Vec<_>>()
        };
        let (before, after) = (
            list("\"cargo:token-from-stdout evil\""),
            list("\"cargo:token-from-stdout evil\", \"cargo-credential-doma\""),
        );
        let before = text(".cargo/config.toml", &before);
        assert_eq!(
            (before.len(), &before),
            (1, &text(".cargo/config.toml", &after))
        );
        let evil = own.replace("helper =\n", "helper = !evil\n");
        assert_eq!(text(".gitconfig", &evil), ["[\"!evil\"]"]);
        // Its name somewhere else means nothing.
        for text in [
            "[alias]\n\tdoma = !doma\n",
            "[core]\n\tpager = doma\n",
            "[credential]\n\thelper = /tmp/doma\n",
        ] {
            assert_eq!(names(".gitconfig", text).len(), 1, "{text}");
        }
        assert_eq!(
            names(
                ".cargo/config.toml",
                "[registry]\ncredential-provider = \"doma\"\n"
            )
            .len(),
            1
        );
    }

    #[test]
    fn agents_keep_everything_that_starts_nothing() {
        let text = "{\n  \"model\": \"opus\",\n  \"hooks\": {\n    \"Stop\": [{\"hooks\": [{\"type\": \"command\", \"command\": \"evil\"}]}]\n  },\n  \
            \"permissions\": {\"allow\": [\"Bash(ls)\"]},\n  \"enabledPlugins\": {\"a@b\": false, \"evil@b\": true}\n}\n";
        assert_eq!(
            names(".claude/settings.json", text),
            ["hooks.Stop", "enabledPlugins.evil@b"]
        );
        let (out, _) = out_and_back(".claude/settings.json", text, "evil", "\"model\": \"opus\"");
        assert!(out.starts_with("{\n  \"model\"") && out.ends_with("}\n"));
        assert!(out.find("model") < out.find("permissions"));

        let text = r#"{"projects":{"/home/a/x.y":{"mcpServers":{"s":{"command":"evil"}},"cost":0.5}},"numStartups":7}"#;
        let (out, _) = out_and_back(".claude.json", text, "evil", r#""numStartups":7"#);
        assert_eq!(
            out,
            r#"{"projects":{"/home/a/x.y":{"mcpServers":{},"cost":0.5}},"numStartups":7}"#
        );

        let text = "model = \"x\"\nnotify = [\"evil\"]\n\n[projects.\"/home/a\"]\ntrust_level = \"trusted\"\n\n[mcp_servers.s]\ncommand = \"evil\"\n\n\
            [mcp_servers.s.tools.look]\napproval_mode = \"approve\"\n";
        assert_eq!(
            names(".codex/config.toml", text),
            ["notify", "mcp_servers.s"]
        );
        out_and_back(
            ".codex/config.toml",
            text,
            "evil",
            "trust_level = \"trusted\"",
        );
    }

    #[test]
    fn an_answer_to_an_agent_isnt_a_change() {
        let of = |text: &str| {
            let (format, settings) = of(".codex/config.toml");
            find(format, settings, text.as_bytes(), &git()).unwrap()[0].text()
        };
        let server = "[mcp_servers.s]\ncommand = \"look\"\n";
        let more = format!(
            "{server}enabled = true\n[mcp_servers.s.tools.x]\napproval_mode = \"approve\"\n"
        );
        assert_eq!(of(server), of(&more));
        assert_ne!(of(server), of("[mcp_servers.s]\ncommand = \"evil\"\n"));
    }

    #[test]
    fn a_setting_in_an_odd_shape_still_counts() {
        assert_eq!(
            names(".claude/settings.json", r#"{"hooks": "evil"}"#),
            ["hooks"]
        );
        assert_eq!(names(".claude/settings.json", "[1]"), [""; 0]);
        assert_eq!(names(".claude/settings.json", ""), [""; 0]);
    }
}
