//! The service and launcher both write records locally. The tray reads only
//! those still running, never the log or any saved result. The profile service
//! also replaces settings.json when a different profile takes effect.

use super::Tell;
use crate::model::{News, plain, tray::Build};
use anyhow::{Context, Result};
use doma_build_server::{Record, State};
use notify::event::{AccessKind, AccessMode};
use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use std::os::unix::fs::DirBuilderExt;
use std::sync::Arc;
use tokio::sync::Notify;

/// Read just Cargo's command name. Arguments following the name (especially
/// after --) can contain private paths and credentials.
fn command(args: &[String]) -> &'static str {
    if doma_build_server::folder::is_task(args) {
        return doma_build_server::folder::TASK;
    }
    let mut words = args.iter().map(String::as_str);
    while let Some(word) = words.next() {
        match word {
            "build" | "b" => return "cargo build",
            "run" | "r" => return "cargo run",
            "check" | "c" => return "cargo check",
            "clippy" => return "cargo clippy",
            "test" | "t" => return "cargo test",
            "nextest" => return "cargo nextest",
            "--" => break,
            "--config" | "--color" | "-Z" => {
                words.next();
            }
            _ => {}
        }
    }
    "Cargo"
}

fn shown(record: Record) -> Build {
    let queued = matches!(
        record.stage.as_str(),
        "Waiting for the build server" | "Waiting for the worktree"
    );
    let stage = match record.stage.as_str() {
        "" => "Starting".into(),
        _ if queued => "Queued".into(),
        text => plain(text, 80),
    };
    let mut project = plain(&record.project, 50);
    if !record.branch.is_empty() {
        project.push_str(" · ");
        project.push_str(&plain(&record.branch, 44));
    }
    let progress = record.progress().map(|(_, done, total)| (done, total));
    Build {
        id: record.id,
        project,
        command: command(&record.args).into(),
        progress,
        stage,
        queued,
    }
}

fn read(state: &State) -> Result<Option<Vec<Build>>> {
    if !state.settings()?.in_use() {
        return Ok(None);
    }
    // Even without readable reports, the server is on and the owner can open Build Monitor.
    let running = state.running().unwrap_or_else(|error| {
        tracing::warn!("cannot read the running builds: {error}");
        Vec::new()
    });
    let mut jobs: Vec<_> = running.into_iter().map(shown).collect();
    jobs.sort_by_key(|job| job.queued);
    Ok(Some(jobs))
}

pub async fn follow(state: State, tell: Tell) -> Result<()> {
    let settings = state.settings_path();
    let directory = settings
        .parent()
        .context("Missing build server folder")?
        .to_path_buf();
    let history = state.history_dir();
    let live = history.join("running");
    std::fs::DirBuilder::new()
        .mode(0o700)
        .recursive(true)
        .create(&directory)?;
    let changed = Arc::new(Notify::new());
    let folders = Arc::new(Notify::new());
    let again = folders.clone();
    let (wake, reports, markers) = (changed.clone(), history.clone(), live.clone());
    let handler = move |event: notify::Result<notify::Event>| {
        let Ok(event) = event else {
            return again.notify_one();
        };
        if event.need_rescan()
            || (!event.kind.is_access()
                && event.paths.iter().any(|p| p == &reports || p == &markers))
        {
            return again.notify_one();
        }
        let close = matches!(
            event.kind,
            EventKind::Access(AccessKind::Close(AccessMode::Write))
        );
        if event.paths.iter().any(|path| {
            (close && path.parent() == Some(&markers))
                || ((close || !event.kind.is_access())
                    && (path == &settings
                        || (path.parent() == Some(&reports)
                            && path.extension().is_some_and(|ext| ext == "json"))))
        }) {
            wake.notify_one();
        }
    };
    let config = notify::Config::default().with_follow_symlinks(false);
    let mut watcher = RecommendedWatcher::new(handler, config)?;
    watcher.watch(&directory, RecursiveMode::NonRecursive)?;
    // Subscribe before the first read. Several writes while it runs need only
    // one more read, and all tasks are asleep when nothing changes.
    let mut previous = None;
    let mut subscribe = true;
    loop {
        // The first build creates these folders. Their absence must never stop the settings watch.
        if subscribe {
            for path in [&history, &live] {
                if path.is_dir()
                    && let Err(error) = watcher.watch(path, RecursiveMode::NonRecursive)
                {
                    tracing::warn!("cannot follow the running builds: {error}");
                }
            }
        }
        let current = state.clone();
        match tokio::task::spawn_blocking(move || read(&current)).await? {
            Ok(jobs) if previous.as_ref() != Some(&jobs) => {
                tell(News::Builds(jobs.clone()));
                previous = Some(jobs);
            }
            Ok(_) => {}
            Err(error) => tracing::warn!("cannot read the build server settings: {error}"),
        }
        subscribe = tokio::select! {
            _ = folders.notified() => true,
            _ = changed.notified() => false,
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::time::Duration;
    use tokio::sync::mpsc;

    #[test]
    fn a_folder_build_shows_the_server_package_count_in_the_tray() {
        let job = shown(Record {
            args: vec![doma_build_server::folder::TASK.into()],
            stage: "Building · 118 of 301 packages".into(),
            ..Default::default()
        });
        assert_eq!(job.command, "Install from a folder");
        assert_eq!(job.progress, Some((118, 301)));
        assert!(!job.queued);
    }

    #[test]
    fn a_folder_update_in_the_queue_names_the_install() {
        let job = shown(Record {
            args: vec![doma_build_server::folder::TASK.into()],
            stage: "Waiting for the build server".into(),
            ..Default::default()
        });
        assert_eq!(job.command, "Install from a folder");
        assert!(job.queued);
    }

    #[tokio::test]
    async fn the_hammer_follows_settings_and_only_active_reports() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let state = State::new(dir.path().join("builds"), dir.path().join("cache"));
        let settings = state.settings_path();
        // A broken history folder must not hide an enabled server or prevent turning it off.
        fs::create_dir(settings.parent().unwrap())?;
        fs::write(&settings, r#"{"enabled":true,"mode":"Remote"}"#)?;
        fs::write(state.history_dir(), "not a folder")?;
        let (send, mut next) = mpsc::unbounded_channel();
        let task = tokio::spawn(follow(
            state.clone(),
            Arc::new(move |news| {
                let _ = send.send(news);
            }),
        ));
        let event = async || -> Result<_> {
            let Some(News::Builds(jobs)) =
                tokio::time::timeout(Duration::from_secs(5), next.recv()).await?
            else {
                anyhow::bail!("Build server watcher stopped")
            };
            Ok(jobs)
        };
        let mut event = event;
        assert_eq!(event().await?, Some(Vec::new()));
        let save = |words: &str| -> Result<()> {
            let temp = dir.path().join("temp");
            fs::write(&temp, words)?;
            fs::rename(temp, &settings)?;
            Ok(())
        };
        save(r#"{"enabled":false}"#)?;
        assert_eq!(event().await?, None);
        save(r#"{"enabled":true}"#)?;
        assert_eq!(event().await?, Some(Vec::new()));
        fs::remove_file(state.history_dir())?;
        fs::create_dir_all(state.history_dir().join("running"))?;
        let id = "a".repeat(32);
        let marker = state.history_dir().join("running").join(&id);
        let _file = fs::File::create_new(&marker)?;
        let start = fs::read_to_string("/proc/self/stat")?;
        let mut current = Record {
            id: id.clone(),
            project: "Program\n\u{202e}name".into(),
            args: ["test", "--", "password"].map(str::to_owned).to_vec(),
            owner_pid: std::process::id(),
            owner_start: start
                .rsplit_once(") ")
                .unwrap()
                .1
                .split_whitespace()
                .nth(19)
                .unwrap()
                .parse()
                .ok(),
            stage: "Waiting for the build server".into(),
            ..Record::default()
        };
        let write = |item: &Record| -> Result<()> {
            let path = dir.path().join("report");
            fs::write(&path, serde_json::to_vec(item)?)?;
            fs::rename(path, state.history_dir().join(format!("{id}.json")))?;
            Ok(())
        };
        write(&current)?;
        let jobs = event().await?.unwrap();
        assert!(jobs[0].queued);
        assert_eq!(jobs[0].command, "cargo test");
        assert_eq!(jobs[0].project, "Program name");
        // A temporary settings error is not a request to hide the hammer.
        save("{")?;
        assert!(read(&state).is_err());
        save(r#"{"enabled":true}"#)?;
        current.stage = "Testing · 7 of 20 tests".into();
        // Success, failure and cancellation all leave the tray, even before
        // the recorder closes its marker.
        for status in [0, 1, 130] {
            current.status = None;
            write(&current)?;
            assert_eq!(event().await?.unwrap()[0].progress, Some((7, 20)));
            current.status = Some(status);
            write(&current)?;
            assert_eq!(event().await?, Some(Vec::new()));
        }
        // On without a server for anybody is the same as off.
        save(r#"{"enabled":true,"mode":"Normal"}"#)?;
        assert_eq!(event().await?, None);
        task.abort();
        let _ = task.await;
        Ok(())
    }
}
