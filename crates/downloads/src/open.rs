//! What a double click on a downloaded app does: it asks how, and then opens it in a virtual machine or in its room.

use doma_bus::types::{Job, JobState};
use doma_bus::{ProfileProxy, SessionProxy};
use futures_util::StreamExt;
use serde::Deserialize;
use std::collections::HashMap;
use std::path::Path;
use std::process::{Command, Stdio};
use zbus::Variant;

/// What `doma-ask open-in-vm` prints.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "kebab-case", tag = "open")]
enum Choice {
    InVm { internet: bool },
    WithoutVm,
    Not,
}

/// A program of this Doma build.
fn program(name: &str) -> Command {
    let beside = doma_beside::program().ok();
    let beside = beside.and_then(|program| Some(program.parent()?.join(name)));
    Command::new(
        beside
            .filter(|path| path.exists())
            .unwrap_or_else(|| name.into()),
    )
}

/// Without an answer, nothing runs.
fn ask(file: &Path) -> Choice {
    let mut question = program("doma-ask");
    let answer = question
        .arg("open-in-vm")
        .arg(file)
        .stderr(Stdio::inherit())
        .output();
    match answer {
        Ok(answer) => serde_json::from_slice(&answer.stdout).unwrap_or(Choice::Not),
        Err(error) => {
            tracing::error!(%error, "doma-ask");
            Choice::Not
        }
    }
}

/// Says why it doesn't open, if it doesn't.
pub fn open(file: &Path) -> Result<(), String> {
    let file = file.canonicalize();
    let file = file.map_err(|e| format!("The file can't be opened: {e}"))?;
    if doma_downloads::kind_of(&file).is_none() {
        let name = file.file_name().unwrap_or_default().to_string_lossy();
        return Err(format!(
            "{name} can't be opened, because {}.",
            doma_downloads::Error::Unknown
        ));
    }
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build();
    let runtime = runtime.map_err(|e| e.to_string())?;
    match ask(&file) {
        Choice::Not => Ok(()),
        Choice::InVm { internet } => {
            let mut machine = program("doma-vm");
            machine
                .arg("open")
                .args(internet.then_some("--internet"))
                .arg(&file);
            // It is the machine from here on, and says itself what goes wrong.
            let error = std::os::unix::process::CommandExt::exec(&mut machine);
            Err(format!("The virtual machine doesn't start: {error}"))
        }
        Choice::WithoutVm => runtime.block_on(async {
            let bus = zbus::Connection::session()
                .await
                .map_err(|e| in_words(&e))?;
            let mut balloon = Balloon::new(&bus);
            let opened = open_here(&bus, &file, &mut balloon).await;
            match &opened {
                Ok(()) => balloon.close().await,
                Err(why) => {
                    let name = file.file_name().unwrap_or_default().to_string_lossy();
                    balloon.show(&format!("{name} doesn't open"), why, 0).await;
                }
            }
            opened
        }),
    }
}

async fn open_here(
    bus: &zbus::Connection,
    file: &Path,
    balloon: &mut Balloon<'_>,
) -> Result<(), String> {
    let profile = ProfileProxy::new(bus).await.map_err(|e| in_words(&e))?;
    // Before the job starts, so that nothing of it is missed.
    let mut changes = profile
        .receive_job_changed()
        .await
        .map_err(|e| in_words(&e))?;
    let path = file.to_string_lossy();
    let id = profile
        .add_download(&path)
        .await
        .map_err(|e| in_words(&e))?;
    let read = |text: &str| serde_json::from_str::<Job>(text).map_err(|e| e.to_string());
    let mut job = read(&profile.job(&id).await.map_err(|e| in_words(&e))?)?;
    let mut said = String::new();
    loop {
        match job.state {
            JobState::Done => break,
            JobState::Cancelled => return Ok(()),
            JobState::Failed => return Err(job.error.unwrap_or_else(|| "Nobody said why.".into())),
            _ if job.text != said => {
                said.clone_from(&job.text);
                let name = file.file_name().unwrap_or_default().to_string_lossy();
                balloon.show(&name, &format!("{said}."), 0).await;
            }
            _ => {}
        }
        job = loop {
            let gone = || "Doma's profile service has ended. Open the file again.".to_owned();
            let signal = changes.next().await.ok_or_else(gone)?;
            let next = read(signal.args().map_err(|e| in_words(&e))?.job())?;
            if next.id == id {
                break next;
            }
        };
    }
    let app = job.result.as_ref().and_then(|result| result["id"].as_str());
    let app = app.ok_or("Nobody said which app it is.")?;
    let session = SessionProxy::new(bus).await.map_err(|e| in_words(&e))?;
    let token = std::env::var("XDG_ACTIVATION_TOKEN").unwrap_or_default();
    session
        .open(app, &[], &token)
        .await
        .map_err(|e| in_words(&e))?;
    Ok(())
}

fn in_words(error: &zbus::Error) -> String {
    match error {
        zbus::Error::MethodError(_, Some(text), _) => text.clone(),
        other => other.to_string(),
    }
}

/// One balloon that says what goes on.
struct Balloon<'a> {
    bus: &'a zbus::Connection,
    id: u32,
}

impl<'a> Balloon<'a> {
    fn new(bus: &'a zbus::Connection) -> Self {
        Balloon { bus, id: 0 }
    }

    async fn call<T>(&self, method: &str, arguments: &T) -> zbus::Result<zbus::Message>
    where
        T: serde::Serialize + zbus::zvariant::DynamicType,
    {
        let name = "org.freedesktop.Notifications";
        let call = self.bus.call_method(
            Some(name),
            "/org/freedesktop/Notifications",
            Some(name),
            method,
            arguments,
        );
        call.await
    }

    async fn show(&mut self, title: &str, text: &str, time: i32) {
        let nothing: Vec<&str> = Vec::new();
        let hints: HashMap<&str, Variant> = HashMap::new();
        // Its text can have markup, and names of files must have none.
        let text = text.replace('&', "&amp;").replace('<', "&lt;");
        let arguments = (
            "Doma", self.id, "software", title, text, nothing, hints, time,
        );
        match self
            .call("Notify", &arguments)
            .await
            .and_then(|answer| answer.body().deserialize())
        {
            Ok(id) => self.id = id,
            Err(error) => tracing::warn!(%error, "no balloon: {title}"),
        }
    }

    async fn close(&self) {
        if self.id != 0 {
            let _ = self.call("CloseNotification", &(self.id,)).await;
        }
    }
}
