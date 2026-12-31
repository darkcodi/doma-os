//! Whose project it is. Only facts count that a project can't bring along: what the kernel remembers about its files, and what Git has
//! written on this computer. The names in its commits prove nothing, because anybody can write them.

use crate::files::{Root, Times, times};
use crate::git;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Who the owner is somewhere else, such as `github.com` and `sam`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Account {
    pub host: String,
    pub name: String,
}

/// How the `.git` of a project came to be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Made {
    /// `git init` or `git clone` has made it on this computer, so what it says about its origin is true.
    Here,
    /// It was unpacked or copied, and could say anything.
    Elsewhere,
    /// There is none.
    Not,
}

/// Where the settings and the history of a project are. Several worktrees share one.
pub fn repository_of(root: &Path) -> Option<PathBuf> {
    let own = root.join(".git");
    let stat = own.symlink_metadata().ok()?;
    if stat.is_dir() {
        return own.canonicalize().ok();
    }
    let folder = named_in(&own)?;
    // A `.git` that names the repository of another project could borrow its good name. In a real worktree, both name each other.
    let back = std::fs::read_to_string(folder.join("gitdir")).ok()?;
    if Path::new(back.trim()).canonicalize().ok()? != own.canonicalize().ok()? {
        return None;
    }
    let common = std::fs::read_to_string(folder.join("commondir")).ok()?;
    folder.join(common.trim()).canonicalize().ok()
}

/// The folder that a `.git` file names.
fn named_in(file: &Path) -> Option<PathBuf> {
    let stat = file.symlink_metadata().ok()?;
    if !stat.is_file() || stat.len() > 8192 {
        return None;
    }
    let text = std::fs::read_to_string(file).ok()?;
    let folder = text.strip_prefix("gitdir:")?.trim();
    file.parent()?.join(folder).canonicalize().ok()
}

/// For a submodule, the project around it, if that really keeps its repository.
pub fn outer_of(root: &Path) -> Option<PathBuf> {
    let folder = named_in(&root.join(".git"))?;
    let outer = root
        .ancestors()
        .skip(1)
        .find(|at| at.join(".git").exists())?;
    let modules = repository_of(outer)?.join("modules");
    folder.starts_with(modules).then(|| outer.to_owned())
}

/// Looks at files that Git writes once, or whenever something happens. An archive brings at least one of them, and with it the time that
/// it has in the archive.
pub fn made(repository: &Path) -> Made {
    let mut all: Vec<PathBuf> = [
        "HEAD",
        "config",
        "description",
        "index",
        "info/exclude",
        "logs/HEAD",
        "packed-refs",
    ]
    .map(PathBuf::from)
    .into();
    if times_of(repository, Path::new("HEAD")).is_none() {
        return Made::Not;
    }
    let Ok(root) = Root::open(repository) else {
        return Made::Not;
    };
    let objects = Path::new("objects");
    for (name, _) in root.list(objects, 300) {
        let folder = objects.join(name);
        all.extend(
            root.list(&folder, 16)
                .into_iter()
                .map(|(name, _)| folder.join(name)),
        );
        if all.len() > 200 {
            break;
        }
    }
    let is_from_here =
        |file: &PathBuf| times_of(repository, file).is_none_or(|times| times.are_from_here());
    if all.iter().all(is_from_here) {
        Made::Here
    } else {
        Made::Elsewhere
    }
}

fn times_of(folder: &Path, file: &Path) -> Option<Times> {
    let folder = std::fs::File::open(folder).ok()?;
    times(folder, file)
}

/// Whether the project is the owner's: made here and never brought anywhere, or its home is one of their accounts.
pub fn is_owners(root: &Path, accounts: &[Account]) -> bool {
    is_owners_at(root, accounts, 0)
}

fn is_owners_at(root: &Path, accounts: &[Account], depth: usize) -> bool {
    let Some(repository) = repository_of(root) else {
        return false;
    };
    if made(&repository) != Made::Here {
        return false;
    }
    // In a protected folder, nobody can say where it comes from, and silence isn't a yes.
    let config = std::fs::File::open(repository.join("config"));
    if config.is_err_and(|error| error.kind() == std::io::ErrorKind::PermissionDenied) {
        return false;
    }
    let Some(origin) = origin(&repository) else {
        // Git writes down where a clone comes from. Without that and without a remote, it began here.
        return !was_cloned(&repository);
    };
    if let Some(from) = account_of(&origin) {
        return accounts.iter().any(|own| {
            own.host.eq_ignore_ascii_case(&from.host) && own.name.eq_ignore_ascii_case(&from.name)
        });
    }
    // A clone of another folder on this computer.
    let from = Path::new(origin.strip_prefix("file://").unwrap_or(&origin));
    depth < 4 && from.is_absolute() && is_owners_at(from, accounts, depth + 1)
}

fn was_cloned(repository: &Path) -> bool {
    let log = std::fs::read(repository.join("logs/HEAD")).unwrap_or_default();
    let first = log.split(|byte| *byte == b'\n').next().unwrap_or_default();
    String::from_utf8_lossy(first).contains("\tclone: from ")
}

/// Where it is sent to and fetched from.
fn origin(repository: &Path) -> Option<String> {
    let mut list = git::git(Path::new("/"));
    list.args(["config", "--no-includes", "-z", "--file"])
        .arg(repository.join("config"));
    let all = git::said(list.args(["--get-regexp", r"^remote\..*\.url$"]))?;
    let all = String::from_utf8_lossy(&all).into_owned();
    let mut remotes = all.split('\0').filter_map(|one| one.split_once('\n'));
    let origin = remotes
        .clone()
        .find(|(name, _)| *name == "remote.origin.url");
    origin
        .or_else(|| remotes.next())
        .map(|(_, url)| url.to_owned())
}

/// Reads `git@host:name/project`, `ssh://git@host:22/name/project` and `https://host/name/project`.
pub fn account_of(url: &str) -> Option<Account> {
    let (host, path) = match url.split_once("://") {
        Some(("file", _)) => return None,
        Some((_, rest)) => rest.split_once('/')?,
        None if url.starts_with(['/', '.']) => return None,
        None => url.split_once(':')?,
    };
    let host = host.rsplit('@').next()?.split(':').next()?;
    let name = path.trim_start_matches('/').split_once('/')?.0;
    let is_there = !host.is_empty() && !name.is_empty();
    is_there.then(|| Account {
        host: host.to_owned(),
        name: name.to_owned(),
    })
}

/// The owner's accounts: where their profile is kept, and what they have told Git.
pub fn accounts(profile: &Path) -> Vec<Account> {
    let mut all: Vec<Account> = repository_of(profile)
        .and_then(|repository| origin(&repository))
        .and_then(|url| account_of(&url))
        .into_iter()
        .collect();
    for (key, host) in [("github.user", "github.com"), ("gitlab.user", "gitlab.com")] {
        let mut ask = git::git(Path::new("/"));
        if let Some(name) = git::said(ask.args(["config", "--global", "--get", key])) {
            let name = String::from_utf8_lossy(&name).trim().to_owned();
            if !name.is_empty() {
                all.push(Account {
                    host: host.into(),
                    name,
                });
            }
        }
    }
    all
}

/// When Doma began to look, as a file of root says that was made on that day. What was there before stays allowed.
pub fn since(file: &Path) -> Option<Duration> {
    times(rustix::fs::CWD, file).map(|times| times.born)
}

/// Whether this file of a project hasn't changed since before that day.
pub fn was_there(root: &Root, file: &Path, since: Option<Duration>) -> bool {
    let Some(since) = since else {
        return false;
    };
    // A link counts, and what it leads to.
    let is_old = |at: &Path| root.times(at).is_some_and(|times| times.changed < since);
    is_old(file) && root.real(file).is_none_or(|real| is_old(&real))
}

/// Without a `.git`: whether everything that starts something was written here, and not unpacked.
pub fn were_written_here(root: &Root, files: &[&Path]) -> bool {
    files.iter().all(|file| {
        let real = root.real(file).unwrap_or_else(|| (*file).to_owned());
        root.times(&real).is_some_and(|times| times.are_from_here())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_have_an_account() {
        let read = |url: &str| account_of(url).map(|own| format!("{} {}", own.host, own.name));
        for url in [
            "git@github.com:sam/shop.git",
            "https://github.com/sam/shop",
            "https://sam:token@github.com/sam/shop",
            "ssh://git@github.com:22/sam/shop.git",
        ] {
            assert_eq!(read(url).as_deref(), Some("github.com sam"), "{url}");
        }
        for url in [
            "/home/sam/shop",
            "file:///home/sam/shop",
            "../shop",
            "https://github.com/x",
            "x",
            "",
        ] {
            assert_eq!(read(url), None, "{url}");
        }
    }

    #[test]
    fn only_the_very_moment_counts_as_from_here() {
        let at = Duration::from_millis;
        let times = |born, written, changed| Times {
            born: at(born),
            written: at(written),
            changed: at(changed),
        };
        assert!(times(1000, 1000, 1001).are_from_here());
        assert!(times(1000, 5000, 5000).are_from_here());
        assert!(!times(1000, 500, 1000).are_from_here());
        // An archive that names a day to come.
        assert!(!times(1000, 9000, 1000).are_from_here());
    }
}
