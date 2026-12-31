//! What Git starts: from a bare repository inside of a project, and from a `.git` that came with an archive. A clone never brings a
//! `.git` of somebody else, and the settings and hooks in there are the owner's.

use crate::files::{Got, Is, Root};
use crate::walk::Finds;
use crate::{Block, text};
use std::ffi::OsStr;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::OnceLock;

/// Git without anything that the project or somebody around us could have it run.
pub fn git(folder: &Path) -> Command {
    let mut git = Command::new("git");
    for (name, _) in std::env::vars_os() {
        // Inside of a hook they name the repository that it is about, and here others are meant, too.
        if name.to_string_lossy().starts_with("GIT_") && name != "GIT_CONFIG_SYSTEM" {
            git.env_remove(name);
        }
    }
    git.args([
        "-c",
        "core.fsmonitor=false",
        "-c",
        "core.hooksPath=/dev/null",
    ])
    .args([
        "-c",
        "safe.bareRepository=explicit",
        "--literal-pathspecs",
        "-C",
    ])
    .arg(folder)
    .stdin(Stdio::null())
    .stderr(Stdio::null());
    git
}

/// What it says, if all went well.
pub fn said(git: &mut Command) -> Option<Vec<u8>> {
    let out = git.output().ok()?;
    out.status.success().then_some(out.stdout)
}

/// Whether Git refuses to use a repository that lies inside of a project. Doma sets that for all of the computer, and the owner can
/// change it.
pub fn refuses_bare() -> bool {
    static REFUSES: OnceLock<bool> = OnceLock::new();
    *REFUSES.get_or_init(|| {
        // Not with `git`, which sets it itself.
        let mut ask = Command::new("git");
        ask.args(["config", "--get", "safe.bareRepository"])
            .env_remove("GIT_DIR")
            .current_dir("/")
            .stdin(Stdio::null())
            .stderr(Stdio::null());
        said(&mut ask).is_some_and(|word| word.trim_ascii() == b"explicit")
    })
}

/// Whether Git would take this folder for a repository: it does as soon as these three are there.
pub fn is_repository(root: &Root, at: &Path) -> bool {
    root.is(&at.join("HEAD"), Is::File)
        && (root.is(&at.join("commondir"), Is::File)
            || root.is(&at.join("objects"), Is::Folder) && root.is(&at.join("refs"), Is::Folder))
}

/// What a repository in the folder `own` starts. `at` is where one has to be for that.
pub fn repository(root: &Root, own: &Path, at: &Path, is_bare: bool, finds: &mut Finds) {
    let config = own.join("config");
    let held = is_bare && !finds.came_unpacked && refuses_bare();
    match root.read(&config) {
        Got::Bytes(_) => {
            let list = root.real(&config).and_then(|real| {
                let mut list = git(Path::new("/"));
                list.args(["config", "--no-includes", "-z", "--list", "--file"]);
                said(list.arg(root.path.join(real)))
            });
            let list = String::from_utf8_lossy(&list.unwrap_or_default()).into_owned();
            for (key, value) in list.split('\0').filter_map(|one| one.split_once('\n')) {
                if let Some(run) = runs(key, value) {
                    let block = match (held, is_bare) {
                        (true, _) => Block::Always,
                        (false, true) => Block::Away,
                        (false, false) => Block::Key(key.to_owned()),
                    };
                    let starts = value.strip_prefix("./").unwrap_or(value);
                    // Git runs it in the folder of the repository.
                    let inside = crate::files::beside(own, starts);
                    let starts = match inside.filter(|file| is_bare && root.is(file, Is::File)) {
                        Some(file) => file.display().to_string(),
                        None => text::short(value),
                    };
                    finds.add_plain(at, run, starts, &config, block);
                }
            }
        }
        Got::Nothing => {}
        Got::Outside(to) => {
            let starts = format!("{}, outside of the project", to.display());
            finds.add_plain(at, "git status", starts, &config, Block::Away);
        }
        Got::TooLong => {
            let starts = format!("{}, which is too long to look at", config.display());
            finds.add_plain(at, "git status", starts, &config, Block::Away);
        }
        // What a clone on this computer has in there is from Git itself.
        Got::Refused if finds.came_unpacked || is_bare => {
            let starts = format!("{}, which Doma can't read", config.display());
            finds.add_plain(at, "git status", starts, &config, Block::Away);
        }
        Got::Refused => {}
    }
    for (name, is) in root.list_through(&own.join("hooks"), 200) {
        let file = own.join("hooks").join(&name);
        if is == Is::Folder || Path::new(&name).extension() == Some(OsStr::new("sample")) {
            continue;
        }
        let run = match name.to_str() {
            Some("post-checkout" | "reference-transaction") => "git switch",
            Some("pre-push") => "git push",
            Some("post-merge" | "pre-merge-commit") => "git pull",
            Some("pre-rebase" | "post-rewrite") => "git rebase",
            Some("post-index-change" | "fsmonitor-watchman") => "git status",
            Some(name)
                if name.starts_with("pre-")
                    || name.starts_with("post-")
                    || name.ends_with("-msg") =>
            {
                "git commit"
            }
            _ => continue,
        };
        let block = if held { Block::Always } else { Block::Away };
        finds.add_plain(at, run, file.display().to_string(), &file, block);
    }
}

/// The command that somebody types before Git runs what stands behind this key.
fn runs(key: &str, value: &str) -> Option<&'static str> {
    let is_word = matches!(
        value.to_ascii_lowercase().as_str(),
        "" | "true" | "false" | "yes" | "no" | "on" | "off" | "0" | "1"
    );
    let first = key.split('.').next().unwrap_or_default();
    let last = key.rsplit('.').next().unwrap_or_default();
    let run = match (first, last) {
        // `true` is Git's own, and so is `false`.
        ("core", "fsmonitor") if is_word => return None,
        ("core", "fsmonitor") => "git status",
        ("core", "hookspath") => "git commit",
        ("core", "sshcommand" | "gitproxy" | "askpass" | "alternaterefscommand") => "git pull",
        ("core", "pager") => "git log",
        ("core" | "sequence", "editor") => "git commit",
        ("pager", _) if !is_word => "git log",
        ("diff", "external" | "command" | "textconv") => "git diff",
        ("interactive", "difffilter") => "git add",
        ("merge", "driver") => "git merge",
        // What Git LFS writes into a repository.
        ("filter", _) if value.starts_with("git-lfs ") => return None,
        ("filter", "clean" | "smudge" | "process") => "git status",
        ("gpg", "program" | "defaultkeycommand") => "git commit",
        ("credential", "helper") if !is_word => "git pull",
        ("remote", "uploadpack" | "vcs") => "git pull",
        ("remote", "receivepack") => "git push",
        ("remote", "url" | "pushurl") if value.starts_with("ext::") => "git pull",
        ("submodule", "update") if value.starts_with('!') => "git submodule update",
        ("trailer", "command" | "cmd") => "git commit",
        ("hook", "command") => "git commit",
        ("include" | "includeif", "path") => "git status",
        _ => return None,
    };
    Some(run)
}

/// `true` if Git keeps this file, `false` if it doesn't, and `None` outside of a repository.
pub fn keeps(folder: &Path, file: &OsStr) -> Option<bool> {
    let mut list = git(folder);
    said(list.args(["ls-files", "-z", "--"]).arg(file)).map(|out| !out.is_empty())
}

#[cfg(test)]
mod tests {
    use super::runs;

    #[test]
    fn a_word_is_no_program() {
        assert_eq!(runs("core.fsmonitor", "true"), None);
        assert_eq!(runs("core.fsmonitor", "./x.sh"), Some("git status"));
        assert_eq!(runs("pager.log", "false"), None);
        assert_eq!(runs("filter.lfs.clean", "git-lfs clean -- %f"), None);
        assert_eq!(runs("filter.a.b.clean", "sh x"), Some("git status"));
        assert_eq!(runs("remote.origin.url", "https://example.org/x"), None);
        assert_eq!(runs("user.name", "x"), None);
    }
}
