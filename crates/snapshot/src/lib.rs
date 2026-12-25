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
mod git;
mod limits;
mod lock;
mod settings;
pub mod share;
mod store;
mod web;

pub use address::parse_source;
pub use along::Along;
pub use doma::new_files;
pub use limits::Limits;
pub use store::{Build, DOMA_SOURCE, Frozen, Garbage, Manifest, collect_garbage};

use beneath::{Links, Root, Trouble};
use checkout::Checkout;
use doma_profile::{Problem, Problems, Profile, Setup, check_computer_name};
use lock::Lock;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::{Read, Seek};
use std::path::{Path, PathBuf};
use store::{Freezer, Origin, Store};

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
    Bundle {
        path: PathBuf,
    },
    /// A branch is pinned to a commit when it is resolved.
    Repository {
        /// HTTPS, SSH, or the path of a repository on this computer.
        url: String,
        /// A commit, tag or branch, which `/` and a path to the entry file may follow: `main/profiles/amber`.
        revision: Option<String>,
        entry: Option<String>,
    },
    /// HTTPS to a bundle, a repository or an entry file. Pinned to a hash of its content.
    Link {
        url: String,
    },
}

/// The path or address, as it is shown to the owner.
impl std::fmt::Display for Source {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Source::File { path } | Source::Folder { path, .. } | Source::Bundle { path } => {
                path.display().fmt(f)
            }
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
    let checkout = checkout::check_out(source, &store, options)?;
    let profile = load(&checkout, source)?;
    let computer = choose(&profile, options.computer)?;
    let known = computer
        .as_deref()
        .filter(|computer| profile.computers().iter().any(|c| c == computer));
    let mut setup = profile.setup(known)?;
    let assets = settings::place_assets(&mut setup)?;

    let root = Root::open(&checkout.root).map_err(Error::io(&checkout.root))?;
    let mut freezer = Freezer::new(&store, "The profile with its files", &options.limits)?;
    freezer.bytes(store::SETUP, &store::readable(as_json(&setup)?))?;
    freeze_assets(&assets, &root, &checkout, &mut freezer)?;
    let lock = freeze_lock(&root, &checkout, &mut freezer)?;
    let build = doma::find(&setup.build, lock.as_ref(), &store, options)?;
    if let Some(lock) = &lock {
        build.check(lock)?;
    }
    let build = build.freeze(&mut freezer)?;
    let manifest = freezer.finish(setup.schema, &checkout.entry, build)?;
    if let Build::Repository { commit, .. } = &manifest.build {
        store.remember_doma(commit, &manifest.id)?;
    }

    let origin = Origin {
        source: source.clone(),
        revision: checkout.revision.clone(),
        computer: computer.clone(),
    };
    let kept = match (options.along, checkout.fetched) {
        (Some(false), _) | (None, None) => None,
        // The download becomes what is kept.
        (_, Some(staging)) => Some((staging, checkout.root)),
        (Some(true), None) => {
            let staging = store.staging()?;
            let into = staging.folder("source")?;
            along::collect(&checkout.root, &setup, known, &into)?;
            Some((staging, into))
        }
    };
    store.remember(&manifest.id, &origin, kept)?;
    Ok(Snapshot {
        folder: store.path_of(&manifest.id),
        id: manifest.id,
        setup,
        computer: origin.computer,
        source: origin.source,
        revision: origin.revision,
    })
}

fn load(checkout: &Checkout, source: &Source) -> Result<Profile, Error> {
    Profile::load(&checkout.root, Some(&checkout.entry)).map_err(|mut problems| {
        if checkout.fetched.is_some() {
            // Where Doma put a download means nothing to the owner, and is gone by the time this is read.
            let place = checkout.root.display().to_string();
            for problem in &mut problems.0 {
                problem.message = problem.message.replace(&place, &source.to_string());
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

fn freeze_lock(
    root: &Root,
    checkout: &Checkout,
    freezer: &mut Freezer,
) -> Result<Option<Lock>, Error> {
    let file = match root.file(lock::FILE, Links::Inside) {
        Ok(file) => file,
        // The versions that the Doma build was released with.
        Err(Trouble::Missing) => return Ok(None),
        Err(trouble) => return Err(unreadable(checkout, lock::FILE, trouble)),
    };
    let limit = freezer.limits().text;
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
    let lock = Lock::parse(&bytes)?;
    freezer.bytes(lock::FILE, &bytes)?;
    Ok(Some(lock))
}

impl Snapshot {
    /// Opens a snapshot by its ID, after checking every byte of it. It then counts as used.
    pub fn open(store: &Path, id: &str) -> Result<Snapshot, Error> {
        Snapshot::read(&Store::open(store)?, id)
    }

    fn read(store: &Store, id: &str) -> Result<Snapshot, Error> {
        let manifest = store.read(id)?;
        let folder = store.path_of(id);
        let setup = store::read_setup(&folder, id)?;
        // A snapshot that was copied here without a word about its origin is its own source.
        let origin = store.origin(id).unwrap_or_else(|| Origin {
            source: Source::Folder {
                path: folder.clone(),
                entry: None,
            },
            revision: None,
            computer: None,
        });
        Ok(Snapshot {
            id: manifest.id,
            setup,
            computer: origin.computer,
            source: origin.source,
            revision: origin.revision,
            folder,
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
        Snapshot::read(&store, &manifest.id)
    }

    /// A hash of everything the ID covers, except for the entry point and what belongs to a person and not to the
    /// desktop: the account, keyboard and time zone, and the lists of kept folders and included files.
    ///
    /// **Use on This Machine** keeps those of the owner, so the ID changes. This doesn't: if it is the same for the
    /// preview and for what gets activated, it is the same desktop.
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

    /// The source, pinned to what this snapshot was made from. A moved branch or a changed link no longer matters.
    pub fn pinned_source(&self) -> Source {
        match (&self.source, &self.revision) {
            (Source::Repository { url, entry, .. }, Some(commit)) => Source::Repository {
                url: url.clone(),
                revision: Some(commit.clone()),
                entry: entry.clone(),
            },
            _ => self.source.clone(),
        }
    }
}

fn as_json(value: &impl Serialize) -> Result<serde_json::Value, Error> {
    serde_json::to_value(value)
        .map_err(|error| Error::Source(format!("Doma can't write this down as JSON: {error}.")))
}
