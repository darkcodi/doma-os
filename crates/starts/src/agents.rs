//! Codex, opencode, Gemini and Cursor. Each was tried with a made-up project, except Cursor, where its documentation has to do.

use crate::files::{Is, Root};
use crate::walk::Finds;
use crate::{Block, claude, text};
use std::path::Path;

/// `.codex`, once somebody trusts the folder. Codex shows each hook itself before it runs, so only the servers are named here.
pub fn codex(root: &Root, at: &Path, finds: &mut Finds) {
    let file = at.join(".codex/config.toml");
    match text::toml(root, &file) {
        Ok(Some(settings)) => {
            let servers = settings.get("mcp_servers").and_then(toml::Value::as_table);
            for server in servers.into_iter().flat_map(|all| all.values()) {
                let Some(program) = server.get("command").and_then(toml::Value::as_str) else {
                    continue;
                };
                let more = server.get("args").and_then(toml::Value::as_array);
                let more = more.into_iter().flatten().filter_map(toml::Value::as_str);
                let starts = text::command([program].into_iter().chain(more));
                finds.add(at, "codex", starts, &file, Block::Away);
            }
        }
        Ok(None) => {}
        Err(why) => finds.add(at, "codex", why, &file, Block::Away),
    }
}

/// `opencode.json`, also in `.opencode`.
pub fn opencode_settings(root: &Root, file: &Path, at: &Path, finds: &mut Finds) {
    let mut add = |starts| finds.add(at, "opencode", starts, file, Block::Away);
    match text::json(root, file) {
        Ok(Some(settings)) => {
            let servers = settings.get("mcp").and_then(|all| all.as_object());
            for server in servers.into_iter().flat_map(|all| all.values()) {
                let words = server.get("command").map(text::words).unwrap_or_default();
                if !words.is_empty() {
                    add(text::command(words));
                }
            }
            for plugin in settings.get("plugin").map(text::words).unwrap_or_default() {
                add(format!("the plugin {}", text::short(plugin)));
            }
        }
        Ok(None) => {}
        Err(why) => add(why),
    }
}

pub fn opencode(root: &Root, at: &Path, finds: &mut Finds) {
    let own = at.join(".opencode");
    for name in ["opencode.json", "opencode.jsonc"] {
        opencode_settings(root, &own.join(name), at, finds);
    }
    // It runs every script in there as soon as it starts.
    let is_script = |name: &Path| {
        let end = name.extension().and_then(|end| end.to_str());
        matches!(end, Some("js" | "ts" | "mjs" | "mts" | "cjs" | "cts"))
    };
    for folder in ["plugin", "plugins"] {
        let folder = own.join(folder);
        for (name, is) in root.list_through(&folder, 200) {
            let file = folder.join(&name);
            if is == Is::Folder {
                for (inside, _) in root.list_through(&file, 200) {
                    let index = file.join(&inside);
                    if index.file_stem().is_some_and(|stem| stem == "index") && is_script(&index) {
                        finds.add(
                            at,
                            "opencode",
                            index.display().to_string(),
                            &index,
                            Block::Away,
                        );
                    }
                }
            } else if is_script(&file) {
                finds.add(
                    at,
                    "opencode",
                    file.display().to_string(),
                    &file,
                    Block::Away,
                );
            }
        }
    }
}

/// `.gemini`, once somebody trusts the folder.
pub fn gemini(root: &Root, at: &Path, finds: &mut Finds) {
    let file = at.join(".gemini/settings.json");
    let mut add = |starts| finds.add(at, "gemini", starts, &file, Block::Away);
    match text::json(root, &file) {
        Ok(Some(settings)) => {
            claude::each_hook(&settings, &mut add);
            claude::each_server(&settings, "mcpServers", |_, starts| add(starts));
            for name in ["discoveryCommand", "callCommand"] {
                let own = settings.get("tools").and_then(|tools| tools.get(name));
                if let Some(line) = own.and_then(|line| line.as_str()) {
                    add(text::short(line));
                }
            }
        }
        Ok(None) => {}
        Err(why) => add(why),
    }
}

pub fn cursor(root: &Root, at: &Path, finds: &mut Finds) {
    for name in ["hooks.json", "mcp.json"] {
        let file = at.join(".cursor").join(name);
        let mut add = |starts| finds.add(at, "cursor", starts, &file, Block::Away);
        match text::json(root, &file) {
            Ok(Some(settings)) => {
                claude::each_server(&settings, "mcpServers", |_, starts| add(starts));
                // Its hooks are lists right below the name of the event.
                let events = settings.get("hooks").and_then(|all| all.as_object());
                let hooks = events.into_iter().flat_map(|all| all.values());
                for hook in hooks.filter_map(|all| all.as_array()).flatten() {
                    if let Some(line) = hook.get("command").and_then(|line| line.as_str()) {
                        add(text::short(line));
                    }
                }
            }
            Ok(None) => {}
            Err(why) => add(why),
        }
    }
}
