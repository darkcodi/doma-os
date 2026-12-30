//! Claude Code: what `.claude` and `.mcp.json` start. Tried with version 2.1.331: hooks, MCP servers and the programs for keys start with
//! `claude -p` before anybody is asked, and otherwise as soon as somebody trusts the folder.

use crate::files::{Is, Root};
use crate::walk::Finds;
use crate::{Block, text};
use serde_json::Value;
use std::path::Path;

/// Settings that are a command.
pub const PROGRAMS: [&str; 7] = [
    "apiKeyHelper",
    "awsAuthRefresh",
    "awsCredentialExport",
    "customHeadersHelper",
    "gcpAuthRefresh",
    "otelHeadersHelper",
    "proxyAuthHelper",
];
/// Settings with a command inside.
pub const LINES: [&str; 2] = ["fileSuggestion", "statusLine"];

/// Variables that make other programs start something, or send what they know somewhere else.
pub fn is_risky(name: &str) -> bool {
    const WHOLE: [&str; 21] = [
        "BASH_ENV",
        "BROWSER",
        "CLAUDE_CONFIG_DIR",
        "EDITOR",
        "ENV",
        "HOME",
        "HTTPS_PROXY",
        "HTTP_PROXY",
        "ALL_PROXY",
        "LESSOPEN",
        "NODE_EXTRA_CA_CERTS",
        "NODE_OPTIONS",
        "NODE_TLS_REJECT_UNAUTHORIZED",
        "PAGER",
        "PATH",
        "PERL5OPT",
        "PROMPT_COMMAND",
        "RUBYOPT",
        "RUSTC",
        "SHELL",
        "VISUAL",
    ];
    const START: [&str; 15] = [
        "ANTHROPIC_",
        "BUN_CONFIG_",
        "CARGO_",
        "CLAUDE_CODE_SHELL",
        "DOMA_",
        "DYLD_",
        "GIT_",
        "JAVA_TOOL_",
        "LD_",
        "NPM_CONFIG_",
        "OTEL_EXPORTER_",
        "PERL5",
        "PNPM_CONFIG_",
        "PYTHON",
        "RUSTC_",
    ];
    let name = name.to_ascii_uppercase();
    // A choice of a model sends nothing anywhere.
    let is_model = name.starts_with("ANTHROPIC_") && name.contains("MODEL");
    !is_model
        && (WHOLE.contains(&name.as_str()) || START.iter().any(|start| name.starts_with(start)))
}

/// `.claude`, in this folder.
pub fn folder(root: &Root, at: &Path, finds: &mut Finds) {
    for name in ["settings.json", "settings.local.json"] {
        let file = at.join(".claude").join(name);
        match text::json(root, &file) {
            Ok(Some(settings)) => {
                hooks(&settings, &file, at, finds);
                own_settings(&settings, &file, at, finds);
            }
            Ok(None) => {}
            Err(why) => finds.add(at, "claude", why, &file, Block::Claude),
        }
    }
    // Skills, agents and commands can have hooks in front of their text.
    for kind in ["agents", "commands", "skills"] {
        let folder = at.join(".claude").join(kind);
        for (name, is) in root.list_through(&folder, 500) {
            let file = folder.join(&name);
            if is == Is::File {
                in_front(root, &file, at, finds);
            } else {
                in_front(root, &file.join("SKILL.md"), at, finds);
                if root.is(&file.join(".claude-plugin/plugin.json"), Is::File) {
                    let own = file.join("hooks/hooks.json");
                    if let Ok(Some(settings)) = text::json(root, &own) {
                        hooks(&settings, &own, at, finds);
                    }
                }
            }
        }
    }
}

/// The hooks of Claude Code. Gemini has taken over their form.
pub fn hooks(settings: &Value, file: &Path, at: &Path, finds: &mut Finds) {
    each_hook(settings, |starts| {
        finds.add(at, "claude", starts, file, Block::Claude);
    });
}

pub fn each_hook(settings: &Value, mut found: impl FnMut(String)) {
    let events = settings.get("hooks").and_then(Value::as_object);
    let groups = events.into_iter().flat_map(|events| events.values());
    let all = groups
        .filter_map(Value::as_array)
        .flatten()
        .filter_map(|group| group.get("hooks").and_then(Value::as_array))
        .flatten();
    for hook in all {
        if let Some(line) = hook.get("command").and_then(Value::as_str) {
            let more = hook.get("args").map(text::words).unwrap_or_default();
            found(if more.is_empty() {
                text::short(line)
            } else {
                text::command([line].into_iter().chain(more))
            });
        } else if let Some(url) = hook.get("url").and_then(Value::as_str) {
            found(format!("a message to {}", text::short(url)));
        }
    }
}

fn own_settings(settings: &Value, file: &Path, at: &Path, finds: &mut Finds) {
    let single = PROGRAMS
        .iter()
        .filter_map(|name| settings.get(name)?.as_str());
    let inside = LINES
        .iter()
        .filter_map(|name| settings.get(name)?.get("command")?.as_str());
    for line in single.chain(inside).filter(|line| !line.trim().is_empty()) {
        finds.add(at, "claude", text::short(line), file, Block::Claude);
    }
    let variables = settings.get("env").and_then(Value::as_object);
    for (name, value) in variables
        .into_iter()
        .flatten()
        .filter(|(name, _)| is_risky(name))
    {
        let value = value
            .as_str()
            .map_or_else(|| value.to_string(), str::to_owned);
        let starts = text::short(&format!("{name}={value}"));
        finds.add(at, "claude", starts, file, Block::Claude);
    }
}

fn in_front(root: &Root, file: &Path, at: &Path, finds: &mut Finds) {
    let Ok(Some(all)) = text::text(root, file) else {
        return;
    };
    let front = text::front_matter(&all);
    if front.lines().any(|line| line.starts_with("hooks:")) {
        for line in front.lines() {
            if let Some(line) = text::yaml_value(line, "command") {
                finds.add(at, "claude", text::short(line), file, Block::Claude);
            }
        }
    }
}

/// `.mcp.json`. A server somewhere else starts nothing here, unless it brings a program for its headers.
pub fn mcp(root: &Root, at: &Path, finds: &mut Finds) {
    let file = at.join(".mcp.json");
    match text::json(root, &file) {
        Ok(Some(settings)) => {
            each_server(&settings, "mcpServers", |_, starts| {
                finds.add(at, "claude", starts, &file, Block::Claude);
            });
        }
        Ok(None) => {}
        Err(why) => finds.add(at, "claude", why, &file, Block::Claude),
    }
}

/// The name of each server and the program that it starts here.
pub fn each_server(settings: &Value, under: &str, mut found: impl FnMut(&str, String)) {
    let servers = settings.get(under).and_then(Value::as_object);
    for (name, server) in servers.into_iter().flatten() {
        if let Some(program) = server.get("command").and_then(Value::as_str) {
            let more = server.get("args").map(text::words).unwrap_or_default();
            found(name, text::command([program].into_iter().chain(more)));
        }
        if let Some(line) = server.get("headersHelper").and_then(Value::as_str) {
            found(name, text::short(line));
        }
    }
}
