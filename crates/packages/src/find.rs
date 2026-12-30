//! Looking for projects below the home folder.

use crate::lock::{Kind, Package, Unreadable};
use rustix::fs::{Mode, OFlags};
use std::collections::{HashSet, VecDeque};
use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::Read;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, Instant};

/// Folders that nobody works in: what builds made, and copies of other people's packages.
const NEVER: [&str; 7] = [
    "target",
    "node_modules",
    "bower_components",
    "vendor",
    "venv",
    "site-packages",
    "__pycache__",
];
/// [A file](https://bford.info/cachedir/) that says that all of its folder can be made again. Cargo puts one into each folder with
/// what it built, whatever that is called.
const CACHE: &str = "CACHEDIR.TAG";

/// Disks of this computer. Anything else that is mounted in the home folder can be slow or gone: a server, a phone, an archive.
const DISKS: [&str; 9] = [
    "bcachefs", "btrfs", "ext2", "ext3", "ext4", "f2fs", "tmpfs", "xfs", "zfs",
];

/// How far the search goes. What it has found by then counts.
#[derive(Debug, Clone, PartialEq)]
pub struct Limits {
    /// Folders below the home folder. `~/Projects/shop` is 2 deep.
    pub depth: usize,
    /// So many files and folders are looked at.
    pub entries: usize,
    pub time: Duration,
    /// Hidden folders, too. Agents keep worktrees in there.
    pub hidden: bool,
    /// These folders are left out, with everything in them.
    pub skip: HashSet<PathBuf>,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            depth: 10,
            entries: 2_000_000,
            time: Duration::from_secs(120),
            hidden: false,
            skip: HashSet::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LockFile {
    pub path: PathBuf,
    pub kind: Kind,
}

impl LockFile {
    pub fn read(&self) -> Result<Vec<Package>, Unreadable> {
        self.kind.read(&self.content()?)
    }

    /// What is in it, unread.
    pub fn content(&self) -> Result<Vec<u8>, Unreadable> {
        read(&self.path, Kind::MOST)
    }
}

/// A Git repository, or a folder with a lock file that is in none.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Project {
    pub folder: PathBuf,
    /// It has a history.
    pub is_repository: bool,
    /// This is a worktree of the repository in that folder, and has its history.
    pub worktree_of: Option<PathBuf>,
    /// Those of its parts, too, but not those of a repository inside of it. A repository can have none.
    pub locks: Vec<LockFile>,
}

impl Project {
    /// What the owner calls it: the name of its folder. It can be anything, so clean it before you show it.
    pub fn name(&self) -> String {
        let name = self.folder.file_name().unwrap_or(self.folder.as_os_str());
        name.to_string_lossy().into_owned()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Found {
    /// Ordered by their folders.
    pub projects: Vec<Project>,
    /// Folders that weren't looked into, because builds made them: `target`, `node_modules`, and what says of itself that it is a cache.
    pub made: Vec<PathBuf>,
    /// The search came to a limit, and there may be more.
    pub is_cut_off: bool,
}

/// Looks for projects below `home`. Links, hidden folders, caches and what other people's packages brought along are left out, and so
/// is everything that isn't on a disk of this computer. Folders that nobody may read are, too.
///
/// It reads each folder once and no file but lock files' names, and still can take seconds. Give the process a low priority.
pub fn projects(home: &Path, limits: &Limits) -> Found {
    Search::new(limits).run(home, true)
}

/// The same for one folder, such as that of a project or of all projects. The repository that it is in counts as its project.
pub fn projects_in(folder: &Path, limits: &Limits) -> Found {
    let is_repository = |place: &&Path| place.join(".git").exists();
    let root = folder.ancestors().find(is_repository).unwrap_or(folder);
    let mut found = Search::new(limits).run(root, false);
    for project in &mut found.projects {
        project.locks.retain(|lock| lock.path.starts_with(folder));
    }
    found
        .projects
        .retain(|project| !project.locks.is_empty() || project.folder.starts_with(folder));
    found
}

/// The project in exactly this folder, if there is one. Its parts are left out.
pub(crate) fn one(folder: &Path) -> Option<Project> {
    let near = Limits {
        depth: 0,
        ..Limits::default()
    };
    let found = projects(folder, &near).projects.into_iter().next()?;
    (found.folder == folder).then_some(found)
}

/// Mounts that aren't [`DISKS`]. Asking the mount itself would wait for a server that is gone.
///
/// On Doma, each folder that is kept after a restart is a mount of its own, so not every mount can be left out.
pub fn elsewhere() -> HashSet<PathBuf> {
    elsewhere_in(&std::fs::read("/proc/self/mountinfo").unwrap_or_default())
}

fn elsewhere_in(mounts: &[u8]) -> HashSet<PathBuf> {
    let one = |line: &[u8]| {
        // `36 35 98:0 /root /place options - type source more`
        let words: Vec<&[u8]> = line.split(|b| *b == b' ').collect();
        let dash = words.iter().position(|word| *word == b"-")?;
        let kind = std::str::from_utf8(words.get(dash + 1)?).ok()?;
        unescaped(words.get(4)?).filter(|_| !DISKS.contains(&kind))
    };
    let lines = mounts.split(|b| *b == b'\n');
    lines.filter_map(one).collect()
}

/// `\040` is a space there.
fn unescaped(text: &[u8]) -> Option<PathBuf> {
    let mut path = Vec::with_capacity(text.len());
    let mut rest = text;
    while let Some((&first, after)) = rest.split_first() {
        let code = after.get(..3).filter(|_| first == b'\\');
        let code = code.and_then(|code| std::str::from_utf8(code).ok());
        match code.and_then(|code| u8::from_str_radix(code, 8).ok()) {
            Some(byte) => {
                path.push(byte);
                rest = &after[3..];
            }
            None => {
                path.push(first);
                rest = after;
            }
        }
    }
    Some(OsString::from_vec(path).into())
}

struct Search<'a> {
    limits: &'a Limits,
    elsewhere: HashSet<PathBuf>,
    ends: Instant,
}

impl<'a> Search<'a> {
    fn new(limits: &'a Limits) -> Search<'a> {
        Search {
            limits,
            elsewhere: elsewhere(),
            ends: Instant::now() + limits.time,
        }
    }

    fn run(&self, root: &Path, is_home: bool) -> Found {
        let mut found = Found::default();
        let mut looked = 0;
        // Everything near comes first, so that a limit cuts off what is deep inside. Each with the project that it is in.
        let mut next = VecDeque::from([(root.to_owned(), 0, None::<usize>)]);
        while let Some((folder, depth, mut project)) = next.pop_front() {
            let Ok(entries) = std::fs::read_dir(&folder) else {
                continue;
            };
            let (mut folders, mut locks) = (Vec::new(), Vec::new());
            let (mut git, mut is_cache) = (None, false);
            let mut bare = 0;
            for entry in entries.flatten() {
                looked += 1;
                if looked > self.limits.entries || Instant::now() > self.ends {
                    found.is_cut_off = true;
                    break;
                }
                // The kind of the entry itself, so a link is neither a folder nor a file here.
                let Ok(kind) = entry.file_type() else {
                    continue;
                };
                let name = entry.file_name();
                // Git's own files without a project around them, as some people have them for their worktrees.
                bare += usize::from(
                    self.limits.hidden
                        && ["HEAD", "objects", "refs"].iter().any(|part| name == *part),
                );
                if name == ".git" {
                    git = (kind.is_dir() || kind.is_file()).then_some(kind.is_file());
                } else if kind.is_dir() {
                    if NEVER.iter().any(|never| name == *never) {
                        found.made.push(entry.path());
                    } else if self.limits.hidden || !name.as_bytes().starts_with(b".") {
                        folders.push(entry.path());
                    }
                } else if kind.is_file() {
                    is_cache |= name == CACHE;
                    if let Some(kind) = name.to_str().and_then(Kind::of) {
                        let path = entry.path();
                        locks.push(LockFile { path, kind });
                    }
                }
            }
            if bare == 3 {
                git = git.or(Some(false));
                folders.clear();
            }
            if is_cache && project.is_none_or(|at: usize| found.projects[at].folder != folder) {
                found.made.push(folder);
                continue;
            }
            // A home folder that is a repository for settings isn't the project of everything in it.
            if git.is_some() || (project.is_none() && !locks.is_empty()) {
                found.projects.push(Project {
                    folder: folder.clone(),
                    is_repository: git.is_some(),
                    worktree_of: git
                        .filter(|is_file| *is_file)
                        .and_then(|_| main_of(&folder)),
                    locks: Vec::new(),
                });
                let is_home = is_home && depth == 0;
                project = (!is_home).then_some(found.projects.len() - 1);
                if is_home {
                    found.projects.last_mut().unwrap().locks.append(&mut locks);
                }
            }
            if let Some(at) = project {
                found.projects[at].locks.append(&mut locks);
            }
            if found.is_cut_off {
                break;
            }
            if depth == self.limits.depth {
                found.is_cut_off |= !folders.is_empty();
                continue;
            }
            let is_near =
                |f: &PathBuf| !self.elsewhere.contains(f) && !self.limits.skip.contains(f);
            let near = folders.into_iter().filter(is_near);
            next.extend(near.map(|folder| (folder, depth + 1, project)));
        }
        for project in &mut found.projects {
            project.locks.sort_by(|a, b| a.path.cmp(&b.path));
        }
        found.projects.sort_by(|a, b| a.folder.cmp(&b.folder));
        found
    }
}

/// The folder of the repository that this one is a worktree of. Git writes `gitdir: /home/me/shop/.git/worktrees/fix` into a file.
fn main_of(folder: &Path) -> Option<PathBuf> {
    let content = read(&folder.join(".git"), 8 * 1024).ok()?;
    let line = content.strip_prefix(b"gitdir: ")?;
    let place = Path::new(OsStr::from_bytes(line.trim_ascii_end()));
    let mut main = PathBuf::new();
    for part in folder.join(place).components() {
        match part {
            Component::ParentDir => {
                main.pop();
            }
            part => main.push(part),
        }
    }
    let worktrees = main.parent()?;
    let git = worktrees.parent()?;
    (worktrees.ends_with("worktrees") && git.ends_with(".git"))
        .then(|| git.parent().map(Path::to_owned))?
}

/// The content of a plain file. A link, a pipe or a device in its place is none.
fn read(path: &Path, most: usize) -> Result<Vec<u8>, Unreadable> {
    let failed = |error: std::io::Error| Unreadable(format!("it can't be opened: {error}"));
    let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
    let file = rustix::fs::open(path, flags, Mode::empty()).map_err(|e| failed(e.into()))?;
    let file = File::from(file);
    let known = file.metadata().map_err(failed)?;
    if !known.is_file() {
        return Err(Unreadable("it isn't a file".into()));
    }
    if known.len() > most as u64 {
        return Err(Unreadable("it is too large".into()));
    }
    let mut content = Vec::with_capacity(known.len() as usize);
    // It can grow meanwhile.
    file.take(most as u64 + 1)
        .read_to_end(&mut content)
        .map_err(failed)?;
    Ok(content)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::symlink;

    fn put(home: &Path, files: &[&str]) {
        for file in files {
            let file = home.join(file);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, "").unwrap();
        }
    }

    /// `folder: lock files`, below the home folder.
    fn seen(home: &Path, limits: &Limits) -> Vec<String> {
        let short = |path: &Path| path.strip_prefix(home).unwrap().display().to_string();
        let line = |project: &Project| {
            let locks: Vec<_> = project.locks.iter().map(|lock| short(&lock.path)).collect();
            format!("{}: {}", short(&project.folder), locks.join(" "))
        };
        let found = projects(home, limits);
        found.projects.iter().map(line).collect()
    }

    #[test]
    fn projects_are_repositories_and_folders_with_a_lock_file() {
        let home = tempfile::tempdir().unwrap();
        let home = home.path();
        put(
            home,
            &[
                "Projects/shop/.git/HEAD",
                "Projects/shop/.git/modules/x/Cargo.lock",
                "Projects/shop/Cargo.lock",
                "Projects/shop/web/package-lock.json",
                "Projects/shop/web/node_modules/a/package-lock.json",
                "Projects/shop/target/package/a/Cargo.lock",
                "Projects/shop/other-target/CACHEDIR.TAG",
                "Projects/shop/other-target/package/a/Cargo.lock",
                "Projects/shop/inner/.git/HEAD",
                "Projects/shop/inner/uv.lock",
                "Projects/words/.git/HEAD",
                "loose/Cargo.lock",
                "loose/fuzz/Cargo.lock",
                ".cargo/registry/src/a/Cargo.lock",
                "Documents/letter.txt",
            ],
        );
        symlink(home.join("Projects/shop"), home.join("link")).unwrap();
        symlink(
            home.join("loose/Cargo.lock"),
            home.join("Projects/words/Cargo.lock"),
        )
        .unwrap();
        let expected = [
            "Projects/shop: Projects/shop/Cargo.lock Projects/shop/web/package-lock.json",
            "Projects/shop/inner: Projects/shop/inner/uv.lock",
            "Projects/words: ",
            "loose: loose/Cargo.lock loose/fuzz/Cargo.lock",
        ];
        assert_eq!(seen(home, &Limits::default()), expected);

        // A repository for the settings in the home folder leaves the others as they are.
        put(home, &[".git/HEAD", "Cargo.lock"]);
        let mut all = vec![": Cargo.lock"];
        all.extend(expected);
        assert_eq!(seen(home, &Limits::default()), all);
    }

    #[test]
    fn one_folder_belongs_to_its_repository() {
        let home = tempfile::tempdir().unwrap();
        let home = home.path();
        put(
            home,
            &[
                "shop/.git/HEAD",
                "shop/Cargo.lock",
                "shop/web/package-lock.json",
                "mail/Cargo.lock",
                "mail/fuzz/Cargo.lock",
            ],
        );
        let locks = |folder: &str| -> Vec<(String, usize)> {
            let found = projects_in(&home.join(folder), &Limits::default());
            let one = |project: &Project| (project.name(), project.locks.len());
            found.projects.iter().map(one).collect()
        };
        assert_eq!(locks("shop"), [("shop".into(), 2)]);
        assert_eq!(locks("shop/web"), [("shop".into(), 1)]);
        assert_eq!(locks("mail"), [("mail".into(), 2)]);
        assert_eq!(locks(""), [("mail".into(), 2), ("shop".into(), 2)]);
        assert_eq!(locks("nothing"), []);
    }

    #[test]
    fn a_worktree_says_whose_it_is() {
        let home = tempfile::tempdir().unwrap();
        let home = home.path();
        put(
            home,
            &["shop/.git/worktrees/fix/HEAD", "sub/.git", "odd/.git"],
        );
        for (folder, line) in [
            (
                "fix",
                format!("gitdir: {}/shop/.git/worktrees/fix\n", home.display()),
            ),
            ("near", "gitdir: ../shop/.git/worktrees/near\n".into()),
            ("sub", "gitdir: ../shop/.git/modules/sub\n".into()),
            ("odd", "gitdir: ../../../../../../../../../..\n".into()),
        ] {
            fs::create_dir_all(home.join(folder)).unwrap();
            fs::write(home.join(folder).join(".git"), line).unwrap();
        }
        let found = projects(home, &Limits::default()).projects;
        let whose: Vec<_> = found
            .iter()
            .map(|project| (project.name(), project.worktree_of.clone()))
            .collect();
        let shop = Some(home.join("shop"));
        assert_eq!(
            whose,
            [
                ("fix".into(), shop.clone()),
                ("near".into(), shop),
                ("odd".into(), None),
                ("shop".into(), None),
                ("sub".into(), None),
            ]
        );
    }

    #[test]
    fn the_search_ends_at_its_limits_and_says_so() {
        let home = tempfile::tempdir().unwrap();
        let home = home.path();
        put(home, &["near/Cargo.lock", "a/b/c/d/far/Cargo.lock"]);
        let near = Limits {
            depth: 3,
            ..Limits::default()
        };
        assert_eq!(seen(home, &near), ["near: near/Cargo.lock"]);
        assert!(projects(home, &near).is_cut_off);
        assert!(!projects(home, &Limits::default()).is_cut_off);
        let few = Limits {
            entries: 3,
            ..Limits::default()
        };
        assert!(projects(home, &few).is_cut_off);
        let gone = projects(&home.join("nothing"), &Limits::default());
        assert_eq!(gone, Found::default());
    }

    #[test]
    fn other_peoples_disks_are_left_out_and_kept_folders_are_not() {
        let mounts = b"36 35 0:33 /persistent/home/me/Projects /home/me/Projects rw shared:7 - btrfs /dev/mapper/doma rw\n\
            37 35 0:40 / /home/me/My\\040Server rw - nfs4 server:/ rw\n38 35 0:41 / /home/me/phone rw - fuse.x x rw\nodd\n\n36 - x";
        let expected = ["/home/me/My Server", "/home/me/phone"].map(PathBuf::from);
        assert_eq!(elsewhere_in(mounts), HashSet::from(expected));
    }

    #[test]
    fn only_a_plain_file_is_read() {
        let home = tempfile::tempdir().unwrap();
        let home = home.path();
        let lock = |name: &str| LockFile {
            path: home.join(name),
            kind: Kind::Cargo,
        };
        fs::write(home.join("good"), "[[package]]\nname='a'\nversion='1.0.0'").unwrap();
        assert_eq!(lock("good").read().unwrap().len(), 1);
        symlink("/dev/zero", home.join("zero")).unwrap();
        symlink(home.join("good"), home.join("link")).unwrap();
        // Nobody writes into this pipe, so opening it could take forever.
        rustix::fs::mknodat(
            rustix::fs::CWD,
            home.join("pipe"),
            rustix::fs::FileType::Fifo,
            Mode::RUSR | Mode::WUSR,
            0,
        )
        .unwrap();
        // It says that it is huge, and takes no space.
        let huge = File::create(home.join("huge")).unwrap();
        huge.set_len(1 << 40).unwrap();
        for bad in ["zero", "link", "pipe", "huge", ".", "nothing"] {
            assert!(lock(bad).read().is_err(), "{bad}");
        }
    }
}
