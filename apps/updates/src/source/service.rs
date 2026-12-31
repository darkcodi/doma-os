//! The read-only part ends at a frozen snapshot. Preparing and activating it are separate, explicit calls.

use super::{Editor, Kind, Msg, Result, editor};
use doma_bus::{
    ProfileProxy,
    types::{BuildsAt, FolderPreview, Job, Opened, SourcePreparation, Sources, Unchecked},
};
use doma_software::service::Trouble;
use serde::de::DeserializeOwned;

fn read<T: DeserializeOwned>(json: zbus::Result<String>) -> Result<T> {
    let json = json.map_err(trouble)?;
    serde_json::from_str(&json)
        .map_err(|_| "Doma could not read the answer from its service.".into())
}

fn trouble(error: zbus::Error) -> String {
    Trouble::from(error).text
}

async fn profile() -> Result<ProfileProxy<'static>> {
    let connection = zbus::Connection::session().await.map_err(trouble)?;
    ProfileProxy::new(&connection).await.map_err(trouble)
}

pub(super) async fn current() -> Result<(Sources, SourcePreparation)> {
    let profile = profile().await?;
    let (sources, prepared) = tokio::join!(profile.sources(), profile.source_preparation());
    // Older services can still report the running build.
    Ok((read(sources)?, read(prepared).unwrap_or_default()))
}

pub(super) async fn folder(path: &str) -> Result<FolderPreview> {
    read(profile().await?.folder_preview(path).await)
}

pub(super) async fn catalog(editor: &Editor) -> Result<BuildsAt> {
    let repo = if editor.kind.fork() {
        editor
            .address()
            .ok_or("Type the repository as owner/name or as an address.")?
    } else {
        String::new()
    };
    let branch = if editor.kind.branch() {
        editor.branch.as_str()
    } else {
        ""
    };
    read(profile().await?.builds_at(&repo, branch).await).map(editor::tidy)
}

pub(super) async fn check(
    editor: Editor,
) -> Result<(Opened, Option<FolderPreview>, Option<BuildsAt>)> {
    let profile = profile().await?;
    let offers = if editor.kind != Kind::Folder && editor.pin.is_none() && !editor.kind.branch() {
        Some(catalog(&editor).await?)
    } else {
        None
    };
    let target = editor
        .target(offers.as_ref().unwrap_or(&BuildsAt::default()))
        .ok_or("This repository has no releases. Choose a branch instead.")?;
    let mut opened: Opened = read(profile.open_on("", "", &target).await)?;
    if opened.snapshot.is_empty() {
        return Err("Doma could not prepare a preview for this computer.".into());
    }
    if opened.unchecked == Some(Unchecked::NotYet) {
        let checked: Opened = read(profile.check_build(&opened.snapshot).await)?;
        if checked.snapshot != opened.snapshot {
            return Err("The source changed while Doma was checking it. Check again.".into());
        }
        opened = checked;
    }
    let preview = if editor.kind == Kind::Folder {
        Some(read(profile.folder_preview(&opened.snapshot).await)?)
    } else {
        None
    };
    Ok((opened, preview, offers))
}

pub(super) async fn job(id: &str) -> Result<Job> {
    read(profile().await?.job(id).await)
}

pub(super) async fn start(snapshot: String, activate: bool) -> Result<String> {
    let profile = profile().await?;
    if activate {
        profile.activate(&snapshot).await.map_err(trouble)
    } else {
        profile.prepare_source(&snapshot).await.map_err(trouble)
    }
}

pub(super) async fn cancel(id: String) -> Result<()> {
    profile().await?.cancel(&id).await.map_err(trouble)
}

pub(super) fn send(
    cx: &mut doma_toolkit::Cx<crate::Msg>,
    reply: impl Future<Output = Msg> + Send + 'static,
) {
    cx.spawn(async move { crate::Msg::Source(Box::new(reply.await)) });
}
