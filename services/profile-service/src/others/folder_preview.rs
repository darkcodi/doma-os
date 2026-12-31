//! A comparison never takes over a source or starts a build. A review can pass the exact
//! snapshot from open_on so the list and the eventual choice refer to the same bytes.

use super::{local_build, open_on};
use crate::{Failure, Result, Service};
use doma_bus::types::{BuildAt, FolderPreview};
use doma_profile::{BuildMode, Setup};
use doma_snapshot::{
    Build, Manifest, Snapshot, folder_changes_from, folder_history, locked_commit,
};
use std::collections::BTreeSet;
use std::path::Path;
use std::sync::Arc;

pub async fn preview(service: &Arc<Service>, folder: String) -> Result<FolderPreview> {
    let name = if folder.starts_with("sha256-") {
        folder
    } else {
        let folder = if folder.is_empty() {
            local_build(&service.places)
                .ok_or_else(|| Failure::not_found("Select a Doma folder first."))?
        } else {
            folder
        };
        if !Path::new(&folder).is_absolute() && !folder.starts_with("~/") {
            return Err(Failure::refused("Choose a folder on this computer."));
        }
        open_on(service, "", "", &folder).await?.snapshot
    };
    service
        .apart(move |service| {
            let places = &service.places;
            let snapshot = Snapshot::open(&places.snapshots(), &name)?;
            let next = snapshot.manifest()?;
            let folder = snapshot
                .build_folder
                .as_deref()
                .filter(|path| next.build == Build::Folder && Path::new(path).is_absolute())
                .ok_or_else(|| Failure::refused("Choose a folder on this computer."))?;
            let root = Path::new(folder);

            let running = std::fs::read(places.recorded("snapshot.json"))
                .ok()
                .and_then(|bytes| serde_json::from_slice::<Manifest>(&bytes).ok());
            let mut shown = FolderPreview {
                server: server(&service.setup()?),
                ..FolderPreview::default()
            };
            if let Some(revision) = next.folder_revision.as_ref() {
                shown.latest = Some(revision.commit.clone());
                shown.edits = revision.edits;
            }
            let mut files = match running.as_ref() {
                Some(before) if !matches!(before.build, Build::Release { .. }) => {
                    match &before.build {
                        Build::Repository { commit, .. } => shown.current = Some(commit.clone()),
                        _ => {
                            if let Some(old) = &before.folder_revision {
                                shown.current = Some(old.commit.clone());
                                shown.current_edits = old.edits;
                            }
                        }
                    }
                    changed_files(before, &next)
                }
                _ => {
                    shown.current = std::fs::read(places.recorded("flake.lock"))
                        .ok()
                        .and_then(|lock| locked_commit(&lock));
                    shown
                        .current
                        .as_deref()
                        .filter(|_| shown.latest.is_some())
                        .and_then(|current| folder_changes_from(root, current, &snapshot))
                        .unwrap_or_default()
                }
            };
            if let (Some(current), Some(latest)) = (&shown.current, &shown.latest)
                && let Some(history) = folder_history(root, current, latest)
            {
                shown.behind = Some(history.behind);
                shown.commits = history
                    .commits
                    .into_iter()
                    .map(|(commit, title)| BuildAt {
                        commit,
                        title,
                        ..BuildAt::default()
                    })
                    .collect();
            }
            shown.file_count = files.len() as u64;
            files.truncate(500);
            for path in &mut files {
                *path = path.replace(char::is_control, "�");
            }
            shown.files = files;
            Ok(shown)
        })
        .await
}

fn changed_files(running: &Manifest, next: &Manifest) -> Vec<String> {
    running
        .files
        .keys()
        .chain(next.files.keys())
        .filter(|name| running.files.get(*name) != next.files.get(*name))
        .filter_map(|name| name.strip_prefix("doma-source/"))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .map(str::to_owned)
        .collect()
}

fn server(setup: &Setup) -> Option<String> {
    let builder = setup.build_server.as_ref().filter(|b| b.enabled)?;
    match builder.mode {
        BuildMode::Local => Some("This computer".to_owned()),
        BuildMode::Remote => Some(
            builder
                .remote
                .map_or_else(|| "Paired computer".into(), |addr| addr.ip().to_string()),
        ),
        BuildMode::Normal => None,
    }
}
