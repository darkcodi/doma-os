//! Replay bundles: a failed run in a single file, with everything it takes to fail the same way again, even after the
//! workspace it came from has moved on (docs/TESTING.md, "When a test fails").
//!
//! | In the bundle | |
//! | --- | --- |
//! | `replay.json` | [`Record`]: the run, the build, the screen and the failure |
//! | `case.toml`, `fixture/`, `home/` | The case and its fixture. `home/` is the fixture's home folder |
//! | `snapshot/`, `source/` | The snapshot, and edits to Doma's source that weren't committed |
//! | `input.jsonl`, `logs/`, `trees/`, `pictures/`, `profile/`, `profile.diff` | What the run left behind |
//!
//! It is written and unpacked by [`doma_snapshot::bundle`], like a shared desktop, and with the same precautions.

use crate::case::Case;
use crate::error::{Error, Result};
use crate::files::{copy_folder, hash_file};
use crate::fixture::Fixture;
use crate::protocol::Display;
use crate::runner::{CaseFailure, Frozen, Nothing, Outside, RunResult, Runner, write_json};
use crate::sandbox::SandboxMode;
use doma_snapshot::bundle::{self, Item, What};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::{BufReader, BufWriter, Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

const RECORD: &str = "replay.json";

/// What `replay.json` says.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Record {
    pub format: u32,
    pub run: String,
    pub case: String,
    /// Where the case was, for messages.
    pub file: PathBuf,
    /// RFC 3339.
    pub created: String,
    /// `x86_64`
    pub arch: String,
    pub build: Option<String>,
    pub snapshot: Option<String>,
    pub displays: Vec<Display>,
    pub network: bool,
    pub environment: BTreeMap<String, String>,
    pub failure: CaseFailure,
}

/// A bundle that has been unpacked.
#[derive(Debug, Clone, PartialEq)]
pub struct Replay {
    pub record: Record,
    pub case: Case,
    pub fixture: Fixture,
    /// `None` if the run didn't come from a snapshot.
    pub snapshot: Option<Frozen>,
    /// Edits to Doma's source, to build the same programs from.
    pub source: Option<PathBuf>,
    pub folder: PathBuf,
}

/// What `doma replay` prints: a [`RunResult`], and whether it is the failure in the bundle.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Replayed {
    pub same_failure: bool,
    /// The programs aren't the ones that failed. A different result can come from that.
    pub same_build: bool,
    #[serde(flatten)]
    pub result: RunResult,
}

/// Writes a bundle. `folder` is what the run left behind.
pub(crate) fn write(
    runner: &Runner,
    run: &str,
    case: &Case,
    fixture: &Fixture,
    folder: &Path,
    failure: &CaseFailure,
    out: &Path,
) -> Result<()> {
    let record = Record {
        format: 1,
        run: run.into(),
        case: case.name.clone(),
        file: case.file.clone(),
        created: jiff::Timestamp::now().to_string(),
        arch: std::env::consts::ARCH.into(),
        build: runner.build.clone(),
        snapshot: runner.snapshot.as_ref().map(|s| s.id.clone()),
        displays: runner.displays.clone(),
        network: runner.network,
        environment: runner.environment.clone(),
        failure: failure.clone(),
    };
    // Put together in a folder first. Everything in it is small next to a build, and the list needs every hash anyway.
    let place = out.parent().unwrap_or(Path::new("."));
    let whole = tempfile::Builder::new()
        .prefix(".replay-")
        .tempdir_in(place)
        .map_err(Error::writing(out))?;
    let root = whole.path();
    copy_folder(folder, root)?;
    write_json(&root.join(RECORD), &record)?;
    let text = root.join("case.toml");
    fs::write(&text, &case.text).map_err(Error::writing(&text))?;
    let prepared = root.join("fixture");
    fs::create_dir(&prepared).map_err(Error::writing(&prepared))?;
    let settings = fixture.folder.join("fixture.toml");
    fs::copy(&settings, prepared.join("fixture.toml")).map_err(Error::reading(&settings))?;
    for (from, to) in [
        (fixture.folder.join("profile"), prepared.join("profile")),
        // Links are allowed only there, and a home folder may hold some.
        (fixture.folder.join("home"), root.join("home")),
    ] {
        if from.is_dir() {
            copy_folder(&from, &to)?;
        }
    }
    for (from, to) in [
        (runner.snapshot.as_ref().map(|s| &s.folder), "snapshot"),
        (runner.source.as_ref(), "source"),
    ] {
        if let Some(from) = from {
            copy_folder(from, &root.join(to))?;
        }
    }
    pack(root, out)
}

fn pack(root: &Path, out: &Path) -> Result<()> {
    let mut items = Vec::new();
    let mut open = vec![PathBuf::new()];
    while let Some(folder) = open.pop() {
        let on_disk = root.join(&folder);
        for entry in fs::read_dir(&on_disk).map_err(Error::reading(&on_disk))? {
            let entry = entry.map_err(Error::reading(&on_disk))?;
            let path = folder.join(entry.file_name());
            let whole = entry.path();
            let kind = entry.file_type().map_err(Error::reading(&whole))?;
            // `doma_snapshot` keeps Git's own folders out of every bundle, and nothing here needs one.
            if entry.file_name() == ".git" {
                continue;
            }
            // A program under test can write into its logs folder, and a link in there leads nowhere anyone needs.
            if kind.is_symlink() && !path.starts_with("home") {
                continue;
            }
            let (what, mode) = if kind.is_dir() {
                open.push(path);
                continue;
            } else if kind.is_symlink() {
                let target = fs::read_link(&whole).map_err(Error::reading(&whole))?;
                let target = target.as_os_str().as_bytes().to_vec();
                (What::Link { target }, 0o777)
            } else {
                let (size, sha256) = hash_file(&whole).map_err(Error::reading(&whole))?;
                use std::os::unix::fs::PermissionsExt;
                let runs = entry
                    .metadata()
                    .is_ok_and(|m| m.permissions().mode() & 0o100 != 0);
                (
                    What::File { size, sha256 },
                    if runs { 0o755 } else { 0o644 },
                )
            };
            items.push(Item {
                path: path.as_os_str().as_bytes().to_vec(),
                what,
                mode,
                modified: None,
            });
        }
    }
    items.sort_by(|a, b| a.path.cmp(&b.path));
    // Private until its owner has looked through it and sends it to someone.
    let file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(out)
        .map_err(Error::writing(out))?;
    let mut content = |item: &Item| -> Result<Box<dyn Read>, bundle::Error> {
        let path = root.join(std::ffi::OsStr::from_bytes(&item.path));
        match File::open(&path) {
            Ok(file) => Ok(Box::new(BufReader::new(file))),
            Err(error) => Err(bundle::Error::Io { path, error }),
        }
    };
    bundle::write(
        BufWriter::new(file),
        &items,
        &mut content,
        None,
        &mut |_| true,
    )
    .map_err(|e| e.to_string())
    .and_then(|mut file| file.flush().map_err(|e| e.to_string()))
    .map_err(|e| Error::refused(format!("Can't write {}: {e}", out.display())))
}

/// What is in a bundle, for a look before it is sent to someone. Nothing is unpacked.
pub fn contents(file: &Path) -> Result<Vec<(String, u64)>> {
    let input = File::open(file).map_err(Error::reading(file))?;
    let list = bundle::read_manifest(BufReader::new(input))
        .map_err(|e| Error::refused(format!("{}: {e}", file.display())))?;
    Ok(list
        .files
        .iter()
        .map(|item| (item.shown(), item.size()))
        .collect())
}

impl Replay {
    /// Unpacks a bundle into a folder that doesn't exist yet. Runs nothing.
    pub fn open(file: &Path, into: &Path) -> Result<Replay> {
        let refuse = |message: String| Error::refused(format!("{}: {message}", file.display()));
        let input = File::open(file).map_err(Error::reading(file))?;
        bundle::unpack(BufReader::new(input), into, &mut |_| true)
            .map_err(|e| refuse(e.to_string()))?;
        let text = fs::read(into.join(RECORD)).map_err(|_| {
            refuse(
                "This bundle holds a desktop and not a failed test. Open it with System Properties."
                    .into(),
            )
        })?;
        let record: Record = serde_json::from_slice(&text)
            .map_err(|e| refuse(format!("This bundle is damaged: {e}.")))?;
        if record.format != 1 {
            return Err(refuse(
                "This bundle was made with a newer version of Doma. Update Doma to open it.".into(),
            ));
        }
        // The name becomes part of paths, and this one comes from someone else.
        let plain = |part: &str| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        };
        if record.case.len() > 200 || !record.case.split('.').all(plain) {
            return Err(refuse(
                "This bundle is damaged: its case has no proper name.".into(),
            ));
        }
        let home = into.join("home");
        if home.is_dir() {
            let to = into.join("fixture/home");
            if to.exists() {
                return Err(refuse(
                    "This bundle is damaged: it has two home folders.".into(),
                ));
            }
            fs::rename(&home, &to).map_err(Error::writing(&to))?;
        }
        let case = into.join("case.toml");
        let text = fs::read_to_string(&case).map_err(Error::reading(&case))?;
        let case = Case::parse(&text, &record.file, &record.case)?;
        let mut fixture = Fixture::load(&into.join("fixture"))?;
        fixture.name.clone_from(&case.fixture);
        let existing = |name: &str| Some(into.join(name)).filter(|folder| folder.is_dir());
        Ok(Replay {
            snapshot: existing("snapshot").map(|folder| Frozen {
                id: record.snapshot.clone().unwrap_or_default(),
                folder,
            }),
            source: existing("source"),
            case,
            fixture,
            record,
            folder: into.to_owned(),
        })
    }

    /// Runs the case again, with the programs and folders of `runner` and everything else from the bundle.
    pub fn run(&self, runner: &Runner) -> Result<Replayed> {
        self.run_with(runner, &mut Nothing)
    }

    /// [`Replay::run`] with someone who does what a screen can't.
    pub fn run_with(&self, runner: &Runner, outside: &mut dyn Outside) -> Result<Replayed> {
        if self.record.arch != std::env::consts::ARCH {
            return Err(Error::refused(format!(
                "This failure is from a computer with {}, and this one has {}.",
                self.record.arch,
                std::env::consts::ARCH
            )));
        }
        if self.record.network && !runner.network {
            return Err(Error::refused(
                "This failure happened with a network. With one, programs in a sandbox can reach what listens on this computer, so allow it only for a bundle from someone you trust.",
            ));
        }
        let mut environment = self.record.environment.clone();
        environment.extend(runner.environment.clone());
        let mut runner = Runner {
            displays: self.record.displays.clone(),
            environment,
            snapshot: self.snapshot.clone(),
            source: self.source.clone(),
            retries: 0,
            ..runner.clone()
        };
        // A bundle says which programs to start, and it can come from anyone. Without a sandbox, they could reach
        // everything. Whoever wants that turns it off.
        if runner.sandbox == SandboxMode::IfPossible {
            runner.sandbox = SandboxMode::Required;
        }
        let same_build = self.record.build == runner.build;
        let result = runner.run_prepared(&self.case, &self.fixture, outside)?;
        let same_failure = result
            .cases
            .first()
            .and_then(|case| case.failure.as_ref())
            .is_some_and(|failure| failure.same_as(&self.record.failure));
        Ok(Replayed {
            same_failure,
            same_build,
            result,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runner::Keep;
    use crate::screens::{Compositor, Screens};

    /// Packs a bundle that looks right, after `change` has been at it.
    fn bundle(place: &Path, change: impl Fn(&mut serde_json::Value, &Path)) -> PathBuf {
        let root = place.join("root");
        fs::create_dir_all(root.join("fixture")).unwrap();
        let failure = CaseFailure {
            at: "case.toml:1".into(),
            step: 0,
            action: "wait".into(),
            code: "timeout".into(),
            message: "It never came.".into(),
            source: None,
            expected: None,
            actual: None,
            near: Vec::new(),
            picture: None,
            replay: None,
        };
        let record = Record {
            format: 1,
            run: "run-1".into(),
            case: "explorer.persistence".into(),
            file: "case.toml".into(),
            created: "2026-12-24T14:05:00Z".into(),
            arch: std::env::consts::ARCH.into(),
            build: None,
            snapshot: None,
            displays: Vec::new(),
            network: false,
            environment: BTreeMap::new(),
            failure,
        };
        fs::write(
            root.join("case.toml"),
            "schema = 1\ntitle = \"T\"\nfixture = \"f\"\n[[expect]]\ndo = \"check\"\ntarget = { window = \"files\" }\nuntil = {}\n",
        )
        .unwrap();
        fs::write(
            root.join("fixture/fixture.toml"),
            "schema = 1\ntitle = \"T\"\n",
        )
        .unwrap();
        let mut json = serde_json::to_value(&record).unwrap();
        change(&mut json, &root);
        fs::write(root.join(RECORD), json.to_string()).unwrap();
        let out = place.join("x.doma");
        pack(&root, &out).unwrap();
        out
    }

    fn open(change: impl Fn(&mut serde_json::Value, &Path)) -> Result<Replay> {
        let place = tempfile::tempdir().unwrap();
        Replay::open(&bundle(place.path(), change), &place.path().join("into"))
    }

    fn runner(place: &Path) -> Runner {
        Runner {
            screens: Screens::at(place.join("r"), place.join("s")),
            fixtures: place.into(),
            pictures: place.into(),
            runs: place.join("runs"),
            compositor: Compositor {
                command: vec!["/no/such/program".into()],
                owner_socket: false,
                session: false,
            },
            programs: Vec::new(),
            build: None,
            snapshot: None,
            source: None,
            displays: Vec::new(),
            sandbox: SandboxMode::Required,
            network: false,
            environment: BTreeMap::new(),
            retries: 0,
            keep: Keep::None,
        }
    }

    #[test]
    fn a_bundle_comes_back_as_it_was() {
        let replay = open(|_, _| {}).unwrap();
        assert_eq!(replay.case.name, "explorer.persistence");
        assert_eq!((replay.snapshot, replay.source), (None, None));
    }

    #[test]
    fn names_from_a_bundle_stay_in_their_folder() {
        for name in [
            "../../evil",
            "/etc/evil",
            "",
            "files..x",
            "files/x",
            "Files",
        ] {
            let error = open(|json, _| json["case"] = name.into())
                .unwrap_err()
                .to_string();
            assert!(error.contains("no proper name"), "{name}: {error}");
        }
    }

    #[test]
    fn other_bundles_are_told_apart() {
        let error = open(|json, _| json["format"] = 2.into())
            .unwrap_err()
            .to_string();
        assert!(error.contains("newer version"), "{error}");
        let error = open(|json, _| json["failure"] = 2.into())
            .unwrap_err()
            .to_string();
        assert!(error.contains("damaged"), "{error}");
        let place = tempfile::tempdir().unwrap();
        let root = place.path().join("root");
        fs::create_dir(&root).unwrap();
        fs::write(root.join("doma.toml"), "schema = 1\n").unwrap();
        let share = place.path().join("share.doma");
        pack(&root, &share).unwrap();
        let error = Replay::open(&share, &place.path().join("into"))
            .unwrap_err()
            .to_string();
        assert!(
            error.contains("holds a desktop and not a failed test"),
            "{error}"
        );
    }

    #[test]
    fn a_bundle_cant_open_the_sandbox() {
        let place = tempfile::tempdir().unwrap();
        let file = bundle(place.path(), |json, _| json["network"] = true.into());
        let replay = Replay::open(&file, &place.path().join("into")).unwrap();
        let error = replay.run(&runner(place.path())).unwrap_err().to_string();
        assert!(error.contains("happened with a network"), "{error}");
        let file = bundle(place.path(), |json, _| json["arch"] = "vax".into());
        let replay = Replay::open(&file, &place.path().join("again")).unwrap();
        let error = replay.run(&runner(place.path())).unwrap_err().to_string();
        assert!(error.contains("a computer with vax"), "{error}");
    }

    #[test]
    fn links_travel_only_in_the_home_folder() {
        let place = tempfile::tempdir().unwrap();
        let file = bundle(place.path(), |_, root| {
            for folder in ["home", "logs"] {
                fs::create_dir(root.join(folder)).unwrap();
                std::os::unix::fs::symlink("/etc/passwd", root.join(folder).join("link")).unwrap();
            }
        });
        let names: Vec<String> = contents(&file)
            .unwrap()
            .into_iter()
            .map(|(n, _)| n)
            .collect();
        assert!(names.contains(&"home/link".into()) && !names.contains(&"logs/link".into()));
        let replay = Replay::open(&file, &place.path().join("into")).unwrap();
        let link = replay.fixture.folder.join("home/link");
        assert_eq!(fs::read_link(link).unwrap(), Path::new("/etc/passwd"));
    }
}
