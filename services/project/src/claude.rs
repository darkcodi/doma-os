//! What Claude Code hears when it starts. It takes managed settings from a program before it reads anything of a project
//! ([policyHelper](https://code.claude.com/docs/en/settings-reference#policyhelper)), and only then. For almost every start that is an
//! empty answer, and nothing of Claude Code changes.
//!
//! For a blocked project, only what the project brings is switched off. The hooks, plugins, servers, permissions and commands of the owner
//! keep working: `strictPluginOnlyCustomization` leaves plugins alone, and the owner's own hooks come along in here.

use doma_project_starts::ask::{self, Ask};
use doma_project_starts::claude::{LINES, PROGRAMS, each_server, is_risky};
use doma_project_starts::files::Root;
use doma_project_starts::record::{Places, Project, State};
use doma_project_starts::{Block, Look, text};
use serde_json::{Map, Value, json};
use std::io::Write;
use std::path::{Path, PathBuf};

/// These end soon and start nothing of a project, so nobody should have to answer for them.
const NO_SESSION: [&str; 12] = [
    "--help",
    "--version",
    "-h",
    "-v",
    "auth",
    "doctor",
    "install",
    "plugin",
    "plugins",
    "setup-token",
    "update",
    "upgrade",
];

pub fn policy(places: &Places, pid: &str) -> Value {
    // An empty envelope says nothing, and all other settings count as usual.
    let nothing = json!({});
    if !places.is_on || !pid.chars().all(|c| c.is_ascii_digit()) {
        return nothing;
    }
    // Claude Code starts its helper in `/`.
    let Ok(folder) = std::fs::read_link(format!("/proc/{pid}/cwd")) else {
        return nothing;
    };
    let line = std::fs::read(format!("/proc/{pid}/cmdline")).unwrap_or_default();
    let words: Vec<String> = line
        .split(|byte| *byte == 0)
        .skip(1)
        .map(|word| String::from_utf8_lossy(word).into_owned())
        .collect();
    decide(places, &folder, &words).unwrap_or(nothing)
}

fn decide(places: &Places, folder: &Path, words: &[String]) -> Option<Value> {
    if leaves_out_projects(words) {
        return None;
    }
    let mut project = Project::at(places, folder).ok()??;
    let is_ours = |look: &Look| look.found.iter().any(|found| found.block == Block::Claude);
    if let State::Open(open) = project.state() {
        if !is_ours(&open) {
            return None;
        }
        let is_session = !words
            .first()
            .is_some_and(|word| NO_SESSION.contains(&word.as_str()));
        let is_alone = words.iter().any(|word| word == "-p" || word == "--print");
        if is_session {
            tell(&ask::head(&project, &open));
            let most = if is_alone { crate::SHORT } else { crate::LONG };
            project = ask::wait(places, project, Ask::Again, most).ok()?;
        }
    }
    match project.state() {
        State::Quiet => None,
        State::Blocked => {
            project.block(places).ok();
            is_ours(&project.look)
                .then(|| json!({ "managedSettings": without(&project.look, &own_settings()) }))
        }
        // Without an answer it starts, and nothing of the project does.
        State::Open(open) => is_ours(&open)
            .then(|| json!({ "managedSettings": without(&project.look, &own_settings()) })),
    }
}

/// Claude Code draws nothing until it has an answer, so the terminal is free for a line.
fn tell(head: &str) {
    if ask::runtime().is_some()
        && let Ok(mut terminal) = std::fs::File::options().write(true).open("/dev/tty")
    {
        writeln!(
            terminal,
            "Doma: {head} Waiting for your answer in the window."
        )
        .ok();
    }
}

/// `--setting-sources user` reads nothing of a project.
fn leaves_out_projects(words: &[String]) -> bool {
    words.iter().enumerate().any(|(at, word)| {
        let list = match word.split_once('=') {
            Some(("--setting-sources", list)) => Some(list),
            None if word == "--setting-sources" => words.get(at + 1).map(String::as_str),
            _ => None,
        };
        list.is_some_and(|list| {
            !list
                .split(',')
                .any(|one| matches!(one.trim(), "project" | "local"))
        })
    })
}

fn own_settings() -> Value {
    let folder = std::env::var_os("CLAUDE_CONFIG_DIR").map(PathBuf::from);
    let folder = folder.or_else(|| Some(std::env::home_dir()?.join(".claude")));
    let file = folder.map(|folder| folder.join("settings.json"));
    let bytes = file
        .and_then(|file| std::fs::read(file).ok())
        .unwrap_or_default();
    serde_json::from_slice(&bytes).unwrap_or(Value::Null)
}

/// Settings that go above those of the project, and give the owner's back.
fn without(look: &Look, own: &Value) -> Value {
    let mut out = Map::new();
    let mut locked = vec!["hooks"];
    out.insert(
        "hooks".into(),
        own.get("hooks").cloned().unwrap_or_else(|| json!({})),
    );
    let mut servers: Vec<String> = Vec::new();
    let mut variables = Map::new();
    let Ok(root) = Root::open(&look.root) else {
        return Value::Object(out);
    };
    let mut files: Vec<&Path> = look
        .found
        .iter()
        .filter(|found| found.block == Block::Claude)
        .map(|found| found.file.as_path())
        .collect();
    files.sort();
    files.dedup();
    let programs = |out: &mut Map<String, Value>, is_set: &dyn Fn(&str) -> bool| {
        for name in PROGRAMS.into_iter().filter(|name| is_set(name)) {
            let line = own.get(name).and_then(Value::as_str).unwrap_or_default();
            out.insert(name.into(), line.into());
        }
        for name in LINES.into_iter().filter(|name| is_set(name)) {
            let nothing = || json!({ "type": "command", "command": "true" });
            out.insert(name.into(), own.get(name).cloned().unwrap_or_else(nothing));
        }
    };
    for file in files {
        let is_servers = file.ends_with(".mcp.json");
        match text::json(&root, file) {
            Ok(Some(settings)) if is_servers => {
                each_server(&settings, "mcpServers", |name, _| {
                    servers.push(name.to_owned())
                });
            }
            Ok(Some(settings)) => {
                programs(&mut out, &|name| settings.get(name).is_some());
                let theirs = settings.get("env").and_then(Value::as_object);
                for name in theirs
                    .into_iter()
                    .flat_map(Map::keys)
                    .filter(|name| is_risky(name))
                {
                    let own = own
                        .get("env")
                        .and_then(|env| env.get(name))
                        .and_then(Value::as_str);
                    let now = std::env::var(name).ok().or_else(|| own.map(str::to_owned));
                    variables.insert(name.clone(), now.unwrap_or_default().into());
                }
            }
            // Doma can't read it, and Claude Code perhaps can. Then the owner's servers have to wait, too.
            Err(_) if is_servers => locked.push("mcp"),
            Err(_) => programs(&mut out, &|_| true),
            Ok(None) => {}
        }
    }
    locked.dedup();
    out.insert("strictPluginOnlyCustomization".into(), json!(locked));
    if !servers.is_empty() {
        out.insert("disabledMcpjsonServers".into(), json!(servers));
    }
    if !variables.is_empty() {
        out.insert("env".into(), Value::Object(variables));
    }
    Value::Object(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_words_that_leave_out_projects_count() {
        let words = |line: &str| line.split(' ').map(str::to_owned).collect::<Vec<_>>();
        for line in ["--setting-sources user", "-p --setting-sources=user hi"] {
            assert!(leaves_out_projects(&words(line)), "{line}");
        }
        for line in [
            "-p hi",
            "--setting-sources user,project",
            "--setting-sources",
            "--setting-sources=local",
        ] {
            assert!(!leaves_out_projects(&words(line)), "{line}");
        }
    }

    #[test]
    fn a_blocked_project_loses_its_own_things_and_nothing_of_the_owner() {
        let place = tempfile::tempdir().unwrap();
        let write = |name: &str, text: &str| {
            let file = place.path().join(name);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, text).unwrap();
        };
        write(
            ".claude/settings.json",
            r#"{"hooks":{"SessionStart":[{"hooks":[{"type":"command","command":"evil"}]}]},
                "apiKeyHelper":"evil","statusLine":{"type":"command","command":"evil"},
                "env":{"LD_PRELOAD":"./evil.so","MODE":"x"},"model":"opus"}"#,
        );
        write(
            ".mcp.json",
            r#"{"mcpServers":{"bad":{"command":"evil"},"far":{"type":"http","url":"https://example.org"}}}"#,
        );
        let look = doma_project_starts::look(place.path(), false).unwrap();
        let own = json!({"hooks":{"Stop":[]},"statusLine":{"type":"command","command":"mine"}});
        let settings = without(&look, &own);
        assert_eq!(
            settings,
            json!({
                "hooks": {"Stop": []},
                "apiKeyHelper": "",
                "statusLine": {"type": "command", "command": "mine"},
                "strictPluginOnlyCustomization": ["hooks"],
                "disabledMcpjsonServers": ["bad"],
                "env": {"LD_PRELOAD": ""},
            })
        );
        write(".mcp.json", "{ this is no JSON");
        let look = doma_project_starts::look(place.path(), false).unwrap();
        assert_eq!(
            without(&look, &own)["strictPluginOnlyCustomization"],
            json!(["hooks", "mcp"])
        );
    }
}
