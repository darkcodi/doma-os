//! Install the exact snapshot frozen at the click. A selected server is a
//! requirement for this job, including when applying its settings failed or
//! the activation helper is still an older version.

use super::{
    Handle, Prepared, Service, Wanted, build_without_server, prepare_using, remember_ready,
};
use crate::sets::{self, Set};
use crate::{Failure, Result};
use doma_build_server::State;
use doma_build_server::folder::{Builder, Plan};
use doma_bus::ActivationProxy;
use doma_profile::{BuildMode, BuildServerSettings};
use doma_snapshot::{DOMA_SOURCE, Snapshot};
use std::os::fd::{AsFd, BorrowedFd};
use std::path::PathBuf;
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::UnixStream;

async fn cargo_folder(snapshot: &std::path::Path) -> Result<bool> {
    let marker = snapshot
        .join(DOMA_SOURCE)
        .join("nix/archives/artifacts.nix");
    tokio::fs::try_exists(&marker)
        .await
        .map_err(Failure::io(&marker))
}

// A repository can contain the same file. Only a folder explicitly chosen
// on this computer can send its frozen sources to the selected server.
pub(super) async fn uses_server(
    chosen_here: bool,
    snapshot: &std::path::Path,
    host: Option<&BuildServerSettings>,
) -> Result<bool> {
    Ok(chosen_here
        && host.is_some_and(|s| s.enabled && s.mode != BuildMode::Normal)
        && cargo_folder(snapshot).await?)
}

fn failed(why: impl std::fmt::Display) -> Failure {
    Failure::new(
        "build-failed",
        format!(
            "The selected build server couldn't install this Doma. Check Build server and try again.\n\n{why:#}"
        ),
    )
}

fn selected(state: Option<&State>, host: Option<&BuildServerSettings>) -> Result<Option<Builder>> {
    let Some(host) = host.filter(|host| host.enabled && host.mode != BuildMode::Normal) else {
        return Ok(None);
    };
    let state = state.ok_or_else(|| failed("The build server settings aren't available."))?;
    // A restored profile can name a PC that hasn't been paired here, or a
    // failed settings change can have left another server running.
    let builder = state.folder_builder().map_err(failed)?;
    if builder.is_none() || &state.import_host().map_err(failed)? != host {
        return Err(failed(
            "Build server hasn't applied the settings of this profile.",
        ));
    }
    Ok(builder)
}

pub(crate) async fn install_folder(
    service: &Arc<Service>,
    job: &Handle,
    wanted: &Wanted,
) -> Result<(Prepared, Option<Set>)> {
    let host = wanted.snapshot.setup.build_server.clone();
    let route = || {
        let host = host.clone();
        service.apart(move |service| {
            if service.loaded()?.setup.build_server != host {
                return Err(failed("The build server choice changed."));
            }
            selected(service.app_settings.get(), host.as_ref())
        })
    };
    let Some(builder) = route().await? else {
        if cargo_folder(&wanted.snapshot.folder).await? {
            return Err(Failure::new(
                "build-failed",
                "To install edits from this folder, enable Build server in Control Panel and select this computer or a paired computer. Then try again.",
            ));
        }
        return Ok((build_without_server(service, job, wanted).await?, None));
    };
    let prepared = job
        .unless_cancelled(prepare_using(
            service,
            job,
            &wanted.snapshot,
            &wanted.machine,
            Some(builder.clone()),
        ))
        .await?;
    if route().await?.as_ref() != Some(&builder) {
        return Err(failed("The build server choice changed."));
    }
    // Register the guarded set before publishing the new system. Even the
    // background app jobs must find it ready for this maker and app list.
    let system = PathBuf::from(&prepared.system);
    let apps = wanted.snapshot.setup.software.apps.clone();
    let set = service
        .apart(move |service| sets::from_folder(&service.places, &system, &apps))
        .await?;
    Ok((remember_ready(service, wanted, prepared).await?, Some(set)))
}

/// Only the filtered source subtree travels to the selected computer.
/// The profile, hardware and encrypted passwords stay with the activation helper.
async fn supply(mut wire: UnixStream, source: PathBuf, builder: Builder) -> Result<()> {
    let length = wire.read_u64().await.map_err(failed)?;
    if length > 1024 * 1024 {
        return Err(failed("The list of programs is too large."));
    }
    let mut request = vec![0; length as usize];
    wire.read_exact(&mut request).await.map_err(failed)?;
    let plan: Plan = serde_json::from_slice(&request).map_err(failed)?;
    // Dropping this future, including when the helper goes away, signals
    // cancellation to the blocking client even if the job is still queued.
    let (stop, held) = std::os::unix::net::UnixStream::pair().map_err(failed)?;
    let file = tokio::task::spawn_blocking(move || builder.build_cancellable(&source, &plan, stop))
        .await
        .map_err(failed)?
        .map_err(failed)?;
    drop(held);
    let mut file = tokio::fs::File::from_std(file);
    tokio::io::copy(&mut file, &mut wire)
        .await
        .map_err(failed)?;
    wire.shutdown().await.map_err(failed)
}

pub(super) async fn prepare(
    helper: &ActivationProxy<'_>,
    folder: BorrowedFd<'_>,
    hardware: BorrowedFd<'_>,
    passwords: BorrowedFd<'_>,
    snapshot: &Snapshot,
    builder: Builder,
) -> Result<String> {
    let (here, there) = UnixStream::pair().map_err(failed)?;
    let call = helper.prepare_folder(
        folder.into(),
        hardware.into(),
        passwords.into(),
        there.as_fd().into(),
    );
    tokio::pin!(call);
    let answer = tokio::select! {
        biased;
        // The helper may have this exact result already.
        done = &mut call => done,
        result = supply(here, snapshot.folder.join(DOMA_SOURCE), builder) => {
            result?;
            call.await
        }
    };
    match answer {
        Err(zbus::Error::FDO(error)) if matches!(*error, zbus::fdo::Error::UnknownMethod(_)) => {
            Err(failed(
                "This computer's activation helper doesn't support Folder updates with Build server.",
            ))
        }
        done => Ok(done?),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn only_explicit_local_folders_use_the_selected_cargo_server_for_profile_builds() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let mut settings = BuildServerSettings {
            enabled: true,
            mode: BuildMode::Local,
            ..Default::default()
        };
        assert!(!uses_server(true, root, Some(&settings)).await.unwrap());
        let marker = root.join(DOMA_SOURCE).join("nix/archives/artifacts.nix");
        std::fs::create_dir_all(marker.parent().unwrap()).unwrap();
        std::fs::write(marker, b"").unwrap();
        assert!(!uses_server(false, root, Some(&settings)).await.unwrap());
        assert!(!uses_server(true, root, None).await.unwrap());
        assert!(uses_server(true, root, Some(&settings)).await.unwrap());
        settings.mode = BuildMode::Remote;
        assert!(uses_server(true, root, Some(&settings)).await.unwrap());
        settings.enabled = false;
        assert!(!uses_server(true, root, Some(&settings)).await.unwrap());
        settings.enabled = true;
        settings.mode = BuildMode::Normal;
        assert!(!uses_server(true, root, Some(&settings)).await.unwrap());
    }

    #[test]
    fn an_unapplied_or_unpaired_destination_never_becomes_a_local_build() {
        let folder = tempfile::tempdir().unwrap();
        let state = State::new(folder.path().into(), folder.path().join("cache"));
        let mut settings = BuildServerSettings::default();
        assert!(selected(None, Some(&settings)).unwrap().is_none());
        settings.enabled = true;
        settings.mode = BuildMode::Normal;
        assert!(selected(None, Some(&settings)).unwrap().is_none());
        settings.mode = BuildMode::Local;
        assert!(selected(None, Some(&settings)).is_err());
        assert!(selected(Some(&state), Some(&settings)).is_err());
        let local = doma_build_server::Settings {
            enabled: true,
            ..Default::default()
        };
        std::fs::write(state.settings_path(), serde_json::to_vec(&local).unwrap()).unwrap();
        assert!(selected(Some(&state), Some(&settings)).unwrap().is_some());
        settings.mode = BuildMode::Remote;
        settings.remote = Some("127.0.0.1:42173".parse().unwrap());
        assert!(selected(Some(&state), Some(&settings)).is_err());
        let remote = doma_build_server::Settings {
            mode: doma_build_server::BuildMode::Remote,
            ..local
        };
        std::fs::write(state.settings_path(), serde_json::to_vec(&remote).unwrap()).unwrap();
        assert!(selected(Some(&state), Some(&settings)).is_err());
    }
}
