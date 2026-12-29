//! The part of the store that an app gets: its own package with everything that this one needs, and what every app needs of the system.

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::process::{Child, Command, Stdio};

pub const STORE: &str = "/nix/store";

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Closure {
    /// What came with the app: its own package and everything that this one needs. The package is the first one.
    pub own: Vec<PathBuf>,
    /// What every app gets from the system.
    pub system: Vec<PathBuf>,
}

impl Closure {
    /// All of it, each path once.
    pub fn all(&self) -> BTreeSet<&Path> {
        let all = self.own.iter().chain(&self.system);
        all.map(PathBuf::as_path).collect()
    }
}

/// The part of the store that this path is in, `/nix/store/<hash>-<name>`. Follows no links.
pub fn item(path: &Path) -> Option<PathBuf> {
    let mut rest = path.strip_prefix(STORE).ok()?.components();
    match rest.next()? {
        Component::Normal(name) => Some(Path::new(STORE).join(name)),
        _ => None,
    }
}

/// These paths and everything that they need, as Nix knows it. Each path is anything in the store, also a link to it from elsewhere.
/// The first time, Nix is asked, which takes some hundredths of a second.
pub fn closure_of(paths: &[PathBuf]) -> Result<Vec<PathBuf>> {
    let mut roots = BTreeSet::new();
    for path in paths {
        // A link in the store is a path of its own that has to be there, too.
        roots.extend(item(path));
        let real = path.canonicalize();
        let real = real.with_context(|| format!("{} isn't there.", path.display()))?;
        match item(&real) {
            Some(root) => _ = roots.insert(root),
            None => bail!("{} isn't in the Nix store.", path.display()),
        }
    }
    let cache = cache();
    let mut all: BTreeSet<PathBuf> = BTreeSet::new();
    let mut asked = Vec::new();
    for root in roots {
        let kept = cache
            .as_ref()
            .map(|cache| cache.join(root.file_name().unwrap_or_default()));
        match kept.as_deref().and_then(|file| kept_list(&root, file)) {
            Some(list) => all.extend(list),
            // Nix takes some time to start, so all that are missing are asked for at once.
            None => asked.push((ask(&root)?, root, kept)),
        }
    }
    for (asked, root, kept) in asked {
        all.extend(answer(asked, &root, kept.as_deref())?);
    }
    Ok(all.into_iter().collect())
}

/// `$XDG_CACHE_HOME/doma/closures`. What a path needs never changes, so a list counts for as long as the path is there.
fn cache() -> Option<PathBuf> {
    let folder = |name| std::env::var_os(name).map(PathBuf::from);
    let cache = folder("XDG_CACHE_HOME").filter(|path| path.is_absolute());
    let cache = cache.or_else(|| Some(folder("HOME")?.join(".cache")))?;
    Some(cache.join("doma/closures"))
}

fn kept_list(root: &Path, file: &Path) -> Option<Vec<PathBuf>> {
    let list = parse(&fs::read_to_string(file).ok()?);
    // After a power cut, the file can be empty. And somebody may have cleared the store.
    let is_there = |path: &PathBuf| path.exists() || path.is_symlink();
    (list.iter().any(|path| path == root) && list.iter().all(is_there)).then_some(list)
}

fn ask(root: &Path) -> Result<Child> {
    let mut command = Command::new(crate::tool("nix-store"));
    // Nix would look into its files itself if it could write there, and on a virtual screen it seems so.
    if Path::new("/nix/var/nix/daemon-socket/socket").exists() {
        command.env("NIX_REMOTE", "daemon");
    }
    command
        .arg("--query")
        .arg("--requisites")
        .arg(root)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("Nix can't be asked what the app needs.")
}

fn answer(asked: Child, root: &Path, keep_in: Option<&Path>) -> Result<Vec<PathBuf>> {
    let asked = asked
        .wait_with_output()
        .context("Nix can't be asked what the app needs.")?;
    if !asked.status.success() {
        let why = String::from_utf8_lossy(&asked.stderr);
        bail!(
            "Nix doesn't know what {} needs: {}",
            root.display(),
            why.trim()
        );
    }
    let text = String::from_utf8_lossy(&asked.stdout);
    let list = parse(&text);
    if !list.iter().any(|path| path == root) {
        bail!("Nix doesn't know what {} needs.", root.display());
    }
    if let Some(file) = keep_in {
        // Without the list, it only takes longer.
        if let Err(why) = keep(file, &text) {
            tracing::debug!("{} can't be written: {why}", file.display());
        }
    }
    Ok(list)
}

fn parse(list: &str) -> Vec<PathBuf> {
    let paths = list.lines().map(Path::new);
    paths
        .filter(|path| item(path).as_deref() == Some(path))
        .map(PathBuf::from)
        .collect()
}

fn keep(file: &Path, text: &str) -> std::io::Result<()> {
    let folder = file.parent().unwrap_or(Path::new("/"));
    fs::create_dir_all(folder)?;
    let name = file.file_name().unwrap_or_default().to_string_lossy();
    let new = folder.join(format!(".{name}.{}", std::process::id()));
    fs::write(&new, text)?;
    fs::rename(&new, file)
}

/// The app's program in its own package. The way there leads through sets of links, such as the one of the profile, and those know
/// all other apps as well. What comes after the package counts, too: some programs look at the name that they were called with.
pub fn program_in_package(program: &Path) -> Option<PathBuf> {
    let mut at = std::path::absolute(program).ok()?;
    // As many as the kernel follows.
    for _ in 0..40 {
        let folder = at.parent()?.canonicalize().ok()?;
        at = folder.join(at.file_name()?);
        if let Some(item) = item(&at)
            && !is_set(&item)
        {
            return Some(at);
        }
        at = folder.join(at.read_link().ok()?);
    }
    None
}

/// A folder of links to many packages.
fn is_set(item: &Path) -> bool {
    let name = item.file_name().unwrap_or_default().to_string_lossy();
    let name = name.split_once('-').map_or("", |(_, name)| name);
    matches!(
        name,
        "system-path" | "etc" | "doma-apps" | "home-manager-path" | "user-environment" | "profile"
    ) || item.join("doma/parts.json").exists()
}

/// What the programs of Doma itself need in the store. The kernel knows which libraries this one has.
pub fn needs_of_doma() -> Vec<PathBuf> {
    let maps = fs::read_to_string("/proc/self/maps").unwrap_or_default();
    let files = maps
        .lines()
        .filter_map(|line| line.find('/').map(|at| Path::new(&line[at..])));
    let items: BTreeSet<PathBuf> = files.filter_map(item).collect();
    items.into_iter().filter(|item| item.exists()).collect()
}

/// Puts the paths together in an empty folder. For [`crate::stage`]: it needs a mount namespace of its own.
pub fn lay_out(paths: &BTreeSet<&Path>, at: &Path) -> Result<()> {
    use rustix::mount::{MountFlags, mount};
    mount(
        "tmpfs",
        at,
        "tmpfs",
        MountFlags::NOSUID | MountFlags::NODEV,
        Some(c"mode=0755"),
    )
    .with_context(|| format!("The store can't be put together in {}.", at.display()))?;
    for path in paths {
        let Some(name) = path.file_name() else {
            continue;
        };
        let to = at.join(name);
        let kind = fs::symlink_metadata(path);
        let kind = kind.with_context(|| format!("{} isn't there any more.", path.display()))?;
        if kind.is_symlink() {
            std::os::unix::fs::symlink(fs::read_link(path)?, &to)?;
            continue;
        }
        match kind.is_dir() {
            true => fs::create_dir(&to)?,
            false => fs::write(&to, "")?,
        }
        rustix::mount::mount_bind(*path, &to)
            .with_context(|| format!("{} doesn't get into the room.", path.display()))?;
        read_only(&to)?;
    }
    Ok(())
}

/// Only for reading, for as long as this namespace is there.
fn read_only(at: &Path) -> std::io::Result<()> {
    use std::os::unix::ffi::OsStrExt;
    #[repr(C)]
    struct Attributes {
        set: u64,
        clear: u64,
        propagation: u64,
        namespace: u64,
    }
    let wanted = Attributes {
        set: libc::MOUNT_ATTR_RDONLY | libc::MOUNT_ATTR_NOSUID | libc::MOUNT_ATTR_NODEV,
        clear: 0,
        propagation: 0,
        namespace: 0,
    };
    let path = std::ffi::CString::new(at.as_os_str().as_bytes())?;
    // SAFETY: both pointers are to values that live until the call is over, and the size is that of the second one.
    let done = unsafe {
        libc::syscall(
            libc::SYS_mount_setattr,
            libc::AT_FDCWD,
            path.as_ptr(),
            0,
            &wanted,
            size_of::<Attributes>(),
        )
    };
    match done {
        0 => Ok(()),
        _ => Err(std::io::Error::last_os_error()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_in_the_store_is_told_from_others() {
        for (path, is) in [
            ("/nix/store/abc-gimp/bin/gimp", Some("/nix/store/abc-gimp")),
            ("/nix/store/abc-gimp", Some("/nix/store/abc-gimp")),
            ("/nix/store", None),
            ("/nix/store/../../etc", None),
            ("/home/ana/gimp", None),
        ] {
            assert_eq!(item(Path::new(path)), is.map(PathBuf::from), "{path}");
        }
        let list = "/nix/store/a-b\nnonsense\n/nix/store/a-b/c\n/nix/store/d-e\n";
        assert_eq!(
            parse(list),
            ["/nix/store/a-b", "/nix/store/d-e"].map(PathBuf::from)
        );
    }
}
