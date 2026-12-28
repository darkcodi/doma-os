//! Brings a driver into the system: into the profile, over the network, and into the running version. It is one job after the
//! other of the profile service, which says how far each is.

use crate::app::Msg;
use doma_bus::ProfileProxy;
use doma_bus::types::{Job, JobState, PendingState, Status};
use doma_printing::Cups;
use doma_printing::drivers::Driver;
use doma_profile::{Change, Computers, Setup};
use doma_toolkit::Sender;
use futures_util::StreamExt;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use zbus::{Connection, Variant};

/// The setting with the drivers.
pub const SETTING: &str = "printing.drivers";

/// How a driver is called among what waits in Your changes.
pub fn key_of(driver: Driver) -> String {
    format!("{SETTING}.{}", driver.name())
}

/// What goes on while a printer with a driver is added.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub enum Stage {
    #[default]
    Download,
    Activate,
    Add,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum End {
    Ready,
    /// Something else waits by now that nobody has agreed to. The driver is ready, and it isn't active.
    Others,
    /// Why, as a sentence.
    Failed(String),
}

/// Something in Your changes that isn't active yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Waiting {
    pub key: String,
    /// `Blender installed`
    pub text: String,
}

/// What isn't active, without what only shows at the next start.
pub fn waits(status: &Status) -> Vec<Waiting> {
    let all = status.pending.iter();
    let all = all.filter(|one| {
        let is_over = matches!(
            one.state,
            PendingState::NeedsRestart | PendingState::NeedsSignIn
        );
        !one.shows_at_next_start() && !is_over
    });
    all.map(|one| Waiting {
        key: one.difference.key.clone(),
        text: one.difference.text.clone(),
    })
    .collect()
}

/// One driver on its way into the system, so that somebody can stop it.
#[derive(Debug, Clone, Default)]
pub struct Running(Arc<Mutex<Run>>);

#[derive(Debug, Default)]
struct Run {
    job: Option<String>,
    stopped: bool,
}

impl Running {
    fn run(&self) -> MutexGuard<'_, Run> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn is_stopped(&self) -> bool {
        self.run().stopped
    }
}

/// Writes the driver into the profile, makes the new version ready, and activates it. `agreed` are the keys of what else the owner
/// knows about.
pub async fn bring(
    cups: &Cups,
    driver: Driver,
    agreed: &[String],
    running: &Running,
    turn: u64,
    sender: &Sender<Msg>,
) -> End {
    let work = async {
        let bus = Connection::session().await?;
        let profile = ProfileProxy::new(&bus).await?;
        let is_new = write(&profile, driver, true).await?;
        if running.is_stopped() {
            // Whoever has stopped it may have looked into the profile before the driver was in there.
            if is_new {
                write(&profile, driver, false).await?;
            }
            return Ok(stopped());
        }
        let tell = |stage| {
            move |job: &Job| {
                sender.send(Msg::Brings {
                    turn,
                    stage,
                    percent: job.percent,
                });
            }
        };
        let built = follow(
            &profile,
            profile.build().await?,
            running,
            tell(Stage::Download),
        )
        .await?;
        let Some(built) = built else {
            return Ok(stopped());
        };
        let result = built.result.unwrap_or_default();
        let Some(snapshot) = result["snapshot"].as_str() else {
            return Ok(End::Failed(
                "Doma's profile service said something unexpected.".into(),
            ));
        };
        let status: Status = serde_json::from_str(&profile.status().await?).unwrap_or_default();
        let own = key_of(driver);
        let is_agreed = |one: &Waiting| one.key == own || agreed.contains(&one.key);
        if !waits(&status).iter().all(is_agreed) {
            return Ok(End::Others);
        }
        if running.is_stopped() {
            return Ok(stopped());
        }
        let begins = Msg::Brings {
            turn,
            stage: Stage::Activate,
            percent: None,
        };
        sender.send(begins);
        let job = profile.activate(snapshot).await?;
        if follow(&profile, job, running, tell(Stage::Activate))
            .await?
            .is_none()
        {
            return Ok(stopped());
        }
        Ok(match answers_again(cups).await {
            true => End::Ready,
            false => End::Failed("The driver is there, but the print service doesn't answer. Try it again in a moment.".into()),
        })
    };
    let end = work.await;
    running.run().job = None;
    end.unwrap_or_else(|error| End::Failed(plain(error)))
}

/// Nobody reads that: whoever has stopped it has closed the page.
fn stopped() -> End {
    End::Failed("It was stopped.".into())
}

/// CUPS starts again with the new drivers.
async fn answers_again(cups: &Cups) -> bool {
    for _ in 0..20 {
        if cups.look().await.is_ok() {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    false
}

/// Waits for the end of a job. `None` if somebody has stopped it.
async fn follow(
    profile: &ProfileProxy<'_>,
    id: String,
    running: &Running,
    tell: impl Fn(&Job),
) -> zbus::Result<Option<Job>> {
    running.run().job = Some(id.clone());
    if running.is_stopped()
        && let Err(error) = profile.cancel(&id).await
    {
        tracing::info!("the job goes on: {error}");
    }
    // Listening comes first, or its end could be missed.
    let mut news = profile.receive_job_changed().await?;
    let mut now = profile.job(&id).await?;
    loop {
        let job: Option<Job> = serde_json::from_str(&now).ok();
        if let Some(job) = job.filter(|job| job.id == id) {
            match job.state {
                JobState::Running | JobState::Waiting => tell(&job),
                JobState::Done => return Ok(Some(job)),
                JobState::Cancelled => return Ok(None),
                JobState::Failed => {
                    let why = job.error.unwrap_or(job.text);
                    return Err(zbus::Error::Failure(why));
                }
            }
        }
        let next = news.next().await;
        let gone =
            || zbus::Error::Failure("Doma's profile service has ended. Try it again.".into());
        now = next.ok_or_else(gone)?.args()?.job.clone();
    }
}

/// Stops what runs, and takes this driver out of the profile again, if it got there for that. If it is active already, Your
/// changes says that it goes.
pub async fn stop(driver: Option<Driver>, running: &Running) -> Result<(), String> {
    let job = {
        let mut run = running.run();
        run.stopped = true;
        run.job.clone()
    };
    let work = async {
        let bus = Connection::session().await?;
        let profile = ProfileProxy::new(&bus).await?;
        if let Some(job) = job
            && let Err(error) = profile.cancel(&job).await
        {
            // It can't be stopped halfway. The driver is taken out after that.
            tracing::info!("the job goes on: {error}");
        }
        if let Some(driver) = driver {
            write(&profile, driver, false).await?;
        }
        Ok(())
    };
    work.await.map_err(plain)
}

/// Takes a driver out of the profile.
pub async fn give_back(driver: Driver) -> Result<(), String> {
    let work = async {
        let bus = Connection::session().await?;
        write(&ProfileProxy::new(&bus).await?, driver, false).await
    };
    work.await.map(drop).map_err(plain)
}

/// Returns whether the profile is different now.
async fn write(profile: &ProfileProxy<'_>, driver: Driver, on: bool) -> zbus::Result<bool> {
    let odd = |_| zbus::Error::Failure("Doma can't read your profile.".into());
    let setup: Setup = serde_json::from_str(&profile.setup().await?).map_err(odd)?;
    let mut drivers = setup.printing.drivers;
    if drivers.iter().any(|name| name == driver.name()) == on {
        return Ok(false);
    }
    drivers.retain(|name| name != driver.name());
    if on {
        drivers.push(driver.name().into());
    }
    let change = match drivers.is_empty() {
        true => Change::Unset {
            key: SETTING.into(),
            computers: Computers::All,
        },
        false => Change::Set {
            key: SETTING.into(),
            value: drivers.into(),
            computers: Computers::All,
        },
    };
    let changes = serde_json::to_string(&[change]).unwrap_or_default();
    profile.apply(&changes).await.map(|_| true)
}

fn plain(error: zbus::Error) -> String {
    match error {
        zbus::Error::MethodError(_, Some(why), _) | zbus::Error::Failure(why) => why,
        error => {
            tracing::warn!("the driver can't be brought: {error}");
            "Doma's profile service isn't running. It starts again by itself.".into()
        }
    }
}

/// A balloon. A click on it opens the address.
pub async fn say(title: &str, text: &str, address: &str) -> zbus::Result<()> {
    const NAME: &str = "org.freedesktop.Notifications";
    // Names of printers come from strangers, and `<` in one isn't a tag.
    let text = text.replace('&', "&amp;").replace('<', "&lt;");
    let nothing: &[&str] = &[];
    let hints = HashMap::from([("x-doma-address", Variant::from(address))]);
    let body = (
        "Printers", 0u32, "print", title, text, nothing, hints, -1i32,
    );
    let bus = Connection::session().await?;
    let path = "/org/freedesktop/Notifications";
    bus.call_method(Some(NAME), path, Some(NAME), "Notify", &body)
        .await
        .map(drop)
}
