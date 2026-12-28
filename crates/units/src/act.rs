//! Starts, stops or restarts one service, by its exact name, and waits until systemd is done with it.

use crate::systemd::{Listed, ManagerProxy};
use futures_util::StreamExt;
use std::time::Duration;
use zbus::Connection;

/// Longer than systemd waits for a service to stop, which is a minute and a half.
const PATIENCE: Duration = Duration::from_secs(110);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Act {
    Start,
    Stop,
    Restart,
}

impl Act {
    pub const ALL: [Act; 3] = [Act::Start, Act::Stop, Act::Restart];

    /// As it travels over the bus.
    pub fn word(self) -> &'static str {
        match self {
            Act::Start => "start",
            Act::Stop => "stop",
            Act::Restart => "restart",
        }
    }

    pub fn parse(word: &str) -> Option<Act> {
        Act::ALL.into_iter().find(|act| act.word() == word)
    }
}

/// Why nothing came of it, in a sentence for the owner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// The name can't be that of a service, or systemd has none with it.
    NotFound(String),
    /// systemd or the setup doesn't allow it.
    Refused(String),
    Failed(String),
}

impl Refusal {
    pub fn text(&self) -> &str {
        match self {
            Refusal::NotFound(text) | Refusal::Refused(text) | Refusal::Failed(text) => text,
        }
    }
}

/// Does it with the manager behind this bus. The name is checked before anybody is asked, and has to be that of a service that systemd
/// has.
pub async fn act(bus: &Connection, unit: &str, act: Act) -> Result<(), Refusal> {
    if !crate::is_name(unit) {
        return Err(Refusal::NotFound(
            "That isn't the name of a service.".into(),
        ));
    }
    let failed = |error: zbus::Error| match error {
        zbus::Error::MethodError(name, Some(why), _)
            if name.as_str() == "org.freedesktop.systemd1.OnlyByDependency" =>
        {
            tracing::info!("{why}");
            Refusal::Refused(format!(
                "{unit} can't be started or stopped by itself. It belongs to another service."
            ))
        }
        zbus::Error::MethodError(_, Some(why), _) => {
            Refusal::Failed(format!("systemd said no: {}", crate::plain(&why)))
        }
        error => Refusal::Failed(format!("systemd doesn't answer: {error}")),
    };
    let work = async {
        let manager = ManagerProxy::new(bus).await?;
        // It tells the results of jobs only to those who want to hear them.
        crate::systemd::subscribe(&manager).await?;
        let mut done = manager.receive_job_removed().await?;
        let name = format!("{unit}.service");
        let listed: Vec<Listed> = manager.list_units_by_names(&[&name]).await?;
        let load = listed
            .first()
            .filter(|one| one.0 == name)
            .map(|one| one.2.as_str());
        match load {
            Some("loaded") => {}
            Some("masked") if act == Act::Stop => {}
            Some("masked") => {
                let why = format!(
                    "{unit} never starts, because your setup says so. Its properties change that."
                );
                return Ok(Err(Refusal::Refused(why)));
            }
            _ => {
                return Ok(Err(Refusal::NotFound(format!(
                    "There is no service named {unit}."
                ))));
            }
        }
        // What waits in the way goes, as with `systemctl`.
        let job = match act {
            Act::Start => manager.start_unit(&name, "replace").await?,
            Act::Stop => manager.stop_unit(&name, "replace").await?,
            Act::Restart => manager.restart_unit(&name, "replace").await?,
        };
        while let Some(removed) = done.next().await {
            let removed = removed.args()?;
            if removed.job == job {
                return Ok(match removed.result.as_str() {
                    "done" | "skipped" => Ok(()),
                    "timeout" => Err(Refusal::Failed(format!(
                        "{unit} took too long, and systemd gave up."
                    ))),
                    "canceled" => Err(Refusal::Failed("Something else came in between.".into())),
                    "dependency" => Err(Refusal::Failed(format!(
                        "Something that {unit} needs didn't start."
                    ))),
                    _ if act == Act::Stop => Err(Refusal::Failed(format!("{unit} didn't stop."))),
                    _ => Err(Refusal::Failed(format!(
                        "{unit} didn't start. Its last lines say why."
                    ))),
                });
            }
        }
        Ok(Err(Refusal::Failed("systemd has gone away.".into())))
    };
    match tokio::time::timeout(PATIENCE, work).await {
        Ok(Ok(result)) => result,
        Ok(Err(error)) => Err(failed(error)),
        Err(_) => Err(Refusal::Failed(format!("{unit} is still busy with that."))),
    }
}
