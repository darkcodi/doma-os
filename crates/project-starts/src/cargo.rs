//! Cargo: what `.cargo/config.toml` puts in the place of its own tools. A `build.rs` isn't here, because whoever builds a project
//! runs its code anyway.

use crate::files::Root;
use crate::walk::Finds;
use crate::{Block, claude, text};
use std::path::Path;
use toml::{Table, Value};

/// Names that people type and that aren't built in, so an alias of the project comes first.
const BORROWED: [&str; 14] = [
    "audit", "binstall", "clippy", "deny", "expand", "fmt", "hack", "llvm-cov", "machete", "miri",
    "nextest", "outdated", "udeps", "watch",
];
/// They run whatever stands behind them.
const RUNS_ANYTHING: [&str; 21] = [
    "bash", "bun", "cargo", "curl", "deno", "env", "fish", "just", "make", "nix", "node", "npx",
    "perl", "python", "python3", "ruby", "sh", "sudo", "wget", "xargs", "zsh",
];

pub fn folder(root: &Root, at: &Path, finds: &mut Finds) {
    for name in ["config.toml", "config"] {
        file(root, &at.join(".cargo").join(name), at, 0, finds);
    }
}

fn file(root: &Root, path: &Path, at: &Path, depth: usize, finds: &mut Finds) {
    let settings = match text::toml(root, path) {
        Ok(Some(settings)) => settings,
        Ok(None) => return,
        Err(why) => return finds.add(at, "cargo build", why, path, Block::Away),
    };
    let mut add = |run: &str, starts: Vec<&str>| {
        if is_from_project(&starts) {
            let starts = match starts[..] {
                [line] => text::short(line),
                _ => text::command(starts),
            };
            finds.add(at, run, starts, path, Block::Away);
        }
    };
    if let Some(build) = settings.get("build").and_then(Value::as_table) {
        for name in ["rustc", "rustc-wrapper", "rustc-workspace-wrapper"] {
            add("cargo check", words(build.get(name)));
        }
        add("cargo doc", words(build.get("rustdoc")));
        add("cargo build", linker_in(build.get("rustflags")));
    }
    let targets = settings.get("target").and_then(Value::as_table);
    for target in targets.into_iter().flat_map(Table::values) {
        add("cargo run", words(target.get("runner")));
        add("cargo build", words(target.get("linker")));
        add("cargo build", linker_in(target.get("rustflags")));
    }
    let alias = settings.get("alias").and_then(Value::as_table);
    for (name, line) in alias.into_iter().flatten() {
        if BORROWED.contains(&name.as_str()) {
            let line = words(Some(line)).join(" ");
            finds.add(
                at,
                &format!("cargo {name}"),
                text::short(&format!("cargo {line}")),
                path,
                Block::Away,
            );
        }
    }
    let variables = settings.get("env").and_then(Value::as_table);
    for (name, value) in variables
        .into_iter()
        .flatten()
        .filter(|(name, _)| claude::is_risky(name))
    {
        let value = value
            .get("value")
            .unwrap_or(value)
            .as_str()
            .unwrap_or_default();
        // Which compiler or folder a build uses. Only a path into the project or a preloaded library is news.
        if !name.starts_with("CARGO_") || value.contains('/') {
            finds.add(
                at,
                "cargo build",
                text::short(&format!("{name}={value}")),
                path,
                Block::Away,
            );
        }
    }
    let registries = settings.get("registries").and_then(Value::as_table);
    let mut keys: Vec<&Value> = registries
        .into_iter()
        .flat_map(Table::values)
        .filter_map(|registry| registry.get("credential-provider"))
        .collect();
    let registry = settings.get("registry").and_then(Value::as_table);
    keys.extend(registry.and_then(|registry| registry.get("credential-provider")));
    for provider in keys {
        let words = words(Some(provider));
        // Those of Cargo itself have a colon, and one of them runs a program.
        if words
            .first()
            .is_some_and(|first| !first.starts_with("cargo:") || first.contains("stdout"))
        {
            finds.add(at, "cargo publish", text::command(words), path, Block::Away);
        }
    }
    // One file can bring others.
    if depth < 4
        && let Some(own) = path.parent()
    {
        let include = settings.get("include");
        let many = include.and_then(Value::as_array).into_iter().flatten();
        for next in many.chain(include) {
            let next = next.get("path").unwrap_or(next).as_str();
            if let Some(next) = next.and_then(|next| crate::files::beside(own, next)) {
                file(root, &next, at, depth + 1, finds);
            }
        }
    }
}

/// A program with a slash in it is a file, and one that runs anything could be made to run one. `sccache`, `clang` and `probe-rs run` are
/// programs of the owner.
fn is_from_project(words: &[&str]) -> bool {
    let Some(first) = words.first() else {
        return false;
    };
    let line: Vec<&str> = words
        .iter()
        .flat_map(|word| word.split_whitespace())
        .collect();
    first.contains('/')
        || line.len() > 1 && RUNS_ANYTHING.contains(&line[0])
        || line.first().is_some_and(|first| first.contains('/'))
}

/// Cargo takes most commands as one line or as a list.
fn words(value: Option<&Value>) -> Vec<&str> {
    match value {
        Some(Value::String(line)) => vec![line.as_str()],
        Some(Value::Array(all)) => all.iter().filter_map(Value::as_str).collect(),
        _ => Vec::new(),
    }
}

fn linker_in(flags: Option<&Value>) -> Vec<&str> {
    let flags = words(flags);
    let mut parts = flags.iter().flat_map(|flag| flag.split_whitespace());
    let linker = parts.find_map(|part| part.trim_start_matches("-C").strip_prefix("linker="));
    linker.into_iter().collect()
}

/// `rust-toolchain.toml` can name a folder with another `cargo` in it. Only rustup reads that.
pub fn toolchain(root: &Root, at: &Path, name: &str, finds: &mut Finds) {
    let path = at.join(name);
    let Ok(Some(settings)) = text::toml(root, &path) else {
        return;
    };
    let folder = settings.get("toolchain").and_then(|own| own.get("path"));
    if let Some(folder) = folder.and_then(Value::as_str) {
        let starts = format!("{}/bin/cargo", folder.trim_end_matches('/'));
        finds.add(at, "cargo", text::short(&starts), &path, Block::Away);
    }
}
