//! A failure in one file, for somebody who has the same repository but not the same edits (docs/TESTING.md, "When a
//! test fails"). It holds the exact tree as a patch, new files included, and what failed. What a case left behind goes
//! along as `cases/<case>.doma`: input events, controls, pictures and logs, for whoever wants to look closer.

use crate::changes::Frozen;
use crate::check::{CheckOptions, Pick, Record, Subject, names_to_repeat};
use crate::desk::Desk;
use crate::engine::{Engine, Report, step};
use crate::error::{Error, Result};
use crate::git::Git;
use crate::places::make_folder;
use crate::process::Cancel;
use crate::result::RunResult;
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

/// First in every bundle, so that `doma replay` can tell this kind from the others.
pub(crate) const MANIFEST: &str = "doma-source-replay.json";
const FORMAT: u32 = 1;
const PATCH: &str = "source.patch";
const LOG: &str = "log";
/// Nobody's edits are larger than this, and a bundle may come from anybody.
const LARGEST: u64 = 256 * 1024 * 1024;

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
struct Manifest {
    format: u32,
    /// The commit that the patch goes on top of. The other side needs to have it.
    base: String,
    record: Record,
}

/// What came out of running a failure again.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Replayed {
    pub result: RunResult,
    /// The tree is the same to the last byte, and so are the failures.
    pub same_failure: bool,
    /// How the first computer saw it.
    pub original: RunResult,
}

/// Puts everything into `<run>.doma`, and notes in the record how to use it.
pub(crate) fn pack(git: &Git, folder: &Path, origin: &str, record: &mut Record) -> Result<()> {
    let path = folder.join(format!("{}.doma", record.result.run));
    // Where things are on this computer is nobody else's business.
    let mut shared = record.clone();
    shared.repository = PathBuf::new();
    for failure in shared.result.all_failures() {
        failure.picture = None;
    }
    for case in &mut shared.result.cases {
        case.bundle = None;
    }
    let command = format!("doma replay {}", path.display());
    for failure in record.result.all_failures() {
        failure.replay = Some(command.clone());
    }
    record.result.bundle = Some(path.display().to_string());

    let patch = git.patch(&git.tree_of(origin)?, &record.identity.tree)?;
    let manifest = Manifest {
        format: FORMAT,
        base: origin.into(),
        record: shared,
    };
    let manifest = serde_json::to_vec_pretty(&manifest)
        .map_err(|error| Error::writing(&path)(error.into()))?;
    let write = || -> io::Result<()> {
        let mut tar = tar::Builder::new(File::create(&path)?);
        for (name, content) in [(MANIFEST, manifest.as_slice()), (PATCH, &patch)] {
            let mut header = tar::Header::new_gnu();
            header.set_size(content.len() as u64);
            header.set_mode(0o644);
            header.set_cksum();
            tar.append_data(&mut header, name, content)?;
        }
        let log = folder.join(LOG);
        if log.is_file() {
            tar.append_path_with_name(log, LOG)?;
        }
        for case in &record.result.cases {
            if let Some(bundle) = case.bundle.as_deref().map(Path::new)
                && bundle.is_file()
            {
                tar.append_path_with_name(bundle, format!("cases/{}.doma", case.case))?;
            }
        }
        tar.into_inner()?.sync_all()
    };
    write().map_err(Error::writing(&path))
}

fn unpack(path: &Path) -> Result<(Manifest, Vec<u8>)> {
    let broken =
        |what: &str| Error::refused(format!("{} can't be replayed: {what}", path.display()));
    let file = File::open(path).map_err(Error::reading(path))?;
    let mut tar = tar::Archive::new(file);
    let (mut manifest, mut patch) = (None, None);
    // Nothing is unpacked onto the disk. Names only decide what is read.
    for entry in tar.entries().map_err(Error::reading(path))? {
        let mut entry =
            entry.map_err(|_| broken("it is damaged, or not a bundle of a failure."))?;
        let name = entry
            .path()
            .ok()
            .and_then(|name| Some(name.to_str()?.to_string()))
            .unwrap_or_default();
        let slot = match name.as_str() {
            MANIFEST => &mut manifest,
            PATCH => &mut patch,
            _ => continue,
        };
        if entry.size() > LARGEST {
            return Err(broken("it is larger than any set of edits should be."));
        }
        let mut content = Vec::new();
        entry
            .read_to_end(&mut content)
            .map_err(Error::reading(path))?;
        *slot = Some(content);
    }
    let (Some(manifest), Some(patch)) = (manifest, patch) else {
        return Err(broken("it doesn't hold a failed check."));
    };
    #[derive(Deserialize)]
    struct Format {
        format: u32,
    }
    let format: Format = serde_json::from_slice(&manifest).map_err(|_| broken("it is damaged."))?;
    if format.format != FORMAT {
        return Err(broken(
            "it was made with a newer version of Doma. Update Doma first.",
        ));
    }
    let manifest = serde_json::from_slice(&manifest).map_err(|_| broken("it is damaged."))?;
    Ok((manifest, patch))
}

impl Engine {
    /// Runs a failure from a bundle again, in the repository around `folder`. Nothing in that repository changes, and
    /// the code from the bundle runs in the same sandbox as any other test.
    pub fn replay(
        &self,
        folder: &Path,
        bundle: &Path,
        report: Report,
        cancel: &Cancel,
    ) -> Result<Replayed> {
        let (manifest, patch) = unpack(bundle)?;
        let original = manifest.record.result;
        let identity = manifest.record.identity;
        let is_id = |id: &str| id.len() >= 40 && id.bytes().all(|b| b.is_ascii_hexdigit());
        if !is_id(&manifest.base) || !is_id(&identity.tree) {
            return Err(Error::refused(format!(
                "{} can't be replayed: it is damaged.",
                bundle.display()
            )));
        }
        let common = self.repository(folder)?.without_files();
        let Some(base) = common.commit(&manifest.base)? else {
            return Err(Error::NotFound(format!(
                "This failure goes on top of the commit {}, which this repository doesn't have. Fetch it first.",
                manifest.base
            )));
        };
        let place = self.places.state.join("replays");
        make_folder(&place)?;
        let place = tempfile::Builder::new()
            .prefix("replay-")
            .tempdir_in(&place)
            .map_err(Error::writing(&place))?;
        step(report, "Putting the files together as they were");
        let index = place.path().join("patched");
        common
            .call("read the commit")
            .args(["read-tree", &base])
            .index(&index)
            .run()?;
        if !patch.is_empty() {
            let apply = ["apply", "--cached", "--binary", "--whitespace=nowarn", "-"];
            common
                .call("apply the edits")
                .args(apply)
                .index(&index)
                .input(patch)
                .run()?;
        }
        let tree = common
            .call("freeze the files")
            .args(["write-tree"])
            .index(&index)
            .text()?;
        if tree != identity.tree {
            return Err(Error::refused(format!(
                "{} can't be replayed: its files aren't the ones that were tested.",
                bundle.display()
            )));
        }
        let desk = Desk::open(&place.path().join("check"))?;
        let names = names_to_repeat(&original);
        let subject = Subject {
            git: &common,
            desk: &desk,
            task: None,
            frozen: Frozen {
                files: Vec::new(),
                tree,
                left_out: Vec::new(),
            },
            origin: base,
            base: identity.base,
            passed: None,
            case: None,
            failed: &[],
            known: &[],
            branches: Vec::new(),
            pick: match names.is_empty() {
                // It didn't even build, so there is no single test to name.
                true => Pick::Again(manifest.record.plan),
                false => Pick::Named(names),
            },
        };
        let options = CheckOptions {
            again: true,
            ..manifest.record.options
        };
        self.seed(&common, &subject.origin, &desk, report)?;
        let prepared = self.prepare(&subject, &options, cancel)?;
        let result = self
            .run_prepared(&subject, prepared, &options, report, cancel)?
            .result;
        let same = |a: &RunResult, b: &RunResult| {
            a.failures()
                .all(|one| b.failures().any(|other| one.same_as(other)))
        };
        Ok(Replayed {
            same_failure: !result.passed && same(&original, &result) && same(&result, &original),
            result,
            original,
        })
    }
}
