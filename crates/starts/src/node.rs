//! npm, pnpm, Yarn and Bun. Tried with npm 11, pnpm 12, Yarn 1 and 4, and Bun 1.4.

use crate::files::{Is, Root};
use crate::walk::Finds;
use crate::{Block, text};
use serde_json::Value;
use std::path::Path;

/// What an install runs of the project itself, in this order.
const EVENTS: [&str; 9] = [
    "preinstall",
    "install",
    "postinstall",
    "dependencies",
    "prepublish",
    "preprepare",
    "prepare",
    "postprepare",
    "pnpm:devPreinstall",
];

/// Whether npm starts this script without anybody having typed its name.
pub fn is_event(name: &str) -> bool {
    EVENTS.contains(&name)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Manager {
    Npm,
    Pnpm,
    Yarn,
    Bun,
}

impl Manager {
    /// The one whose files are in this folder or closest above it.
    fn of(root: &Root, at: &Path) -> Manager {
        const FILES: [(&str, Manager); 8] = [
            ("package-lock.json", Manager::Npm),
            ("pnpm-lock.yaml", Manager::Pnpm),
            ("pnpm-workspace.yaml", Manager::Pnpm),
            ("yarn.lock", Manager::Yarn),
            (".yarnrc.yml", Manager::Yarn),
            (".yarnrc", Manager::Yarn),
            ("bun.lock", Manager::Bun),
            ("bun.lockb", Manager::Bun),
        ];
        at.ancestors()
            .find_map(|folder| {
                let is_there = |(name, _): &&(&str, Manager)| root.is(&folder.join(name), Is::File);
                FILES.iter().find(is_there).map(|(_, manager)| *manager)
            })
            .unwrap_or(Manager::Npm)
    }

    /// `block`: Doma's own shell for scripts only gets those of npm and pnpm.
    fn install(self) -> (&'static str, Block) {
        match self {
            Manager::Npm => ("npm install", Block::Scripts),
            Manager::Pnpm => ("pnpm install", Block::Scripts),
            Manager::Yarn => ("yarn install", Block::Never),
            Manager::Bun => ("bun install", Block::Never),
        }
    }
}

pub fn package(root: &Root, at: &Path, finds: &mut Finds) {
    let file = at.join("package.json");
    let (run, block) = Manager::of(root, at).install();
    let package = match text::json(root, &file) {
        Ok(Some(package)) => package,
        Ok(None) => return,
        Err(why) => return finds.add(at, run, why, &file, block),
    };
    let scripts = package.get("scripts").and_then(Value::as_object);
    let script = |name: &str| {
        scripts
            .and_then(|all| all.get(name))
            .and_then(Value::as_str)
    };
    for line in EVENTS.iter().filter_map(|name| script(name)) {
        if !line.trim().is_empty() {
            finds.add(at, run, text::short(line), &file, block.clone());
        }
    }
    let gyp = at.join("binding.gyp");
    if root.is(&gyp, Is::File) && script("install").or(script("preinstall")).is_none() {
        finds.add(at, run, "node-gyp rebuild".into(), &gyp, block);
    }
}

/// Settings beside `package.json` that name a program.
pub fn settings(root: &Root, at: &Path, name: &str, finds: &mut Finds) {
    let file = at.join(name);
    if name.starts_with(".pnpmfile.") {
        if root.is(&file, Is::File) {
            let starts = text::command(["node", &file.to_string_lossy()]);
            finds.add(at, "pnpm install", starts, &file, Block::Away);
        }
        return;
    }
    let run = match name {
        ".npmrc" => Manager::of(root, at).install().0,
        "bunfig.toml" => "bun",
        _ => "yarn",
    };
    if name == "bunfig.toml" {
        match text::toml(root, &file) {
            Ok(Some(settings)) => {
                let preload = settings.get("preload");
                let all = preload.and_then(toml::Value::as_array);
                let words = all.into_iter().flatten().chain(preload);
                for script in words.filter_map(toml::Value::as_str) {
                    finds.add(at, run, text::short(script), &file, Block::Away);
                }
            }
            Ok(None) => {}
            Err(why) => finds.add(at, run, why, &file, Block::Away),
        }
        return;
    }
    let all = match text::text(root, &file) {
        Ok(Some(all)) => all,
        Ok(None) => return,
        Err(why) => return finds.add(at, run, why, &file, Block::Away),
    };
    for line in all.lines() {
        let value = match name {
            ".npmrc" => ["script-shell", "git", "node-options"]
                .iter()
                .find_map(|key| {
                    let (own, value) = line.split_once('=')?;
                    (own.trim() == *key).then_some(value)
                }),
            ".yarnrc" => ["yarn-path", "script-shell"]
                .iter()
                .find_map(|key| line.trim().strip_prefix(key)?.strip_prefix([' ', '\t'])),
            // Its own copy of Yarn, and plugins, which are scripts.
            _ => text::yaml_value(line, "yarnPath")
                .or_else(|| text::yaml_value(line, "path").filter(|path| path.contains("plugin"))),
        };
        if let Some(value) = value.map(|value| value.trim().trim_matches(['"', '\''])) {
            finds.add(at, run, text::short(value), &file, Block::Away);
        }
    }
}
