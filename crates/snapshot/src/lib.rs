//! One resolver, one snapshot (docs/ARCHITECTURE.md). Everything that needs a profile gets it from here:
//! previews, tests, activation and images.
//!
//! Resolving goes the same way for every [`Source`]:
//!
//! 1. Get it onto the disk, pinned: a branch to its commit, a download to its hash. A folder is read where it is,
//!    with every edit in it. Git isn't asked what it tracks.
//! 2. Read and check the profile, and put it together for one computer.
//! 3. Find the Doma build: a release, a fork pinned to a commit, or a local folder with its edits.
//! 4. Freeze all of it into a read-only folder, whose name is the hash of its content.
//!
//! Nothing from a source runs on the way, and nothing in it is followed out of it.

mod address;
mod along;
mod beneath;
pub mod bundle;
mod checkout;
mod doma;
mod folder;
mod git;
mod limits;
mod lock;
mod settings;
mod store;
mod web;

pub use address::parse_source;
pub use along::Along;
pub use beneath::{may_be_copied, never_copy};
pub use doma::{check_build, locked_commit, locked_time, new_files, pinned_commit};
pub use folder::{FolderHistory, FolderRevision, folder_changes_from, folder_history};
pub use limits::{Kept, Limits, Wanted};
pub use store::{Build, DOMA_SOURCE, Frozen, Garbage, Manifest, collect_garbage};

use beneath::{Links, Root, Trouble};
use checkout::Checkout;
use doma_profile::{Problem, Problems, Profile, Setup, check_computer_name};
use lock::Lock;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::{Read, Seek};
use std::path::{Path, PathBuf};
use store::{Files, Freezer, Origin, Store};

/// Where a profile or a Doma build comes from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "from", rename_all = "kebab-case")]
pub enum Source {
    File {
        path: PathBuf,
    },
    Folder {
        path: PathBuf,
        entry: Option<String>,
    },
    /// A branch is pinned to a commit when it is resolved.
    Repository {
        /// HTTPS, SSH, or the path of a repository on this computer.
        url: String,
        /// A commit, tag or branch, which `/` and a path to the entry file may follow: `main/profiles/amber`.
        revision: Option<String>,
        /// The folder it is in counts as the profile, just as if that folder had been opened by itself.
        entry: Option<String>,
    },
    /// HTTPS to a repository or an entry file. Pinned to a hash of its content, which can be part of the
    /// address: `https://example.org/amber.toml#sha256-…` is refused if it has become something else.
    Link {
        url: String,
    },
}

/// The path or address, as it is shown to the owner.
impl std::fmt::Display for Source {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Source::File { path } | Source::Folder { path, .. } => path.display().fmt(f),
            Source::Repository { url, .. } | Source::Link { url } => f.write_str(url),
        }
    }
}

/// A frozen copy of everything that decides the result, for one computer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Snapshot {
    /// `sha256-…` over the schema version, entry point, setup, assets, Doma source and locked inputs.
    pub id: String,
    pub setup: Setup,
    pub computer: Option<String>,
    pub source: Source,
    /// The commit or content hash the source was pinned to. `None` for a file or folder on this computer.
    pub revision: Option<String>,
    /// The store of frozen files: `setup.json`, `assets/`, `flake.lock`, `snapshot.json` and, unless the build is a
    /// release, `doma-source/`. Paths in the setup are relative to it. [`Manifest`] describes `snapshot.json`.
    pub folder: PathBuf,
    /// Tells apart where the same setup came from and which files [came along](Snapshot::along). The ID covers neither.
    /// `None` for a snapshot that was copied here without them.
    #[serde(default)]
    pub beside: Option<String>,
    /// The folder explicitly chosen on this computer. Never take a path from a portable snapshot.
    #[serde(skip)]
    pub build_folder: Option<String>,
    /// See [`pinned_source`](Snapshot::pinned_source). `None` if the source can't be pinned.
    #[serde(default)]
    pub pinned: Option<Source>,
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}")]
    Profile(#[from] Problems),
    /// Several computers and none chosen.
    #[error("This profile holds several computers: {}. Choose one.", .0.join(", "))]
    ChooseComputer(Vec<String>),
    #[error("{0}")]
    Source(String),
    #[error("{path}: {error}")]
    Io {
        path: PathBuf,
        error: std::io::Error,
    },
}

impl Error {
    /// Names the file an error is about.
    pub(crate) fn io(path: impl Into<PathBuf>) -> impl FnOnce(std::io::Error) -> Error {
        let path = path.into();
        move |error| Error::Io { path, error }
    }
}

/// Whose setup to take from a profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Computer<'a> {
    /// The only one there is. With several, [`Error::ChooseComputer`] lists them.
    #[default]
    Ask,
    /// Only what all computers have in common.
    Common,
    Named(&'a str),
}

/// Everything about resolving that has a sensible default.
#[derive(Debug, Clone, Default)]
pub struct Options<'a> {
    pub computer: Computer<'a>,
    /// The Doma build: a release such as `1.0`, the address of a fork, or the path of a source folder, which starts
    /// with `/`, `./`, `../` or `~/`. `None`: the one the profile names.
    pub build: Option<&'a str>,
    /// The lock file of the release in `build`. The one in the profile is for the build that the profile names, so a
    /// release that is chosen here never takes it: that would be the release by its name, and the author's build by its
    /// code. Without this, such a snapshot has no lock file, and nothing can be built from it.
    ///
    /// For a repository, the caller may supply the lock it resolved for the selected branch, tag or commit.
    /// That keeps the choice in the profile and the exact commit under review in the lock file.
    pub versions: Option<&'a [u8]>,
    /// New files in a local source folder of Doma that count although Git doesn't track them yet. A folder stands for
    /// all new files in it. Edits to files that Git tracks always count. [`new_files`] lists what there is to choose.
    ///
    /// The profile itself needs no such list: every file it names counts, tracked or not.
    pub new_files: &'a [PathBuf],
    /// The SSH key for the Git host. `None`: `~/.ssh/doma_ed25519` if it exists, and those ssh finds itself.
    pub ssh_key: Option<&'a Path>,
    /// Whether to keep the files that came along, for [`Snapshot::along`]. `None`: yes for a bundle, repository or
    /// link, together with the whole [source](Snapshot::profile_folder), and no for a file or folder of this
    /// computer, where they still are.
    pub along: Option<bool>,
    pub limits: Limits,
}

/// Pins and freezes a source. Runs nothing from it. `store` holds frozen snapshots, one folder per ID.
/// `build` identifies the Doma source, `None` to use the build the profile names.
///
/// This can take a while, and waits for the network if the source or the build is on it.
pub fn resolve(
    source: &Source,
    computer: Option<&str>,
    build: Option<&str>,
    store: &Path,
) -> Result<Snapshot, Error> {
    resolve_with(
        source,
        store,
        &Options {
            computer: computer.map_or(Computer::Ask, Computer::Named),
            build,
            ..Options::default()
        },
    )
}

/// [`resolve`] with every [option](Options).
pub fn resolve_with(source: &Source, store: &Path, options: &Options) -> Result<Snapshot, Error> {
    let store = Store::open(store)?;
    let mut checkout = checkout::check_out(source, &store, options)?;
    if checkout.entry == "doma.toml" && !checkout.root.join("doma.toml").exists() {
        let names = doma_profile::host_names(&checkout.root).map_err(Problems::from)?;
        if !names.is_empty() {
            let name = match options.computer {
                Computer::Named(name) => name,
                Computer::Ask if names.len() == 1 => &names[0],
                _ => return Err(Error::ChooseComputer(names)),
            };
            checkout.root =
                doma_profile::host_folder(&checkout.root, name).map_err(Problems::from)?;
        }
    }
    let profile = load(&mut checkout, source)?;
    let computer = choose(&profile, options.computer)?;
    let known = computer
        .as_deref()
        .filter(|computer| profile.computers().iter().any(|c| c == computer));
    let mut setup = profile.setup(known)?;
    let assets = settings::place_assets(&mut setup)?;
    let repository = options.build.filter(|name| {
        options.versions.is_some()
            && matches!(
                doma_profile::Origin::of(name),
                doma_profile::Origin::Repository { .. }
            )
    });
    if let Some(name) = repository {
        setup.build = name.to_owned();
    }

    let root = Root::open(&checkout.root).map_err(Error::io(&checkout.root))?;
    let mut freezer = Freezer::new(&store, "The profile with its files", &options.limits)?;
    freezer.bytes(store::SETUP, &store::readable(as_json(&setup)?))?;
    freeze_assets(&assets, &root, &checkout, &mut freezer)?;
    let chosen_release = options.build.map(doma::is_release).transpose()? == Some(true);
    let lock = match (chosen_release || repository.is_some(), options.versions) {
        (false, _) => read_lock(&root, &checkout, freezer.limits().text)?,
        (true, versions) => versions.map(<[u8]>::to_vec),
    };
    let lock = lock
        .map(|bytes| {
            let lock = Lock::parse(&bytes)?;
            freezer.bytes(lock::FILE, &bytes)?;
            Ok::<_, Error>(lock)
        })
        .transpose()?;
    let build = doma::find(&setup.build, lock.as_ref(), &store, options)?;
    if let Some(lock) = &lock {
        build.check(lock)?;
    }
    let build = build.freeze(&mut freezer)?;
    let manifest = freezer.finish(setup.schema, &checkout.entry, build)?;
    if let Build::Repository { commit, .. } = &manifest.build {
        store.remember_doma(commit, &manifest.id)?;
    }

    let mut origin = Origin {
        source: as_asked(source),
        build_folder: options
            .build
            .filter(|_| manifest.build == Build::Folder)
            .map(str::to_owned),
        revision: checkout.revision.clone(),
        computer: computer.clone(),
        pinned: checkout.pinned.clone(),
        files: Files::None,
    };
    let kept = match (options.along, checkout.fetched) {
        (Some(false), _) | (None, None) => None,
        // The download becomes what is kept.
        (_, Some(staging)) => {
            origin.files = Files::Download;
            Some((staging, checkout.root))
        }
        (Some(true), None) => {
            let staging = store.staging()?;
            let into = staging.folder("source")?;
            origin.files = Files::Collected(along::collect(&checkout.root, &setup, known, &into)?);
            Some((staging, into))
        }
    };
    let source = kept.as_ref().map(|(_, source)| source.as_path());
    let beside = store.remember(&manifest.id, &origin, source)?;
    Ok(Snapshot {
        folder: store.path_of(&manifest.id),
        id: manifest.id,
        setup,
        computer: origin.computer,
        source: origin.source,
        revision: origin.revision,
        beside: Some(beside),
        build_folder: origin.build_folder,
        pinned: origin.pinned,
    })
}

/// The source as somebody would write it, without the hash of a link that was pinned.
fn as_asked(source: &Source) -> Source {
    match source {
        Source::Link { url } => Source::Link {
            url: checkout::unpinned(url).0.to_owned(),
        },
        source => source.clone(),
    }
}

fn load(checkout: &mut Checkout, source: &Source) -> Result<Profile, Error> {
    checkout.load().map_err(|mut problems| {
        if checkout.fetched.is_some() {
            // Where Doma put a download means nothing to the owner, and is gone by the time this is read.
            let place = checkout.root.display().to_string();
            for problem in &mut problems.0 {
                problem.message = problem
                    .message
                    .replace(&place, &as_asked(source).to_string());
            }
        }
        // A file from a submodule is missing for a reason that nobody would guess.
        for submodule in &checkout.submodules {
            problems.0.push(Problem {
                code: "submodule".into(),
                file: Some(submodule.clone()),
                line: None,
                message:
                    "this is a Git submodule, which Doma doesn't follow. Put its files into the repository."
                        .into(),
            });
        }
        Error::Profile(problems)
    })
}

fn choose(profile: &Profile, computer: Computer) -> Result<Option<String>, Error> {
    let mut computers = profile.computers();
    if computers.is_empty()
        && let Some((_, name)) = doma_profile::host_of(profile.root())
    {
        computers.push(name.into());
    }
    match computer {
        Computer::Common => Ok(None),
        Computer::Ask if computers.len() > 1 => Err(Error::ChooseComputer(computers)),
        Computer::Ask => Ok(computers.pop()),
        Computer::Named(name) if computers.iter().any(|c| c == name) => Ok(Some(name.to_owned())),
        // With a single computer, everything is in `doma.toml`, and its name may be nowhere in the profile.
        Computer::Named(name) if computers.is_empty() => {
            check_computer_name(name).map_err(Problems::from)?;
            Ok(Some(name.to_owned()))
        }
        Computer::Named(name) => Err(Error::Source(format!(
            "This profile has no computer named \"{name}\". It has {}.",
            computers.join(", ")
        ))),
    }
}

fn problem(code: &str, file: &str, message: impl Into<String>) -> Error {
    Error::Profile(
        Problem {
            code: code.into(),
            file: Some(file.into()),
            line: None,
            message: message.into(),
        }
        .into(),
    )
}

/// Reading a file that the profile names, in the profile's words.
fn unreadable(checkout: &Checkout, path: &str, trouble: Trouble) -> Error {
    match trouble {
        Trouble::Missing => problem("missing-input", path, "this file is missing."),
        Trouble::Leaves => problem(
            "escapes-root",
            path,
            "this path leaves the profile. Copy the file into it.",
        ),
        Trouble::NotAFile => problem("missing-input", path, "this isn't an ordinary file."),
        Trouble::Io(error) => Error::io(checkout.root.join(path))(error),
    }
}

fn freeze_assets(
    assets: &BTreeMap<String, String>,
    root: &Root,
    checkout: &Checkout,
    freezer: &mut Freezer,
) -> Result<(), Error> {
    for (place, path) in assets {
        let mut file = root
            .file(path, Links::Inside)
            .map_err(|trouble| unreadable(checkout, path, trouble))?;
        let mut head = Vec::new();
        (&mut file)
            .take(64)
            .read_to_end(&mut head)
            .and_then(|_| file.rewind())
            .map_err(Error::io(checkout.root.join(path)))?;
        if head.starts_with(b"version https://git-lfs.github.com/spec/") {
            return Err(problem(
                "missing-input",
                path,
                "the repository holds only a reference to this file, because it uses Git LFS. Add the file itself.",
            ));
        }
        freezer.file(place, &mut file, false)?;
    }
    Ok(())
}

fn read_lock(root: &Root, checkout: &Checkout, limit: u64) -> Result<Option<Vec<u8>>, Error> {
    let file = match root.file(lock::FILE, Links::Inside) {
        Ok(file) => file,
        // The versions that the Doma build was released with.
        Err(Trouble::Missing) => return Ok(None),
        Err(trouble) => return Err(unreadable(checkout, lock::FILE, trouble)),
    };
    let mut bytes = Vec::new();
    file.take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(Error::io(checkout.root.join(lock::FILE)))?;
    if bytes.len() as u64 > limit {
        return Err(problem(
            "invalid-lock",
            lock::FILE,
            format!("this file is larger than {}.", limits::size(limit)),
        ));
    }
    Ok(Some(bytes))
}

impl Snapshot {
    /// Opens a snapshot by its ID or its [reference](Snapshot::reference), after checking every byte of it. It then
    /// counts as used.
    ///
    /// The ID alone doesn't say where the snapshot came from. The same setup can have come from several places, or from
    /// one place with other files along. Then it is the one that was resolved last. Whoever acts on what somebody has
    /// looked at needs the reference.
    pub fn open(store: &Path, name: &str) -> Result<Snapshot, Error> {
        let (id, beside) = store::take_apart(name)?;
        Snapshot::read(&Store::open(store)?, id, beside)
    }

    /// `<ID>+<hash>`: this snapshot, from this source, with just these files along. [`Snapshot::open`] takes it, and
    /// finds the same again even if the author has changed a file since that the ID doesn't cover.
    pub fn reference(&self) -> String {
        match &self.beside {
            Some(beside) => format!("{}+{beside}", self.id),
            None => self.id.clone(),
        }
    }

    fn read(store: &Store, id: &str, beside: Option<&str>) -> Result<Snapshot, Error> {
        let manifest = store.read(id)?;
        let folder = store.path_of(id);
        let setup = store::read_setup(&folder, id)?;
        let snapshot = Snapshot {
            id: manifest.id,
            setup,
            computer: None,
            // One that was copied here without a word about its origin is its own source.
            source: Source::Folder {
                path: folder.clone(),
                entry: None,
            },
            revision: None,
            folder,
            beside: None,
            build_folder: None,
            pinned: None,
        };
        Ok(match store.origin(id, beside)? {
            Some((beside, origin)) => Snapshot {
                computer: origin.computer,
                source: origin.source,
                revision: origin.revision,
                beside: Some(beside),
                build_folder: origin.build_folder,
                pinned: origin.pinned,
                ..snapshot
            },
            None => snapshot,
        })
    }

    /// What the ID covers, from `snapshot.json`.
    pub fn manifest(&self) -> Result<Manifest, Error> {
        store::verify(&self.folder, &self.id).map_err(|why| store::unusable(&self.id, why))
    }

    /// Copies a snapshot from someone else's store into one of your own, and trusts nothing there: the copy is made
    /// from what the ID says, not from what the folder says. For the activation helper, which runs as root and gets an
    /// ID from a program that doesn't, and for images. `from` holds the folder, or a link to it, under its ID.
    pub fn copy(id: &str, from: &Path, store: &Path, limits: &Limits) -> Result<Snapshot, Error> {
        let store = Store::open(store)?;
        let manifest = store::copy(id, from, &store, limits)?;
        Snapshot::read(&store, &manifest.id, None)
    }

    /// A hash of everything the ID covers, except for the entry point and what belongs to a person and not to the
    /// desktop: the account, keyboard and time zone, and the lists of kept folders and included files.
    ///
    /// If it is the same for what was reviewed and for what gets activated, it is the same desktop.
    pub fn desktop_key(&self) -> Result<String, Error> {
        let manifest = self.manifest()?;
        let mut files = manifest.files;
        files.remove(store::SETUP);
        Ok(settings::key(serde_json::json!({
            "schema": manifest.schema,
            "build": as_json(&manifest.build)?,
            "files": as_json(&files)?,
            "setup": settings::of_the_desktop(&self.setup)?,
        })))
    }

    /// A hash of what a build depends on. Two snapshots with the same key lead to the same system, so nothing has to be
    /// built or activated between them: only settings that the session reads itself are different.
    ///
    /// `machine` is what else decides about the system and isn't part of a snapshot: the computer's name, its
    /// hardware settings without the displays, and hashes of the encrypted passwords.
    pub fn system_key(&self, machine: &impl Serialize) -> Result<String, Error> {
        let manifest = self.manifest()?;
        let (setup, assets) = settings::of_the_system(&self.setup)?;
        let files: BTreeMap<&String, &Frozen> = manifest
            .files
            .iter()
            .filter(|(path, _)| {
                *path == lock::FILE
                    || Path::new(path).starts_with(DOMA_SOURCE)
                    || assets.contains(path)
            })
            .collect();
        Ok(settings::key(serde_json::json!({
            "build": as_json(&manifest.build)?,
            "files": as_json(&files)?,
            "setup": setup,
            "machine": as_json(machine)?,
        })))
    }

    /// The source, pinned to what this snapshot was made from. Resolving it gives the same again, or an error if that
    /// isn't there any more. A repository is pinned to its commit, also if a link led to it. Any other link is pinned to
    /// the hash of its content. Files and folders of this computer are what they are now.
    pub fn pinned_source(&self) -> Source {
        self.pinned.clone().unwrap_or_else(|| self.source.clone())
    }
}

fn as_json(value: &impl Serialize) -> Result<serde_json::Value, Error> {
    serde_json::to_value(value)
        .map_err(|error| Error::Source(format!("Doma can't write this down as JSON: {error}.")))
}
