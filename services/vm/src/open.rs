//! From a downloaded file to an app in a machine: `doma-vm open FILE`, after a click on **Open in VM**.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use doma_bus::ProfileProxy;
use doma_bus::types::{Job, JobState};
use doma_downloads::{Downloads, Error, Found, Kind};
use futures_util::StreamExt;
use rustix::fs::FlockOperation;

use crate::cable::Cable;
use crate::run::{self, Ended, Sentence, Wish};
use crate::tell::Balloon;

/// From here on, somebody who has clicked wonders whether anything happens.
const SOON: Duration = Duration::from_millis(700);

/// Opens the file, and comes back when the app has ended. Whatever goes wrong is said in a balloon as well.
pub fn open(file: &Path, cable: Option<Cable>) -> Result<(), Sentence> {
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build();
    let runtime = runtime.map_err(|e| e.to_string())?;
    let mut balloon = Balloon::default();
    let name = file.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let done = runtime.block_on(ready(file, &name, &mut balloon));
    let done = done.and_then(|(app, mut wish)| {
        runtime.block_on(balloon.close());
        wish.cable = cable;
        let done = run::run(wish);
        // Only now nobody needs its files any more.
        drop(app);
        match done? {
            Ended::Quickly => Err("It ended right after its start. It may need something that the VM doesn't have, such as the internet.".into()),
            Ended::Fine => Ok(()),
        }
    });
    if let Err(why) = &done {
        runtime.block_on(balloon.say(&format!("{name} didn't open in a VM"), why));
    }
    done
}

/// Everything until the machine can start.
async fn ready(file: &Path, name: &str, balloon: &mut Balloon) -> Result<(Files, Wish), Sentence> {
    run::can_run()?;
    let tree = usual_linux(balloon, name).await?;
    let app = Files::new().map_err(|e| format!("There is no place to unpack it: {e}."))?;
    let started = Instant::now();
    let into = app.folder.clone();
    let (file, helper) = (file.to_owned(), helper()?);
    let unpacking = tokio::task::spawn_blocking(move || {
        doma_downloads::unpack_into(&file, &into, &helper, &mut |_| {}, &|| false)
    });
    let mut unpacking = std::pin::pin!(unpacking);
    let unpacked = tokio::select! {
        done = &mut unpacking => done,
        () = tokio::time::sleep(SOON) => {
            balloon.say(name, "Unpacking it for the VM…").await;
            unpacking.await
        }
    };
    let (kind, found) = unpacked
        .unwrap_or_else(|e| Err(Error::Disk(e.to_string())))
        .map_err(|e| format!("It can't be opened, because {e}."))?;
    tracing::info!("Unpacked in {} ms", started.elapsed().as_millis());
    let wish = wish(kind, &found, &app.folder, tree, name);
    Ok((app, wish))
}

/// The program that reads a stranger's file in a process of its own.
fn helper() -> Result<PathBuf, Sentence> {
    let program = doma_beside::program().map_err(|e| e.to_string())?;
    Ok(program.with_file_name("doma-downloads"))
}

fn wish(kind: Kind, found: &Found, app: &Path, tree: PathBuf, name: &str) -> Wish {
    let mut command: Vec<String> = Vec::new();
    let mut env = BTreeMap::new();
    if kind == Kind::AppImage {
        command.push("/app/AppRun".into());
        env.insert("APPDIR".into(), "/app".into());
    } else {
        // Where Debian has libraries. Nobody else looks there.
        let places = ["/usr/lib/x86_64-linux-gnu", "/usr/lib/aarch64-linux-gnu"];
        let there = places.iter().filter(|place| app.join(&place[1..]).is_dir());
        let there: Vec<&str> = there.copied().collect();
        if !there.is_empty() {
            env.insert("LD_LIBRARY_PATH".into(), there.join(":"));
        }
    }
    // No file is opened with it, so the places for files stay empty.
    let is_place = |word: &&String| word.len() == 2 && word.starts_with('%');
    command.extend(found.command.iter().filter(|word| !is_place(word)).cloned());
    let named = if found.package.is_empty() { name } else { &found.package };
    Wish {
        name: plain(named),
        app: Some(app.to_owned()),
        is_package: kind != Kind::AppImage,
        tree,
        command,
        env,
        ..Wish::default()
    }
}

/// A name as it can be in an ID: `Free Converter.AppImage` is `free-converter`.
fn plain(name: &str) -> String {
    let name = name.rsplit_once('.').map_or(name, |(front, end)| {
        let is_ending = ["appimage", "deb", "rpm"].contains(&&*end.to_ascii_lowercase());
        if is_ending { front } else { name }
    });
    let mut plain = String::new();
    for letter in name.chars().take(60) {
        match letter {
            letter if letter.is_ascii_alphanumeric() => plain.push(letter.to_ascii_lowercase()),
            _ if !plain.ends_with('-') => plain.push('-'),
            _ => {}
        }
    }
    match plain.trim_matches('-') {
        "" => "app".into(),
        plain => plain.into(),
    }
}

/// What programs from elsewhere expect around them. It is there after the first downloaded app, and otherwise it is fetched now.
async fn usual_linux(balloon: &mut Balloon, name: &str) -> Result<PathBuf, Sentence> {
    let home = std::env::home_dir().ok_or("There is no home folder.")?;
    if let Ok(there) = Downloads::new(&home).system().canonicalize() {
        return Ok(there);
    }
    let gone = |e: &dyn std::fmt::Display| format!("What it needs isn't there and can't be fetched: {e}");
    let bus = balloon.bus().await.map_err(|e| gone(&e))?;
    let profile = ProfileProxy::new(&bus).await.map_err(|e| gone(&e))?;
    // Before the job starts, so that nothing of it is missed.
    let mut changes = profile.receive_job_changed().await.map_err(|e| gone(&e))?;
    let id = profile.get_usual_linux().await.map_err(|e| gone(&e))?;
    let read = |text: &str| serde_json::from_str::<Job>(text).map_err(|e| gone(&e));
    let mut job = read(&profile.job(&id).await.map_err(|e| gone(&e))?)?;
    let mut said = String::new();
    loop {
        match job.state {
            JobState::Done => break,
            JobState::Failed | JobState::Cancelled => {
                return Err(job.error.unwrap_or_else(|| gone(&"it was cancelled.")));
            }
            _ if job.text != said => {
                said.clone_from(&job.text);
                balloon.say(name, &format!("{said}.")).await;
            }
            _ => {}
        }
        job = loop {
            let signal = changes.next().await.ok_or_else(|| gone(&"the profile service has ended."))?;
            let next = read(signal.args().map_err(|e| gone(&e))?.job())?;
            if next.id == id {
                break next;
            }
        };
    }
    let path = job.result.as_ref().and_then(|result| result["path"].as_str());
    path.map(PathBuf::from).ok_or_else(|| gone(&"nobody said where it is."))
}

/// The unpacked files of one app, for as long as its machine runs.
struct Files {
    folder: PathBuf,
    whole: PathBuf,
    /// As long as this is locked, the folder belongs to somebody.
    _lock: File,
}

const LOCK: &str = "lock";

impl Files {
    fn new() -> io::Result<Files> {
        let cache = std::env::var_os("XDG_CACHE_HOME").map(PathBuf::from);
        let cache = cache.or_else(|| Some(std::env::home_dir()?.join(".cache")));
        let all = cache.ok_or(io::ErrorKind::NotFound)?.join("doma/vm");
        fs::create_dir_all(&all)?;
        tidy(&all);
        Files::new_in(&all)
    }

    fn new_in(all: &Path) -> io::Result<Files> {
        let whole = tempfile::Builder::new().tempdir_in(all)?.keep();
        let lock = File::create(whole.join(LOCK))?;
        rustix::fs::flock(&lock, FlockOperation::NonBlockingLockExclusive)?;
        let folder = whole.join("app");
        fs::create_dir(&folder)?;
        Ok(Files { folder, whole, _lock: lock })
    }
}

impl Drop for Files {
    fn drop(&mut self) {
        if let Err(e) = fs::remove_dir_all(&self.whole) {
            tracing::warn!("{} stays: {e}", self.whole.display());
        }
    }
}

/// Removes what a program has left that was ended from outside.
fn tidy(all: &Path) {
    for entry in fs::read_dir(all).into_iter().flatten().flatten() {
        let folder = entry.path();
        // Somebody may just be making this one.
        let Ok(lock) = File::open(folder.join(LOCK)) else { continue };
        if rustix::fs::flock(&lock, FlockOperation::NonBlockingLockExclusive).is_ok() {
            let _ = fs::remove_dir_all(&folder);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_become_a_part_of_an_id() {
        for (name, plain_name) in [
            ("Free Converter.AppImage", "free-converter"),
            ("free-converter-1.2.3-x86_64.AppImage", "free-converter-1-2-3-x86-64"),
            ("../../etc/passwd", "etc-passwd"),
            ("\u{202e}.deb", "app"),
            ("", "app"),
            ("code", "code"),
        ] {
            assert_eq!(plain(name), plain_name);
        }
    }

    #[test]
    fn an_app_image_starts_its_own_starter_and_a_package_its_program() {
        let app = tempfile::tempdir().unwrap();
        let found = |command: &[&str]| Found {
            command: command.iter().map(|word| word.to_string()).collect(),
            ..Found::default()
        };
        let image = wish(Kind::AppImage, &found(&["--no-sandbox", "%U"]), app.path(), "/t".into(), "A.AppImage");
        assert_eq!(image.command, ["/app/AppRun", "--no-sandbox"]);
        assert_eq!(image.env["APPDIR"], "/app");
        assert!(!image.is_package);

        fs::create_dir_all(app.path().join("usr/lib/x86_64-linux-gnu")).unwrap();
        let deb = wish(Kind::Deb, &found(&["/usr/bin/a", "%F"]), app.path(), "/t".into(), "a.deb");
        assert_eq!(deb.command, ["/usr/bin/a"]);
        assert_eq!(deb.env["LD_LIBRARY_PATH"], "/usr/lib/x86_64-linux-gnu");
        assert!(deb.is_package);
    }

    #[test]
    fn nothing_of_an_app_stays_and_a_running_one_is_left_alone() {
        let all = tempfile::tempdir().unwrap();
        let running = Files::new_in(all.path()).unwrap();
        fs::write(running.folder.join("program"), "x").unwrap();
        // One that was ended from outside, and one that is just being made.
        let (left, new) = (all.path().join("left"), all.path().join("new"));
        fs::create_dir_all(left.join("app")).unwrap();
        fs::write(left.join(LOCK), "").unwrap();
        fs::create_dir(&new).unwrap();
        tidy(all.path());
        assert!(!left.exists());
        assert!(new.exists() && running.folder.join("program").exists());
        let place = running.whole.clone();
        drop(running);
        assert!(!place.exists());
    }
}
