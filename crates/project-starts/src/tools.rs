//! VS Code and mise.

use crate::files::Root;
use crate::walk::Finds;
use crate::{Block, text};
use serde_json::Value;
use std::path::Path;

/// `.vscode/tasks.json`: tasks that start as soon as the folder is open, once somebody trusts it.
pub fn vscode(root: &Root, at: &Path, finds: &mut Finds) {
    let file = at.join(".vscode/tasks.json");
    match text::json(root, &file) {
        Ok(Some(tasks)) => folder_open(&tasks, &file, at, finds),
        Ok(None) => {}
        Err(why) => finds.add(at, "code", why, &file, Block::Away),
    }
}

/// A `.code-workspace` can have the same tasks.
pub fn workspace(root: &Root, file: &Path, at: &Path, finds: &mut Finds) {
    if let Ok(Some(all)) = text::json(root, file)
        && let Some(tasks) = all.get("tasks")
    {
        folder_open(tasks, file, at, finds);
    }
}

fn folder_open(tasks: &Value, file: &Path, at: &Path, finds: &mut Finds) {
    let all = tasks.get("tasks").and_then(Value::as_array);
    for task in all.into_iter().flatten() {
        let run_on = task.get("runOptions").and_then(|own| own.get("runOn"));
        if run_on.and_then(Value::as_str) != Some("folderOpen") {
            continue;
        }
        // The part for Linux takes the place of what stands outside of it.
        let own = |name: &str| {
            task.get("linux")
                .and_then(|own| own.get(name))
                .or_else(|| task.get(name))
        };
        let word = |value: &Value| {
            let value = value.get("value").unwrap_or(value);
            match value {
                Value::Array(_) => text::words(value).join(" "),
                _ => value.as_str().unwrap_or_default().to_owned(),
            }
        };
        let line = match (own("command"), task.get("script").and_then(Value::as_str)) {
            (Some(program), _) => {
                let more = own("args").and_then(Value::as_array);
                let more: Vec<String> = more.into_iter().flatten().map(word).collect();
                let more = text::command(more.iter().map(String::as_str));
                format!("{} {more}", word(program))
            }
            (None, Some(script)) => format!("npm run {script}"),
            (None, None) => {
                let label = task.get("label").and_then(Value::as_str);
                format!("the task {}", label.unwrap_or("without a name"))
            }
        };
        finds.add(at, "code", text::short(&line), file, Block::Away);
    }
}

/// The places where mise looks in a folder.
pub const MISE: [&str; 4] = [
    "mise.toml",
    ".mise.toml",
    "mise.local.toml",
    ".mise.local.toml",
];

/// `mise install` trusts the project by itself and starts its hooks. Everything else of mise asks before.
pub fn mise(root: &Root, file: &Path, at: &Path, finds: &mut Finds) {
    let mut add = |starts| finds.add(at, "mise install", starts, file, Block::Away);
    let settings = match text::toml(root, file) {
        Ok(Some(settings)) => settings,
        Ok(None) => return,
        Err(why) => return add(why),
    };
    let hooks = settings.get("hooks").and_then(toml::Value::as_table);
    for hook in hooks.into_iter().flat_map(|all| all.values()) {
        each_script(hook, &mut |line| add(text::short(line)));
    }
    let tools = settings.get("tools").and_then(toml::Value::as_table);
    for tool in tools.into_iter().flat_map(|all| all.values()) {
        if let Some(line) = tool.get("postinstall").and_then(toml::Value::as_str) {
            add(text::short(line));
        }
    }
    let source = settings
        .get("env")
        .and_then(|env| env.get("_"))
        .and_then(|own| own.get("source"));
    if let Some(source) = source {
        each_line(source, &mut |line| add(text::short(line)));
    }
    // A template can run a command wherever a value stands.
    each_line(&toml::Value::Table(settings), &mut |line| {
        if line.contains("{{") && line.contains("exec(") {
            add(text::short(line));
        }
    });
}

fn each_line(value: &toml::Value, found: &mut dyn FnMut(&str)) {
    match value {
        toml::Value::String(line) => found(line),
        toml::Value::Array(all) => all.iter().for_each(|value| each_line(value, found)),
        toml::Value::Table(all) => all.values().for_each(|value| each_line(value, found)),
        _ => {}
    }
}

/// A hook is a line, a table with one in it, or a list of both.
fn each_script(hook: &toml::Value, found: &mut dyn FnMut(&str)) {
    match hook {
        toml::Value::String(line) => found(line),
        toml::Value::Array(all) => all.iter().for_each(|hook| each_script(hook, found)),
        toml::Value::Table(all) => ["script", "run", "task"]
            .iter()
            .filter_map(|name| all.get(*name))
            .for_each(|line| each_script(line, found)),
        _ => {}
    }
}
