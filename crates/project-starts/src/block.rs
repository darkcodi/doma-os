//! Puts away what a project would start, without a change that Git sees, and brings it back.
//!
//! A file that Git keeps gets the mark `skip-worktree`. Then it can be missing, and `git status` still says that nothing has changed. If
//! `git pull` brings a newer one, it is there again, and `doma-project` puts it away once more as soon as Git is done.

use crate::files::{Got, Is, Root};
use crate::record::{Places, Record, make_private};
use crate::{Block, Look, git, id_of};
use serde::{Deserialize, Serialize};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// A file that is in a safe place now.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Away {
    pub file: PathBuf,
    /// Its name in the safe place.
    pub copy: String,
    /// Git keeps the file, and this was its content there.
    #[serde(default)]
    pub kept: Option<String>,
    #[serde(default)]
    pub is_program: bool,
}

/// A line that is gone from a `.git/config`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Key {
    pub file: PathBuf,
    pub name: String,
    pub value: String,
}

fn safe_place(places: &Places) -> PathBuf {
    places.state.join("away")
}

/// Everything that needs it. What nothing can block stays, and the window has said so.
pub fn put_away(places: &Places, root: &Path, look: &Look, record: &mut Record) -> io::Result<()> {
    let root = Root::open(root)?;
    let found = look
        .found
        .iter()
        .filter(|found| found.block == Block::Away)
        .map(|found| &found.file);
    let mut files: Vec<PathBuf> = found
        .chain(look.hidden.iter().map(|hidden| &hidden.file))
        .cloned()
        .collect();
    files.sort();
    files.dedup();
    let mut problem = Ok(());
    for file in files {
        if let Err(error) = put_one_away(places, &root, &file, record) {
            tracing::warn!("{} can't be put away: {error}", file.display());
            problem = Err(error);
        }
    }
    for found in &look.found {
        if let Block::Key(name) = &found.block {
            take_out(&root, &found.file, name, record);
        }
    }
    problem
}

fn put_one_away(places: &Places, root: &Root, file: &Path, record: &mut Record) -> io::Result<()> {
    // A link inside of the project stays, and what it leads to goes. A link that leads out of it goes itself.
    let is_out = matches!(root.read(file), Got::Outside(_));
    let real = if is_out {
        Some(file.to_owned())
    } else {
        root.real(file)
    };
    let Some(real) = real else {
        // Another entry was about the same file.
        return Ok(());
    };
    let path = root.path.join(&real);
    let (Some(folder), Some(name)) = (path.parent(), path.file_name()) else {
        return Ok(());
    };
    let kept = blob(folder, name);
    let copy = id_of([&path.to_string_lossy()]);
    let safe = safe_place(places);
    make_private(&safe)?;
    let is_program = !is_out && {
        use std::os::unix::fs::PermissionsExt;
        fs::metadata(&path)?.permissions().mode() & 0o100 != 0
    };
    if is_out {
        // Its words are enough to make it again.
        fs::write(
            safe.join(&copy),
            fs::read_link(&path)?.as_os_str().as_encoded_bytes(),
        )?;
    } else {
        // Not with its rights: nobody runs it in there.
        fs::write(safe.join(&copy), fs::read(&path)?)?;
    }
    if kept.is_some() {
        mark(folder, name, "--skip-worktree")?;
    }
    fs::remove_file(&path)?;
    let copy = if is_out { format!("{copy} link") } else { copy };
    record.away.retain(|away| away.file != path);
    record.away.push(Away {
        file: path,
        copy,
        kept,
        is_program,
    });
    Ok(())
}

/// The content that Git keeps for this file.
fn blob(folder: &Path, name: &std::ffi::OsStr) -> Option<String> {
    let mut list = git::git(folder);
    let out = git::said(list.args(["ls-files", "-s", "-z", "--"]).arg(name))?;
    let out = String::from_utf8_lossy(&out).into_owned();
    out.split_whitespace().nth(1).map(str::to_owned)
}

fn mark(folder: &Path, name: &std::ffi::OsStr, mark: &str) -> io::Result<()> {
    let mut set = git::git(folder);
    match git::said(set.args(["update-index", mark, "--"]).arg(name)) {
        Some(_) => Ok(()),
        None => Err(io::Error::other("Git doesn't leave the file out")),
    }
}

fn take_out(root: &Root, file: &Path, name: &str, record: &mut Record) {
    let Some(real) = root.real(file).filter(|_| root.is(file, Is::File)) else {
        return;
    };
    let file = root.path.join(real);
    let config = |words: &[&str]| {
        let mut git = git::git(Path::new("/"));
        git.arg("config").arg("--file").arg(&file).args(words);
        git::said(&mut git)
    };
    let values = config(&["-z", "--get-all", name]).unwrap_or_default();
    if config(&["--unset-all", name]).is_none() {
        tracing::warn!("{name} can't be taken out of {}", file.display());
        return;
    }
    for value in String::from_utf8_lossy(&values).split_terminator('\0') {
        record.keys.push(Key {
            file: file.clone(),
            name: name.into(),
            value: value.into(),
        });
    }
}

/// Puts all of it back where it was. What is there meanwhile stays.
pub fn give_back(places: &Places, root: &Path, record: &mut Record) -> io::Result<()> {
    let safe = safe_place(places);
    let mut left = Vec::new();
    for away in std::mem::take(&mut record.away) {
        if let Err(error) = give_one_back(&safe, root, &away) {
            tracing::warn!("{} can't come back: {error}", away.file.display());
            left.push(away);
        }
    }
    record.away = left;
    for key in std::mem::take(&mut record.keys) {
        let mut git = git::git(Path::new("/"));
        git.arg("config")
            .arg("--file")
            .arg(&key.file)
            .args(["--add", &key.name, &key.value]);
        git::said(&mut git);
    }
    if record.away.is_empty() {
        Ok(())
    } else {
        Err(io::Error::other("some files couldn't be put back"))
    }
}

fn give_one_back(safe: &Path, root: &Path, away: &Away) -> io::Result<()> {
    let (copy, is_link) = match away.copy.split_once(' ') {
        Some((copy, _)) => (safe.join(copy), true),
        None => (safe.join(&away.copy), false),
    };
    let (Some(folder), Some(name)) = (away.file.parent(), away.file.file_name()) else {
        return Ok(());
    };
    // Somebody may have put a link in the way that leads somewhere else.
    let is_inside = folder
        .canonicalize()
        .is_ok_and(|folder| folder == *folder && within(&folder, root, away));
    if !is_inside {
        // The folder is gone, and with it every reason to have the file.
        if !folder.exists() {
            fs::remove_file(copy).ok();
            return Ok(());
        }
        return Err(io::Error::other("its folder leads somewhere else"));
    }
    let now = away.kept.as_ref().and_then(|_| blob(folder, name));
    if away.kept.is_some() && now.is_some() {
        mark(folder, name, "--no-skip-worktree")?;
    }
    if away.file.symlink_metadata().is_err() {
        let bytes = match &now {
            // Git has a newer one meanwhile.
            Some(newer) if away.kept.as_ref() != Some(newer) => {
                let mut show = git::git(folder);
                git::said(show.args(["cat-file", "blob", newer]))
            }
            _ => None,
        };
        let bytes = match bytes {
            Some(bytes) => bytes,
            None => fs::read(&copy)?,
        };
        if is_link {
            use std::os::unix::ffi::OsStringExt;
            std::os::unix::fs::symlink(std::ffi::OsString::from_vec(bytes), &away.file)?;
        } else {
            use std::os::unix::fs::OpenOptionsExt;
            let mode = if away.is_program { 0o755 } else { 0o644 };
            let mut file = fs::File::options()
                .write(true)
                .create_new(true)
                .mode(mode)
                .open(&away.file)?;
            io::Write::write_all(&mut file, &bytes)?;
        }
    }
    fs::remove_file(copy).ok();
    Ok(())
}

/// Another worktree of the same project has its files somewhere else, and they come back, too.
fn within(folder: &Path, root: &Path, away: &Away) -> bool {
    folder.starts_with(root)
        || crate::whose::repository_of(root).is_some_and(|own| {
            away.file
                .ancestors()
                .skip(1)
                .any(|at| crate::whose::repository_of(at).as_ref() == Some(&own))
        })
}
