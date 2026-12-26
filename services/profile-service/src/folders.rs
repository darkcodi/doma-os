//! Folders to keep. The folder helper moves the files, and the profile gets its rule once they are safe
//! (docs/ARCHITECTURE.md, "What survives a restart").

use crate::error::{Failure, Result};
use crate::jobs::{Handle, Order};
use crate::own::{Agreed, change};
use crate::places::{boot, write_whole};
use crate::service::{Now, Service};
use doma_bus::FoldersProxy;
use doma_bus::types::Folder;
use doma_profile::{Change, Computers, FolderState, check_folder, file_rule, folder_state};
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// What this module remembers in `folders.json`, for after a restart of the service or the computer.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
struct Notes {
    /// The start of the computer that `stopped` is about.
    boot: String,
    /// Folders whose rule went away since then. They stay until the next one.
    stopped: BTreeSet<String>,
    /// Folders that are being moved, and that get their rule afterwards. If that is interrupted, the helper finishes the
    /// move at the next boot, and the rule is written when the service starts.
    moving: BTreeSet<String>,
}

fn notes_path(service: &Service) -> PathBuf {
    service.places.state.join("folders.json")
}

fn notes(service: &Service) -> Notes {
    let text = std::fs::read(notes_path(service)).unwrap_or_default();
    let mut notes: Notes = serde_json::from_slice(&text).unwrap_or_default();
    let now = boot();
    if notes.boot != now {
        notes.boot = now;
        notes.stopped.clear();
    }
    notes
}

fn remember(service: &Service, how: impl FnOnce(&mut Notes)) -> Result<()> {
    // Its own turn, so that two of these don't overwrite each other.
    static TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _turn = TURN.lock().unwrap_or_else(|error| error.into_inner());
    let before = notes(service);
    let mut after = before.clone();
    how(&mut after);
    if after == before {
        return Ok(());
    }
    write_whole(&notes_path(service), &serde_json::to_vec(&after)?)
}

/// What Explorer shows about a folder or file.
pub fn folder(service: &Service, path: &str) -> Result<Folder> {
    let path = check_folder(path)?;
    let setup = service.setup()?;
    let state = folder_state(&setup.keep.folders, &path);
    let rule = file_rule(&setup.files, &path).map(|(_, rule)| rule);
    let stopped = |folder: &String| {
        path.strip_prefix(folder.as_str())
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    };
    Ok(Folder {
        until_reboot: state == FolderState::Temporary && notes(service).stopped.iter().any(stopped),
        included: rule.is_some_and(|rule| rule.include),
        encrypted: rule.is_some_and(|rule| rule.include && rule.encrypted),
        state,
        path,
    })
}

/// Refuses early what the helper would refuse later. The helper looks again, because this can change.
fn check_on_disk(service: &Service, path: &str) -> Result<()> {
    let places = &service.places;
    let mut place = places.home.clone();
    let parts: Vec<&str> = path.trim_start_matches("~/").split('/').collect();
    for part in parts.iter().filter(|part| !part.is_empty()) {
        place.push(part);
        let about = match std::fs::symlink_metadata(&place) {
            Ok(about) => about,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Err(Failure::new("no-folder", format!("{path} doesn't exist.")));
            }
            Err(error) => return Err(Failure::failed(format!("{path}: {error}"))),
        };
        if about.is_symlink() {
            let link = places.from_home(&place).unwrap_or_else(|| path.into());
            let real = place.canonicalize().ok();
            let real = real.and_then(|real| {
                let home = places.home.canonicalize().ok()?;
                Some(format!("~/{}", real.strip_prefix(home).ok()?.to_str()?))
            });
            let text = match real {
                Some(real) => format!("{link} is a link. Keep the folder it leads to: {real}."),
                None => format!("{link} is a link that leads outside your home folder."),
            };
            return Err(Failure::new("folder-is-link", text));
        }
        if !about.is_dir() {
            let file = places.from_home(&place).unwrap_or_else(|| path.into());
            let text = format!("{file} is a file. Only folders can be kept.");
            return Err(Failure::new("not-a-folder", text));
        }
    }
    Ok(())
}

/// Starts to keep a folder. Returns the job.
pub async fn keep(service: &Arc<Service>, path: &str) -> Result<String> {
    let path = check_folder(path)?;
    let folder = path.clone();
    let state = service
        .apart(move |service| {
            let loaded = service.loaded()?;
            let state = folder_state(&loaded.setup.keep.folders, &folder);
            if state == FolderState::Temporary {
                if service.visiting()?.is_some() {
                    return Err(Failure::on_a_visit());
                }
                // A profile that can't be changed is better noticed before a hundred gigabytes have moved.
                if let Now::Broken { problems, .. } = service.now() {
                    return Err(problems.into());
                }
                check_on_disk(service, &folder)?;
            }
            Ok(state)
        })
        .await?;
    let result = json!({"path": path});
    if state != FolderState::Temporary {
        return Ok(service
            .jobs
            .done("keep", &format!("{path} is kept"), result));
    }
    let ring = Arc::clone(service);
    let order = Order::new("keep", format!("Keeping {path}"))
        .about(path.clone())
        .keeps_going("Doma is moving the files of this folder, and stops only once they are safe.")
        // The helper hears of nothing else while a folder is moved. It may also have to forget this one again.
        .then(move || ring.folders_changed.notify_one());
    let service = Arc::clone(service);
    let jobs = Arc::clone(&service.jobs);
    Ok(jobs.start(order, move |job| async move {
        move_and_keep(&service, &path, &job).await.map(|()| result)
    }))
}

async fn move_and_keep(service: &Arc<Service>, path: &str, job: &Handle) -> Result<()> {
    let moved = match service.helper(doma_bus::FOLDERS).await? {
        Some(bus) => {
            let helper = FoldersProxy::new(&bus).await?;
            let folder = path.to_owned();
            service
                .apart(move |service| {
                    remember(service, |notes| {
                        notes.moving.insert(folder);
                    })
                })
                .await?;
            let moved = with_progress(&helper, job, async { helper.keep(path).await }).await;
            moved.map(|()| Some(helper))
        }
        // Without the helper, there is no clean start that the folder would have to survive.
        None => Ok(None),
    };
    let folder = path.to_owned();
    let helper = match moved {
        Ok(helper) => helper,
        Err(failure) => {
            service
                .apart(move |service| forget_move(service, &folder))
                .await?;
            return Err(failure);
        }
    };
    // The rule comes last.
    let written = service
        .apart(move |service| {
            let rule = Change::Keep {
                folder: folder.clone(),
                computers: Computers::All,
            };
            change(service, &[rule], &Agreed::ToAll)?;
            remember(service, |notes| {
                notes.moving.remove(&folder);
                notes.stopped.remove(&folder);
            })
        })
        .await;
    if let (Err(_), Some(helper)) = (&written, helper) {
        // The profile doesn't want it, so it isn't kept. Its files stay where they are.
        let folder = path.to_owned();
        service
            .apart(move |service| forget_move(service, &folder))
            .await?;
        if let Err(error) = helper.stop_keeping(path).await {
            tracing::warn!("{path} is still on the folder helper's list: {error}");
        }
    }
    written
}

fn forget_move(service: &Service, folder: &str) -> Result<()> {
    remember(service, |notes| {
        notes.moving.remove(folder);
    })
}

/// Waits for the helper, and turns what it says meanwhile into the job's progress.
async fn with_progress<T>(
    helper: &FoldersProxy<'_>,
    job: &Handle,
    work: impl Future<Output = zbus::Result<T>>,
) -> Result<T> {
    let mut moving = helper.receive_moving().await?;
    tokio::pin!(work);
    loop {
        tokio::select! {
            biased;
            Some(signal) = moving.next() => {
                if let Ok(now) = signal.args() {
                    tell(job, now.path(), now.phase(), *now.done(), *now.total(), now.detail());
                }
            }
            done = &mut work => return Ok(done?),
        }
    }
}

fn tell(job: &Handle, path: &str, phase: &str, done: u64, total: u64, detail: &str) {
    let percent = (done.min(total) * 100).checked_div(total);
    let percent = percent.and_then(|percent| u8::try_from(percent).ok());
    match phase {
        "waiting" => {
            let programs: Vec<&str> = detail
                .split(',')
                .map(str::trim)
                .filter(|name| !name.is_empty())
                .collect();
            let programs = match programs.as_slice() {
                [] => "every program that uses the folder".into(),
                [one] => (*one).to_owned(),
                [more @ .., last] => format!("{} and {last}", more.join(", ")),
            };
            job.wait(format!("Close {programs} to go on"));
        }
        "checking" => job.say(format!("Checking the copy of {path}"), percent),
        "switching" => job.say(format!("Finishing {path}"), percent),
        _ => job.say(format!("Copying {path}"), percent),
    }
}

/// Takes the rule away. The folder stays until the next restart.
pub async fn stop_keeping(service: &Arc<Service>, path: &str) -> Result<()> {
    let path = check_folder(path)?;
    let folder = path.clone();
    let changed = service
        .apart(move |service| {
            let rule = Change::StopKeeping {
                folder: folder.clone(),
                computers: Computers::All,
            };
            let done = change(service, &[rule], &Agreed::ToAll)?;
            let changed = matches!(done, crate::own::Outcome::Done(done) if done.changed);
            if changed {
                remember(service, |notes| {
                    notes.stopped.insert(folder);
                })?;
            }
            Ok(changed)
        })
        .await?;
    if changed && let Some(bus) = service.helper(doma_bus::FOLDERS).await? {
        FoldersProxy::new(&bus).await?.stop_keeping(&path).await?;
    }
    Ok(())
}

/// Keeps the helper's own list like the one in the profile, whoever changes it. Never ends.
pub async fn follow(service: Arc<Service>) {
    if let Err(failure) = go_on(&service).await {
        tracing::warn!("An interrupted move can't be finished: {failure}");
    }
    let missed = Arc::new(AtomicBool::new(false));
    loop {
        if let Err(failure) = tell_helper(&service, &missed).await {
            tracing::warn!("The folder helper doesn't take the list: {failure}");
        }
        service.folders_changed.notified().await;
    }
}

/// Writes the rules of folders whose move was interrupted, and that the helper has moved since.
async fn go_on(service: &Arc<Service>) -> Result<()> {
    let moving = service.apart(|service| Ok(notes(service).moving)).await?;
    if moving.is_empty() {
        return Ok(());
    }
    let Some(bus) = service.helper(doma_bus::FOLDERS).await? else {
        return Ok(());
    };
    let kept = FoldersProxy::new(&bus).await?.list().await?;
    service
        .apart(move |service| {
            for folder in moving {
                if kept.contains(&folder) {
                    let rule = Change::Keep {
                        folder: folder.clone(),
                        computers: Computers::All,
                    };
                    change(service, &[rule], &Agreed::ToAll)?;
                }
                forget_move(service, &folder)?;
            }
            Ok(())
        })
        .await
}

/// Gives the folder helper the list in the profile, if its own is another one. If that has to wait because folders are
/// being moved, it says so in `missed`.
async fn tell_helper(service: &Arc<Service>, missed: &Arc<AtomicBool>) -> Result<()> {
    // A broken profile says nothing about folders, so nothing is stopped because of it.
    let Now::Good(loaded) = service.now() else {
        return Ok(());
    };
    let Some(bus) = service.helper(doma_bus::FOLDERS).await? else {
        return Ok(());
    };
    let helper = FoldersProxy::new(&bus).await?;
    // These don't have to wait for a folder that is being moved, which can take until somebody closes a program.
    let carried = carried(&loaded.setup);
    helper
        .set_carried(&carried.iter().map(String::as_str).collect::<Vec<_>>())
        .await?;
    helper.tidy(loaded.setup.storage.cleared_days).await?;
    // That folder is on the helper's list, and has no rule yet. When it is done, this runs again.
    if service.jobs.is_running("keep") {
        missed.store(true, Ordering::SeqCst);
        return Ok(());
    }
    let wanted: BTreeSet<String> = loaded.setup.keep.folders.iter().cloned().collect();
    let there: BTreeSet<String> = helper.list().await?.into_iter().collect();
    let stopped: Vec<String> = there.difference(&wanted).cloned().collect();
    service
        .apart(move |service| {
            remember(service, |notes| {
                notes.stopped.extend(stopped);
                notes
                    .stopped
                    .retain(|folder| !wanted_covers(&loaded.setup.keep.folders, folder));
            })
        })
        .await?;
    if wanted == there {
        return Ok(());
    }
    // New folders have to be moved, which takes as long as with a click.
    missed.store(false, Ordering::SeqCst);
    let (ring, missed) = (Arc::clone(service), Arc::clone(missed));
    let order = Order::new("keep", "Keeping the folders of your profile")
        .about("the list")
        .keeps_going(
            "Doma is moving the files of these folders, and stops only once they are safe.",
        )
        // Without a change in the meantime, the same list would only fail or be right again.
        .then(move || {
            if missed.load(Ordering::SeqCst) {
                ring.folders_changed.notify_one();
            }
        });
    service.jobs.start(order, move |job| async move {
        let helper = FoldersProxy::new(&bus).await?;
        let list: Vec<&str> = wanted.iter().map(String::as_str).collect();
        let done = with_progress(&helper, &job, async { helper.set_list(&list).await }).await;
        done.map(|()| Value::Null)
    });
    Ok(())
}

fn wanted_covers(rules: &[String], folder: &str) -> bool {
    folder_state(rules, folder) != FolderState::Temporary
}

/// Included files outside of kept folders. They survive a restart, too (docs/PROFILES.md, "How an included file
/// behaves").
fn carried(setup: &doma_profile::Setup) -> Vec<String> {
    let entries = setup.files.iter();
    entries
        .filter(|(path, rule)| rule.include && !wanted_covers(&setup.keep.folders, path))
        .map(|(path, _)| path.clone())
        .collect()
}

/// Temporary folders with files in them. Every start begins with an empty home folder, so all of these files are new.
pub fn at_risk(service: &Service) -> Result<Vec<String>> {
    let setup = service.setup()?;
    let mut found = Vec::new();
    look(&service.places.home, "~/", &setup, &mut found, 0);
    Ok(found)
}

/// What apps put here can be made again at any time.
const DISPOSABLE: &[&str] = &["~/.cache", "~/.local/share/Trash"];

fn look(
    folder: &Path,
    name: &str,
    setup: &doma_profile::Setup,
    found: &mut Vec<String>,
    depth: usize,
) {
    let rules = &setup.keep.folders;
    let mut entries: Vec<_> = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .collect();
    entries.sort_by_key(std::fs::DirEntry::file_name);
    let mut loose = false;
    for entry in entries {
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        let Some(own) = entry.file_name().to_str().map(String::from) else {
            loose |= kind.is_file();
            continue;
        };
        let path = format!("{}/{own}", name.trim_end_matches('/'));
        if kind.is_file() {
            // Hidden files right in the home folder come from shells and the like, all the time.
            let noise = depth == 0 && own.starts_with('.');
            let included = file_rule(&setup.files, &path).is_some_and(|(_, rule)| rule.include);
            loose |= !noise && !included;
            continue;
        }
        if !kind.is_dir()
            || DISPOSABLE.contains(&path.as_str())
            || folder_state(rules, &path) != FolderState::Temporary
        {
            continue;
        }
        let inside = format!("{path}/");
        if rules.iter().any(|rule| rule.starts_with(&inside)) {
            // Partly kept, so it isn't at risk as a whole.
            look(&entry.path(), &path, setup, found, depth + 1);
        } else if has_file(&entry.path(), &path, setup) {
            found.push(path);
        }
    }
    if loose {
        found.push(name.to_owned());
        found.sort();
    }
}

/// Whether there is any file in it that would be gone.
fn has_file(folder: &Path, name: &str, setup: &doma_profile::Setup) -> bool {
    let mut folders = vec![(folder.to_owned(), name.to_owned())];
    while let Some((folder, name)) = folders.pop() {
        for entry in std::fs::read_dir(&folder).into_iter().flatten().flatten() {
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let path = format!("{name}/{}", entry.file_name().to_string_lossy());
            if kind.is_dir() {
                folders.push((entry.path(), path));
            } else if kind.is_file()
                && !file_rule(&setup.files, &path).is_some_and(|(_, rule)| rule.include)
            {
                return true;
            }
        }
    }
    false
}
