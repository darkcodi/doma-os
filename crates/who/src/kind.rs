//! What a program is, and what people call it.

use serde::{Deserialize, Serialize};
use std::path::Path;

/// They read commands from a terminal or from a file.
const SHELLS: [&str; 12] = [
    "bash", "sh", "dash", "zsh", "fish", "ksh", "mksh", "nu", "elvish", "xonsh", "tcsh", "ash",
];
/// They run a file that has a name of its own.
const RUN_FILES: [&str; 9] = [
    "python", "node", "perl", "ruby", "lua", "php", "bun", "deno", "tclsh",
];
/// Windows with a shell in them. One in the list only counts if the desktop has started it.
const TERMINALS: [&str; 14] = [
    "doma-terminal",
    "foot",
    "footclient",
    "kitty",
    "alacritty",
    "ghostty",
    "wezterm-gui",
    "konsole",
    "gnome-terminal-server",
    "ptyxis",
    "kgx",
    "xterm",
    "rio",
    "terminator",
];
/// Shells inside of them outlive the window, and any program can type in there.
const KEEP_SHELLS: [&str; 7] = [
    "tmux",
    "screen",
    "zellij",
    "dtach",
    "abduco",
    "byobu",
    "mosh-server",
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Kind {
    /// `interactive`: it reads what somebody types, and no file and no command that somebody gave it.
    Shell {
        interactive: bool,
    },
    /// A file that a shell or something like it runs.
    Script,
    ClaudeCode,
    Codex,
    Cargo,
    /// Cargo has built and started it while building a project.
    BuildScript {
        /// The crate that it came with, which is often not the project's own.
        package: String,
        /// Empty if nobody can tell.
        project: String,
    },
    Terminal,
    /// tmux and others like it.
    KeepsShells,
    /// One of Doma's own, by its name alone. See [`Chain::part_of_doma`](crate::Chain::part_of_doma) for whether it really is.
    Doma,
    Other,
}

/// Nix often puts a small starter in front of a program, which then is `.gimp-wrapped`, and the kernel adds a word once the file is
/// gone.
pub(crate) fn file_name(program: &Path) -> String {
    let name = program.file_name().unwrap_or_default().to_string_lossy();
    let name = name.trim_end_matches(" (deleted)");
    let inner = name.strip_prefix('.').and_then(|rest| {
        let (inner, end) = rest.rsplit_once('-')?;
        (end.trim_end_matches('_') == "wrapped").then_some(inner)
    });
    inner
        .filter(|inner| !inner.is_empty())
        .unwrap_or(name)
        .to_owned()
}

fn is_version_of(name: &str, known: &str) -> bool {
    name.strip_prefix(known)
        .is_some_and(|rest| rest.chars().all(|c| c.is_ascii_digit() || c == '.'))
}

/// What it is, and the name for a chain such as `claude › bash › sudo`. `short` is what the kernel calls it.
pub(crate) fn of(short: &str, program: Option<&Path>, words: &[String]) -> (Kind, String) {
    let first = words.first().map(String::as_str).unwrap_or_default();
    // Without the file, there is only what the process says about itself.
    let own = program.map_or_else(
        || {
            let said = first.trim_start_matches('-');
            let said = if said.is_empty() { short } else { said };
            file_name(Path::new(said.split(' ').next().unwrap_or(said)))
        },
        file_name,
    );
    // `cat` and `mv` are one file, and only the kernel still knows which of them somebody has started.
    let own = match own.as_str() {
        "coreutils" | "busybox" | "toybox" if !short.is_empty() => short.to_owned(),
        _ => own,
    };
    let place = program.map(Path::to_string_lossy).unwrap_or_default();
    if let Some(package) = build_script(&place) {
        let project = String::new();
        let name = format!("build script of {package}");
        return (Kind::BuildScript { package, project }, name);
    }
    // Its own installer names the file after the version.
    if ["claude", "claude-code"].contains(&&*own) || place.contains("/claude/versions/") {
        return (Kind::ClaudeCode, "claude".into());
    }
    if own == "codex" || own.starts_with("codex-") {
        return (Kind::Codex, "codex".into());
    }
    if ["cargo", "doma-cargo"].contains(&&*own) {
        return (Kind::Cargo, "cargo".into());
    }
    if KEEP_SHELLS.contains(&&*own) {
        return (Kind::KeepsShells, own);
    }
    if TERMINALS.contains(&&*own) {
        return (Kind::Terminal, own);
    }
    if own == "doma" || own.starts_with("doma-") {
        return (Kind::Doma, own);
    }
    if SHELLS.iter().any(|shell| is_version_of(&own, shell)) {
        return match runs(
            words,
            &[
                "--rcfile",
                "--init-file",
                "-O",
                "+O",
                "-o",
                "+o",
                "-C",
                "--init-command",
            ],
            &['c'],
        ) {
            Runs::File(file) => (Kind::Script, last(file)),
            Runs::Command => (Kind::Shell { interactive: false }, own),
            Runs::Nothing => (Kind::Shell { interactive: true }, own),
        };
    }
    if RUN_FILES.iter().any(|runner| is_version_of(&own, runner)) {
        let options = ["-W", "-X", "-r", "--require", "--import", "--loader", "-I"];
        if let Runs::File(file) = runs(words, &options, &['c', 'e', 'm', 'p']) {
            if file.contains("/@anthropic-ai/claude-code/") || last(file) == "claude" {
                return (Kind::ClaudeCode, "claude".into());
            }
            if file.contains("/@openai/codex/") || last(file) == "codex" {
                return (Kind::Codex, "codex".into());
            }
            return (Kind::Script, last(file));
        }
    }
    if own == "electron" {
        // While it runs, it has put all its words into the first one.
        let split = || first.split(' ').map(str::to_owned).collect::<Vec<_>>();
        let words = match words {
            [_] => &split(),
            words => words,
        };
        if let Runs::File(file) = runs(words, &["-r", "--require"], &[])
            && let Some(app) = crate::electron::app(file)
        {
            return (Kind::Other, app);
        }
    }
    let name = if own.is_empty() { short.into() } else { own };
    (Kind::Other, name)
}

enum Runs<'a> {
    File(&'a str),
    /// What to do stands in the words themselves.
    Command,
    Nothing,
}

/// What a shell or something like it was told to run. `with_value` are the options whose next word belongs to them, and
/// `commands` the letters that say that a command follows.
fn runs<'a>(words: &'a [String], with_value: &[&str], commands: &[char]) -> Runs<'a> {
    let mut rest = words.iter().skip(1).map(String::as_str);
    while let Some(word) = rest.next() {
        if word == "--" || word == "-" {
            return rest.next().map_or(Runs::Nothing, Runs::File);
        }
        if !word.starts_with(['-', '+']) {
            return Runs::File(word);
        }
        if with_value.contains(&word) {
            rest.next();
            continue;
        }
        let short = word.starts_with('-') && !word.starts_with("--");
        // Several letters can stand together, as in `bash -lc`.
        let gives = short && word.contains(commands);
        if gives
            || ["--command", "--eval", "--print"]
                .iter()
                .any(|long| word.starts_with(long))
        {
            return Runs::Command;
        }
    }
    Runs::Nothing
}

fn last(path: &str) -> String {
    let path = path.trim_end_matches('/');
    path.rsplit('/').next().unwrap_or(path).to_owned()
}

/// `target/debug/build/ring-0123456789abcdef/build-script-build` is `ring`. Newer versions of Cargo have more folders in between.
fn build_script(program: &str) -> Option<String> {
    let mut parts: Vec<&str> = program.split('/').collect();
    let file = parts.pop()?;
    if !(file.starts_with("build-script-") || file.starts_with("build_script_")) {
        return None;
    }
    let build = parts.iter().rposition(|part| *part == "build")?;
    let package = parts.get(build + 1)?;
    let is_hash = |end: &str| end.len() >= 8 && end.bytes().all(|b| b.is_ascii_hexdigit());
    let name = match package.rsplit_once('-') {
        Some((name, end)) if is_hash(end) => name,
        _ => package,
    };
    (!name.is_empty()).then(|| name.to_owned())
}

impl Kind {
    /// What a sentence calls one with this name. Clean it before it is shown.
    pub fn people(&self, name: &str) -> String {
        for_people(self, name)
    }
}

/// What a sentence calls it.
pub(crate) fn for_people(kind: &Kind, short: &str) -> String {
    match kind {
        Kind::ClaudeCode => "Claude Code".into(),
        Kind::Codex => "Codex".into(),
        Kind::Cargo => "Cargo".into(),
        Kind::BuildScript { project, package } if project.is_empty() => {
            format!("A build script of {package}")
        }
        Kind::BuildScript { project, .. } => format!("A build script of {project}"),
        // Everybody can call a program like that.
        Kind::Doma => format!("A program named {short}"),
        _ if short.is_empty() => "A program".into(),
        _ => short.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn known(program: &str, words: &[&str]) -> (Kind, String) {
        let words: Vec<String> = words.iter().map(|word| word.to_string()).collect();
        of("short", Some(Path::new(program)), &words)
    }

    fn shell(interactive: bool, name: &str) -> (Kind, String) {
        (Kind::Shell { interactive }, name.into())
    }

    #[test]
    fn a_shell_waits_for_somebody_or_not() {
        let typed = shell(true, "bash");
        assert_eq!(known("/nix/store/b/bin/bash", &["bash"]), typed);
        assert_eq!(known("/bin/bash", &["-bash"]), typed);
        assert_eq!(
            known("/bin/bash", &["bash", "--rcfile", "/tmp/nix-shell.x"]),
            typed
        );
        assert_eq!(known("/bin/bash", &["bash", "-i"]), typed);
        assert_eq!(
            known("/bin/bash", &["bash", "-c", "sudo ls"]),
            shell(false, "bash")
        );
        assert_eq!(
            known("/bin/bash", &["bash", "-lc", "sudo ls"]),
            shell(false, "bash")
        );
        assert_eq!(
            known("/bin/fish", &["fish", "--command=ls"]),
            shell(false, "fish")
        );
        assert_eq!(
            known("/bin/fish", &["fish", "-C", "echo hi"]),
            shell(true, "fish")
        );
        let script = (Kind::Script, "install.sh".into());
        assert_eq!(known("/bin/sh", &["/bin/sh", "./install.sh", "-y"]), script);
        assert_eq!(known("/bin/bash", &["bash", "-e", "x/install.sh"]), script);
        assert_eq!(known("/bin/bash", &["bash", "--", "install.sh"]), script);
        assert_eq!(known("/bin/zsh-5.9", &["zsh"]).1, "zsh-5.9");
    }

    /// Programs that run files in another language. `only_rust` would take their usual places for a call.
    const NODE: &str = "/opt/node";
    const PYTHON: &str = "/opt/python3.13";

    #[test]
    fn agents_are_known_however_they_run() {
        let claude = (Kind::ClaudeCode, "claude".into());
        for (program, words) in [
            (
                "/nix/store/c-claude-code-2.1/bin/.claude-wrapped",
                vec!["claude"],
            ),
            (
                "/home/sam/.local/share/claude/versions/2.1.331",
                vec!["claude"],
            ),
            (
                NODE,
                vec![
                    "",
                    "--no-warnings",
                    "/usr/lib/node_modules/@anthropic-ai/claude-code/cli.js",
                ],
            ),
            (NODE, vec!["", "/home/sam/.npm/bin/claude"]),
        ] {
            assert_eq!(known(program, &words), claude, "{program}");
        }
        assert_eq!(
            known("/nix/store/c/bin/codex-code-mode-host", &[]).0,
            Kind::Codex
        );
        assert_eq!(
            known("/run/doma/cargo/bin/doma-cargo", &["cargo"]).0,
            Kind::Cargo
        );
        assert_eq!(
            known(PYTHON, &["", "-W", "ignore", "tools/deploy"]),
            (Kind::Script, "deploy".into())
        );
        assert_eq!(
            known(PYTHON, &["", "-c", "x"]),
            (Kind::Other, "python3.13".into())
        );
    }

    #[test]
    fn an_app_in_electron_has_a_name_of_its_own() {
        let electron = "/nix/store/27z4abpj58vk36jj4xmvnlfai2q3rnb1-electron-unwrapped-45.8.2/libexec/electron/electron";
        let app = "/nix/store/l9hmp8ang4mkrmh7pngq6akgr8rhj3hg-signal-desktop-8.39.3/share/signal-desktop/app.asar";
        let words = ["electron", "--password-store=gnome-libsecret", app, "x"];
        let signal = (Kind::Other, "signal-desktop".to_owned());
        assert_eq!(known(electron, &words), signal);
        assert_eq!(
            known(electron, &["electron", "--type=zygote"]).1,
            "electron"
        );
        let later = format!("{electron} --password-store=gnome-libsecret --no-sandbox {app}");
        assert_eq!(known(electron, &[&later]), signal);
        assert_eq!(known(electron, &["electron --type=zygote"]).1, "electron");
        // An app can't call itself Claude Code or Doma by its folder alone.
        let claude = known(electron, &["electron", "/home/sam/claude/main.js"]);
        assert_eq!(claude, (Kind::Other, "claude".into()));
    }

    #[test]
    fn a_build_script_has_the_name_of_its_crate() {
        for place in [
            "/home/sam/shop/target/debug/build/ring-0123456789abcdef/build-script-build",
            "/home/sam/shop/target/debug/build/ring/0123456789abcdef/out/build-script-main",
        ] {
            let (kind, name) = known(place, &[place]);
            assert!(
                matches!(&kind, Kind::BuildScript { package, .. } if package == "ring"),
                "{kind:?}"
            );
            assert_eq!(name, "build script of ring");
            assert_eq!(for_people(&kind, &name), "A build script of ring");
        }
        assert_eq!(known("/usr/bin/build-script-build", &[]).0, Kind::Other);
    }

    #[test]
    fn names_are_what_people_type() {
        let coreutils = Path::new("/nix/store/g/bin/coreutils");
        assert_eq!(
            of("cat", Some(coreutils), &["cat".into(), "x".into()]).1,
            "cat"
        );
        assert_eq!(
            known("/nix/store/g/bin/.gimp-3.0-wrapped", &[]).1,
            "gimp-3.0"
        );
        assert_eq!(
            known("/home/sam/shop/target/debug/shop (deleted)", &[]).1,
            "shop"
        );
        // Nobody but root may see the file of a program that runs as somebody else.
        assert_eq!(of("greetd", None, &[]), (Kind::Other, "greetd".into()));
        assert_eq!(of("sudo", None, &["sudo".into(), "ls".into()]).1, "sudo");
        assert_eq!(of("x", None, &["-bash".into()]), shell(true, "bash"));
    }
}
