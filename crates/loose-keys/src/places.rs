//! Where programs are known to keep their keys, and where nobody has to look. A new place is a line here.
//!
//! All paths are as seen from the home folder.

use crate::way::Way;

/// A file in which a program keeps its key.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Place {
    pub path: &'static str,
    /// What the key is called, if its own look doesn't say so.
    pub what: &'static str,
    pub way: Way,
    /// The programs that need this file. Protected files proposes them.
    pub programs: &'static [&'static str],
}

const fn place(
    path: &'static str,
    what: &'static str,
    way: Way,
    programs: &'static [&'static str],
) -> Place {
    Place {
        path,
        what,
        way,
        programs,
    }
}

/// The program can't do without this file, so its key can't move.
const NEEDED: Way = Way::Stays(crate::way::Why::Needed);

/// The known files.
pub const PLACES: &[Place] = &[
    place(
        ".cargo/credentials.toml",
        "Cargo token",
        Way::Cargo,
        &["cargo"],
    ),
    place(".cargo/credentials", "Cargo token", Way::Cargo, &["cargo"]),
    place(
        ".aws/credentials",
        "AWS key",
        Way::Aws,
        &["aws", "terraform"],
    ),
    place(
        ".docker/config.json",
        "Docker password",
        Way::Docker,
        &["docker"],
    ),
    place(
        ".config/containers/auth.json",
        "Docker password",
        Way::Docker,
        &["podman", "skopeo", "buildah"],
    ),
    place(".git-credentials", "Git password", Way::Git, &["git"]),
    place(
        ".config/git/credentials",
        "Git password",
        Way::Git,
        &["git"],
    ),
    place(".config/gh/hosts.yml", "GitHub token", Way::GitHub, &["gh"]),
    place(".npmrc", "npm token", Way::Npm, &["npm", "pnpm", "yarn"]),
    place(".pypirc", "PyPI token", Way::PyPi, &["twine", "uv"]),
    place(
        ".config/hcloud/cli.toml",
        "Hetzner token",
        Way::Hetzner,
        &["hcloud"],
    ),
    place(".netrc", "Password", NEEDED, &["curl", "git"]),
    place(
        ".kube/config",
        "Kubernetes key",
        NEEDED,
        &["kubectl", "helm", "k9s"],
    ),
    place(
        ".config/gcloud/application_default_credentials.json",
        "Google key",
        NEEDED,
        &["gcloud", "terraform"],
    ),
    place(
        ".config/gcloud/credentials.db",
        "Google key",
        NEEDED,
        &["gcloud", "gsutil", "bq"],
    ),
    place(
        ".pgpass",
        "Password",
        NEEDED,
        &["psql", "pg_dump", "pg_restore"],
    ),
    place(".my.cnf", "Password", NEEDED, &["mysql", "mysqldump"]),
    place(".s3cfg", "AWS key", NEEDED, &["s3cmd"]),
    place(".vault-token", "Vault token", NEEDED, &["vault"]),
    place(
        ".terraform.d/credentials.tfrc.json",
        "Terraform token",
        NEEDED,
        &["terraform", "tofu"],
    ),
    place(
        ".config/glab-cli/config.yml",
        "GitLab token",
        NEEDED,
        &["glab"],
    ),
    place(
        ".gem/credentials",
        "RubyGems key",
        NEEDED,
        &["gem", "bundle"],
    ),
    place(
        ".fly/config.yml",
        "Fly.io token",
        NEEDED,
        &["fly", "flyctl"],
    ),
    place(
        ".claude/.credentials.json",
        "Claude Code sign-in",
        NEEDED,
        &["claude"],
    ),
    place(".codex/auth.json", "Codex sign-in", NEEDED, &["codex"]),
    place(".bash_history", "", Way::History, &["bash"]),
    place(".zsh_history", "", Way::History, &["zsh"]),
    place(".histfile", "", Way::History, &["zsh"]),
    place(
        ".local/share/fish/fish_history",
        "",
        Way::History,
        &["fish"],
    ),
    place(".local/share/bash/history", "", Way::History, &["bash"]),
    place(".local/state/bash/history", "", Way::History, &["bash"]),
    place(".local/state/zsh/history", "", Way::History, &["zsh"]),
    place(".psql_history", "", Way::History, &["psql"]),
    place(".mysql_history", "", Way::History, &["mysql"]),
    place(".python_history", "", Way::History, &["python3"]),
    place(".node_repl_history", "", Way::History, &["node"]),
];

pub fn known(path: &str) -> Option<&'static Place> {
    PLACES.iter().find(|place| place.path == path)
}

/// Folders with these names have nothing that the owner has put there: what builds made, copies of other people's packages, and
/// what browsers and apps like them have stored.
const NEVER: &[&str] = &[
    "target",
    "node_modules",
    "bower_components",
    "vendor",
    "venv",
    ".venv",
    "site-packages",
    "__pycache__",
    ".tox",
    ".mypy_cache",
    ".pytest_cache",
    ".ruff_cache",
    ".next",
    ".nuxt",
    ".svelte-kit",
    ".parcel-cache",
    ".turbo",
    ".yarn",
    ".pnpm-store",
    ".gradle",
    ".terraform",
    ".direnv",
    ".hg",
    ".svn",
    ".jj",
    ".cache",
    "Cache",
    "Cache_Data",
    "CacheStorage",
    "CachedData",
    "Code Cache",
    "GPUCache",
    "Local Storage",
    "Session Storage",
    "IndexedDB",
    "Service Worker",
    "blob_storage",
    "Crashpad",
];

/// Folders whose programs guard what is in them, or in which only programs write. **What agents have written down about their work
/// is left out on purpose:** it changes all the time, and nothing in it could move.
const CLOSED: &[&str] = &[
    // Browsers and mail.
    ".mozilla",
    ".thunderbird",
    ".librewolf",
    ".floorp",
    ".zen",
    ".config/mozilla",
    ".config/google-chrome",
    ".config/google-chrome-beta",
    ".config/google-chrome-unstable",
    ".config/chromium",
    ".config/BraveSoftware",
    ".config/vivaldi",
    ".config/opera",
    ".config/microsoft-edge",
    // What keeps passwords and has a lock of its own.
    ".gnupg",
    ".password-store",
    ".local/share/keyrings",
    ".config/1Password",
    ".config/op",
    ".local/share/TelegramDesktop",
    // Doma's own, and apps in rooms with what belongs to them alone.
    ".local/share/doma",
    ".local/state/doma",
    ".var/app",
    "snap",
    // What was thrown away.
    ".local/share/Trash",
    // Packages and tools.
    ".cargo/registry",
    ".cargo/git",
    ".cargo/bin",
    ".rustup",
    ".npm",
    ".bun",
    ".deno",
    ".nvm",
    ".pyenv",
    ".rbenv",
    ".sdkman",
    ".m2/repository",
    ".android",
    ".vscode/extensions",
    ".vscode-oss/extensions",
    "go/pkg",
    ".local/share/pnpm",
    ".local/share/uv",
    ".local/share/nvim",
    ".local/share/containers",
    ".local/share/docker",
    ".local/share/flatpak",
    ".local/share/Steam",
    ".local/share/lutris",
    ".steam",
    ".wine",
    // Agents.
    ".claude",
    ".codex",
    ".gemini",
    ".cursor",
];

/// Whether the walk goes into this folder. `path` is from the home folder.
pub(crate) fn is_open(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    !NEVER.contains(&name) && !name.starts_with(".Trash-") && !CLOSED.contains(&path)
}

/// Endings of files in which nobody looks for a key: they aren't text, or they are made by a program from something else.
const OTHER: &[&str] = &[
    "7z", "a", "aac", "ai", "apk", "appimage", "avi", "avif", "bin", "blend", "bmp", "bz2",
    "class", "crate", "crt", "css", "csv", "deb", "dll", "doc", "docx", "ear", "eot", "eps",
    "epub", "exe", "flac", "gif", "gz", "heic", "htm", "html", "icns", "ico", "img", "iso", "jar",
    "jpeg", "jpg", "jsonl", "lock", "log", "lz4", "m4a", "m4v", "map", "mid", "mkv", "mov", "mp3",
    "mp4", "mpg", "o", "odp", "ods", "odt", "ogg", "opus", "otf", "pack", "pdb", "pdf", "png",
    "ppt", "pptx", "psd", "pub", "pyc", "qcow2", "raw", "rlib", "rmeta", "rpm", "so", "sqlite",
    "squashfs", "srt", "svg", "swp", "tar", "tgz", "tif", "tiff", "torrent", "ttf", "vdi", "vtt",
    "war", "wasm", "wav", "webm", "webp", "whl", "woff", "woff2", "xcf", "xls", "xlsx", "xz",
    "zip", "zst",
];

/// Files that a program wrote about packages. They are long and full of checksums.
const LISTS: &[&str] = &[
    "package-lock.json",
    "pnpm-lock.yaml",
    "npm-shrinkwrap.json",
    "go.sum",
];

/// What the name of a file says about it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Interest {
    None,
    /// Any small text. Only a key that can be nothing else counts there.
    Text,
    /// A file that exists for such values: `.env` and the like. A password with a telling name counts, too.
    Values,
}

pub(crate) fn interest(name: &str) -> Interest {
    let lower = name.to_ascii_lowercase();
    if is_env(&lower) {
        return Interest::Values;
    }
    // `.config` of a build has no ending.
    let end = lower
        .trim_start_matches('.')
        .rsplit_once('.')
        .map_or("", |(_, end)| end);
    match OTHER.contains(&end)
        || LISTS.contains(&&*lower)
        || lower.contains(".min.")
        || lower.ends_with(".doma-new")
    {
        true => Interest::None,
        false => Interest::Text,
    }
}

/// `.env`, `.env.local`, `shop.env`, `.envrc`. Those that show how one should look aren't.
pub(crate) fn is_env(name: &str) -> bool {
    let mut parts = name.split('.').skip(usize::from(name.starts_with('.')));
    let example = [
        "example", "sample", "template", "dist", "defaults", "schema",
    ];
    let is_example = name
        .split(['.', '-', '_'])
        .any(|part| example.contains(&part));
    let first = parts.next().unwrap_or_default();
    let is_env =
        name.starts_with('.') && matches!(first, "env" | "envrc") || name.ends_with(".env");
    is_env && !is_example
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn places_are_named_once_and_from_the_home_folder() {
        for (at, place) in PLACES.iter().enumerate() {
            assert!(!place.path.starts_with(['/', '~']), "{}", place.path);
            assert!(
                PLACES[at + 1..]
                    .iter()
                    .all(|other| other.path != place.path),
                "{}",
                place.path
            );
            assert!(!place.programs.is_empty(), "{}", place.path);
        }
        assert_eq!(
            known(".aws/credentials").unwrap().programs,
            ["aws", "terraform"]
        );
        assert!(known("Projects/.aws/credentials").is_none());
    }

    #[test]
    fn folders_that_nobody_filled_by_hand_are_left_out() {
        for closed in [
            "Projects/shop/target",
            "web/node_modules",
            ".cache",
            ".mozilla",
            ".local/share/Trash",
            "disk/.Trash-1000",
            ".claude",
        ] {
            assert!(!is_open(closed), "{closed}");
        }
        for open in [
            "Projects",
            "Projects/targets",
            ".config",
            ".config/hcloud",
            "Backup/.mozilla",
            "Documents",
            ".ssh",
        ] {
            assert!(is_open(open), "{open}");
        }
    }

    #[test]
    fn names_say_what_a_file_is_for() {
        for values in [
            ".env",
            ".env.local",
            ".envrc",
            "shop.env",
            ".ENV",
            ".env.production.local",
        ] {
            assert_eq!(interest(values), Interest::Values, "{values}");
        }
        for text in [
            "notes.txt",
            "id_rsa",
            "config.toml",
            ".env.example",
            "env.rs",
            "shop-1f3c.json",
            ".npmrc",
            "environment",
        ] {
            assert_eq!(interest(text), Interest::Text, "{text}");
        }
        for none in [
            "holiday.JPG",
            "Cargo.lock",
            "package-lock.json",
            "app.min.js",
            ".id_rsa.doma-new",
            "id_rsa.pub",
        ] {
            assert_eq!(interest(none), Interest::None, "{none}");
        }
    }
}
