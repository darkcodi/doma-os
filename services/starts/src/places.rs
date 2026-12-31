//! Every place in a home folder from which something starts by itself, or in place of what its owner starts.
//!
//! The list comes from the programs themselves and their documentation, not from memory: `systemd-analyze --user unit-paths`, the
//! files that `/etc/profile` and `/etc/bashrc` of NixOS read, `git help -c`, the reference of Cargo, and those of Claude Code and Codex.
//!
//! **What isn't in it, and why:**
//!
//! - `~/.config/autostart`: nothing in Doma reads it. What starts at sign-in is in the profile, and a profile is a declaration.
//! - The apps and the settings of the profile, for the same reason. A change to it shows among Your changes.
//! - Programs that somebody starts by a name that the system doesn't have, such as `~/.cargo/bin/shop`, and menu entries of their
//!   own. They take nobody's place, and they change with every update.
//! - `~/.ssh/authorized_keys`: it starts nothing, and without it somebody who works from another computer is locked out.
//! - Projects, with their hooks and their `.envrc`. Direnv's list of allowed ones only names files in there, and grows with every change of
//!   one. So it is in here and never put away, see [`stays`].
//! - What apps in a room have. They have a home folder of their own, and overrides of Flatpak count for nobody, because Doma runs
//!   apps from Flathub in rooms, too.
//! - Plugins that programs get and update by themselves. What turns one on is a setting, and settings are in the list.
//! - cron and at: neither is in Doma.

use crate::settings::{Format, Setting};

/// What it is, for words and pictures. What starts without anybody's doing comes first.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "kebab-case")]
pub enum What {
    /// systemd or the message bus starts it.
    Service,
    /// A shell reads it.
    Shell,
    /// It has the name of a program of the system.
    Program,
    /// It has the name of a menu entry of the system.
    App,
    /// A program that somebody uses reads it, and does what it says.
    Settings,
    /// One of the others starts it.
    Script,
}

/// What in a file counts.
#[derive(Debug, Clone, Copy)]
pub enum Counts {
    /// Every letter.
    All,
    /// The file goes as a whole, but only a change in such lines is one.
    Lines(fn(&str) -> bool),
    /// Single settings, which go one by one. The rest of the file changes all the time.
    Settings(Format, &'static [Setting]),
    /// It is only about a program if the system has one of that name.
    NameOfProgram,
    /// The same for the entries of the Start menu.
    NameOfApp,
    /// What somebody has installed with Nix by hand: one link to all of it.
    NixProfile,
}

#[derive(Debug, Clone, Copy)]
pub struct Place {
    /// Below the home folder. `*` stands for any part of a name, and `**` at the end for everything below a folder.
    pub at: &'static str,
    /// Only names with one of these endings. Without any, all of them.
    pub ends: &'static [&'static str],
    pub what: What,
    pub counts: Counts,
}

const fn all(what: What, at: &'static str, ends: &'static [&'static str]) -> Place {
    Place {
        at,
        ends,
        what,
        counts: Counts::All,
    }
}

const fn shell(at: &'static str) -> Place {
    all(What::Shell, at, &[])
}

const fn file(at: &'static str) -> Place {
    all(What::Settings, at, &[])
}

const fn lines(at: &'static str, starts: fn(&str) -> bool) -> Place {
    Place {
        at,
        ends: &[],
        what: What::Settings,
        counts: Counts::Lines(starts),
    }
}

const fn settings(at: &'static str, format: Format, settings: &'static [Setting]) -> Place {
    Place {
        at,
        ends: &[],
        what: What::Settings,
        counts: Counts::Settings(format, settings),
    }
}

const fn programs(at: &'static str) -> Place {
    Place {
        at,
        ends: &[],
        what: What::Program,
        counts: Counts::NameOfProgram,
    }
}

const fn nix_profile(at: &'static str) -> Place {
    Place {
        at,
        ends: &[],
        what: What::Program,
        counts: Counts::NixProfile,
    }
}

/// What systemd takes for a unit, and the additions to one. It ignores every other name.
const UNITS: &[&str] = &[
    ".service",
    ".socket",
    ".timer",
    ".path",
    ".target",
    ".mount",
    ".automount",
    ".swap",
    ".slice",
    ".scope",
    ".device",
    ".conf",
];
const QUADLETS: &[&str] = &[
    ".container",
    ".volume",
    ".network",
    ".kube",
    ".image",
    ".build",
    ".pod",
    ".conf",
];
const CONF: &[&str] = &[".conf"];
const FISH: &[&str] = &[".fish"];
const NU: &[&str] = &[".nu"];
const LUA: &[&str] = &[".lua"];
const VIM: &[&str] = &[".vim", ".lua"];
const NIX: &[&str] = &[".nix"];
const SERVICE: &[&str] = &[".service"];

pub const PLACES: &[Place] = &[
    // Whatever starts without anybody's doing comes first: if there is time for only a part, then for this one.
    all(What::Service, ".config/systemd/user/**", UNITS),
    all(What::Service, ".config/systemd/user.control/**", UNITS),
    all(What::Service, ".config/systemd/user.attached/**", UNITS),
    all(What::Service, ".config/systemd/user.conf", &[]),
    all(What::Service, ".config/systemd/user.conf.d/*", CONF),
    all(What::Service, ".local/share/systemd/user/**", UNITS),
    // The folders for apps from files and from Flathub are on the path of every session, and systemd looks in there, too.
    all(
        What::Service,
        ".local/share/doma/downloads/systemd/user/**",
        UNITS,
    ),
    all(
        What::Service,
        ".local/share/doma/flathub/systemd/user/**",
        UNITS,
    ),
    all(What::Service, ".config/containers/systemd/**", QUADLETS),
    all(What::Service, ".config/environment.d/*", CONF),
    all(What::Service, ".local/share/dbus-1/services/*", SERVICE),
    all(
        What::Service,
        ".local/share/doma/downloads/dbus-1/services/*",
        SERVICE,
    ),
    all(
        What::Service,
        ".local/share/doma/flathub/dbus-1/services/*",
        SERVICE,
    ),
    // The sound service runs programs that its settings name, and scripts.
    all(What::Service, ".config/pipewire/**", CONF),
    all(What::Service, ".config/wireplumber/**", &[".conf", ".lua"]),
    all(
        What::Service,
        ".local/share/wireplumber/**",
        &[".conf", ".lua"],
    ),
    // Shells.
    shell(".bashrc"),
    shell(".bash_profile"),
    shell(".bash_login"),
    shell(".profile"),
    shell(".bash_logout"),
    shell(".bash_aliases"),
    shell(".bash_completion"),
    shell(".config/bash_completion"),
    all(What::Shell, ".local/share/bash-completion/**", &[]),
    shell(".inputrc"),
    shell(".zshenv"),
    shell(".zprofile"),
    shell(".zshrc"),
    shell(".zlogin"),
    shell(".zlogout"),
    // Many people have them here, because of `ZDOTDIR`.
    shell(".config/zsh/.zshenv"),
    shell(".config/zsh/.zprofile"),
    shell(".config/zsh/.zshrc"),
    shell(".config/zsh/.zlogin"),
    shell(".config/zsh/.zlogout"),
    shell(".config/fish/config.fish"),
    all(What::Shell, ".config/fish/conf.d/*", FISH),
    all(What::Shell, ".config/fish/functions/*", FISH),
    all(What::Shell, ".config/fish/completions/*", FISH),
    all(What::Shell, ".local/share/fish/vendor_conf.d/*", FISH),
    all(What::Shell, ".local/share/fish/vendor_functions.d/*", FISH),
    all(
        What::Shell,
        ".local/share/fish/vendor_completions.d/*",
        FISH,
    ),
    lines(".config/fish/fish_variables", fish_variable),
    all(What::Shell, ".config/nushell/*", NU),
    all(What::Shell, ".config/nushell/autoload/*", NU),
    all(What::Shell, ".local/share/nushell/vendor/autoload/*", NU),
    all(What::Shell, ".config/powershell/*", &[".ps1"]),
    shell(".config/elvish/rc.elv"),
    shell(".xonshrc"),
    shell(".config/xonsh/rc.xsh"),
    shell(".tmux.conf"),
    shell(".config/tmux/tmux.conf"),
    shell(".screenrc"),
    shell(".lesskey"),
    shell(".config/lesskey"),
    shell(".direnvrc"),
    shell(".config/direnv/direnvrc"),
    all(What::Shell, ".config/direnv/lib/*", &[".sh"]),
    all(What::Shell, ".local/share/direnv/allow/*", &[]),
    file(".config/direnv/direnv.toml"),
    file(".config/direnv/config.toml"),
    // In place of what the system has. The first three folders are only on the path if a shell file puts them there, as most do.
    programs(".local/bin/*"),
    programs(".cargo/bin/*"),
    programs("bin/*"),
    nix_profile(".nix-profile"),
    nix_profile(".local/state/nix/profile"),
    Place {
        at: ".local/share/applications/**",
        ends: &[".desktop"],
        what: What::App,
        counts: Counts::NameOfApp,
    },
    // Programs that people use all day, and that start others.
    settings(".gitconfig", Format::Git, &[]),
    settings(".config/git/config", Format::Git, &[]),
    lines(".ssh/config", ssh),
    file(".ssh/rc"),
    settings(".cargo/config.toml", Format::Toml, CARGO),
    settings(".cargo/config", Format::Toml, CARGO),
    settings(".claude/settings.json", Format::Json, CLAUDE),
    settings(".claude/settings.local.json", Format::Json, CLAUDE),
    settings(".claude.json", Format::Json, CLAUDE_STATE),
    settings(".codex/config.toml", Format::Toml, CODEX),
    settings(".codex/*.config.toml", Format::Toml, CODEX),
    file(".codex/hooks.json"),
    settings(".gemini/settings.json", Format::Json, OTHER_AGENTS),
    settings(".cursor/mcp.json", Format::Json, OTHER_AGENTS),
    file(".cursor/hooks.json"),
    file(".config/nix/nix.conf"),
    file(".config/nix/registry.json"),
    file(".config/nixpkgs/config.nix"),
    file(".config/nixpkgs/overlays.nix"),
    all(What::Settings, ".config/nixpkgs/overlays/**", NIX),
    file(".config/containers/containers.conf"),
    lines(".npmrc", npm),
    lines(".config/pnpm/rc", npm),
    lines(".yarnrc", npm),
    lines(".yarnrc.yml", npm),
    file(".npm-init.js"),
    all(
        What::Settings,
        ".local/lib/python3*/site-packages/*",
        &[".pth", "usercustomize.py", "sitecustomize.py"],
    ),
    lines(".gnupg/gpg.conf", gnupg),
    lines(".gnupg/gpg-agent.conf", gnupg),
    lines(".gnupg/scdaemon.conf", gnupg),
    lines(".gnupg/dirmngr.conf", gnupg),
    lines(".gnupg/common.conf", gnupg),
    lines(".config/gtk-3.0/settings.ini", gtk),
    lines(".config/gtk-4.0/settings.ini", gtk),
    lines(".gtkrc-2.0", gtk),
    file(".gdbinit"),
    file(".config/gdb/gdbinit"),
    file(".config/gdb/gdbearlyinit"),
    file(".lldbinit"),
    file(".sqliterc"),
    file(".psqlrc"),
    file(".irbrc"),
    file(".Rprofile"),
    file(".julia/config/startup.jl"),
    // Editors.
    file(".vimrc"),
    file(".gvimrc"),
    file(".exrc"),
    file(".vim/vimrc"),
    all(What::Settings, ".vim/plugin/**", VIM),
    all(What::Settings, ".vim/ftplugin/**", VIM),
    all(What::Settings, ".vim/autoload/**", VIM),
    all(What::Settings, ".vim/after/**", VIM),
    file(".config/nvim/init.vim"),
    file(".config/nvim/init.lua"),
    all(What::Settings, ".config/nvim/plugin/**", VIM),
    all(What::Settings, ".config/nvim/ftplugin/**", VIM),
    all(What::Settings, ".config/nvim/autoload/**", VIM),
    all(What::Settings, ".config/nvim/after/**", VIM),
    all(What::Settings, ".config/nvim/lsp/**", LUA),
    all(What::Settings, ".config/nvim/lua/**", LUA),
    file(".emacs"),
    file(".emacs.el"),
    file(".emacs.d/early-init.el"),
    file(".emacs.d/init.el"),
    file(".config/emacs/early-init.el"),
    file(".config/emacs/init.el"),
];

/// What the start of the computer leaves where it is, and Control Panel doesn't list: which `.envrc` direnv may run. Somebody who works with it
/// changes one of them every other day. The guard looks at them before it believes that somebody has typed something ([`crate::shells`]).
pub fn stays(path: &str) -> bool {
    path.starts_with(".local/share/direnv/allow")
}

const fn set(path: &'static str) -> Setting {
    Setting(path)
}

const CARGO: &[Setting] = &[
    set("build.rustc"),
    set("build.rustc-wrapper"),
    set("build.rustc-workspace-wrapper"),
    set("build.rustdoc"),
    set("build.rustflags"),
    set("build.rustdocflags"),
    set("target.*.runner"),
    set("target.*.linker"),
    set("target.*.rustflags"),
    set("host.*"),
    set("doc.browser"),
    set("credential-alias.*"),
    set("registry.credential-provider"),
    set("registry.global-credential-providers"),
    set("registries.*.credential-provider"),
    set("env.*"),
    set("alias.*"),
    // Code from another place than the one that everybody means.
    set("source.*"),
    set("patch.*"),
    set("paths"),
    set("include"),
];

const CLAUDE: &[Setting] = &[
    set("hooks.*"),
    set("statusLine"),
    set("subagentStatusLine"),
    set("fileSuggestion"),
    set("apiKeyHelper"),
    set("awsAuthRefresh"),
    set("awsCredentialExport"),
    set("gcpAuthRefresh"),
    set("otelHeadersHelper"),
    set("customHeadersHelper"),
    set("env.*"),
    set("mcpServers.*"),
    set("enabledPlugins.*"),
    set("prependPlugins"),
    set("appendPlugins"),
    set("extraKnownMarketplaces.*"),
];

const CLAUDE_STATE: &[Setting] = &[set("mcpServers.*"), set("projects.*.mcpServers.*")];

const CODEX: &[Setting] = &[
    set("notify"),
    set("hooks.*"),
    set("mcp_servers.*"),
    set("plugins.*"),
    set("marketplaces.*"),
    set("model_providers.*"),
    set("otel"),
    set("shell_environment_policy"),
    set("desktop.custom_file_handlers.*"),
];

const OTHER_AGENTS: &[Setting] = &[
    set("hooks.*"),
    set("mcpServers.*"),
    set("tools.discoveryCommand"),
    set("tools.callCommand"),
];

/// The first word of a line, in small letters. OpenSSH takes it in quotes, too, and with `=` right after it.
fn first_word(line: &str) -> String {
    let start = line.trim_start_matches(|c: char| c.is_whitespace() || c == '"' || c == '\'');
    let word = start
        .split(|c: char| c.is_whitespace() || matches!(c, '=' | '"' | '\'' | ':'))
        .next()
        .unwrap_or_default();
    word.to_ascii_lowercase()
}

fn ssh(line: &str) -> bool {
    match first_word(line).as_str() {
        "proxycommand"
        | "localcommand"
        | "permitlocalcommand"
        | "knownhostscommand"
        | "remotecommand"
        | "include"
        | "pkcs11provider"
        | "securitykeyprovider"
        | "xauthlocation" => true,
        "match" => line.to_ascii_lowercase().contains("exec"),
        _ => false,
    }
}

fn npm(line: &str) -> bool {
    let word = first_word(line);
    matches!(
        word.as_str(),
        "script-shell"
            | "shell"
            | "git"
            | "node-options"
            | "node-gyp"
            | "init-module"
            | "init.module"
            | "editor"
            | "viewer"
            | "browser"
            | "onload-script"
            | "prefix"
            | "globalconfig"
            | "userconfig"
            | "pnpmfile"
            | "global-pnpmfile"
            | "yarn-path"
            | "yarnpath"
            | "path"
            | "-"
    )
}

fn gnupg(line: &str) -> bool {
    let word = first_word(line);
    [
        "program",
        "exec",
        "viewer",
        "driver",
        "extension",
        "options",
    ]
    .iter()
    .any(|part| word.contains(part))
}

fn gtk(line: &str) -> bool {
    line.to_ascii_lowercase().contains("modules") || first_word(line) == "include"
}

/// fish writes its own choices into this file, such as colors. What it gives to other programs, and where it looks for some, counts.
fn fish_variable(line: &str) -> bool {
    line.trim_start().starts_with("SETUVAR")
        && [
            "--export",
            "fish_user_paths",
            "fish_function_path",
            "fish_complete_path",
            "PATH",
        ]
        .iter()
        .any(|word| line.contains(word))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_are_known_in_every_way_to_write_them() {
        for line in [
            "ProxyCommand /tmp/x",
            "\t proxycommand=/tmp/x",
            "\"ProxyCommand\" /tmp/x",
            "Match host x exec \"/tmp/x\"",
            "Match EXEC=/tmp/x",
            "Include ~/other",
        ] {
            assert!(ssh(line), "{line}");
        }
        for line in [
            "# ProxyCommand x",
            "HostName example.org",
            "Match host x",
            "",
        ] {
            assert!(!ssh(line), "{line}");
        }
        assert!(npm("script-shell=/tmp/x") && npm("node-options = -r /tmp/x"));
        assert!(!npm("//registry.example.org/:_authToken=x"));
        assert!(gnupg("pinentry-program /tmp/x") && !gnupg("default-cache-ttl 60"));
        assert!(gtk("gtk-modules=/tmp/x.so") && !gtk("gtk-font-name=Tahoma 9"));
        assert!(fish_variable("SETUVAR --export LD_PRELOAD:/tmp/x"));
        assert!(!fish_variable("SETUVAR fish_color_error:red"));
    }

    #[test]
    fn every_place_is_below_the_home_folder() {
        for place in PLACES {
            assert!(!place.at.starts_with('/') && !place.at.contains(".."));
            let inside = place.at.trim_end_matches("/**");
            assert!(!inside.contains("**"), "{} has ** in its middle", place.at);
        }
    }
}
