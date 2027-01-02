//! Apps that came as a file: an AppImage, a `.deb` or a `.rpm`. `doma-downloads` unpacks them, and this gives that a job, and gets
//! what all of them need.
//!
//! [`crate::file_apps`] is about those that are in the profile.

use crate::apps::in_words;
use crate::error::{Failure, Result};
use crate::jobs::{Handle, Order};
use crate::others::nix;
use crate::service::{News, Service};
use doma_downloads::{Download, Downloads, Error, Progress};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;
use tokio::time::Instant;

/// In a system: what makes the parts that apps from elsewhere need, see `nix/modules/apps.nix`.
const MAKER: &str = "doma/make-parts.nix";

pub(crate) fn downloads(service: &Service) -> Downloads {
    Downloads::new(&service.places.home)
}

/// Only tests have another one.
pub static HELPER: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

/// The program that unpacks. That is this one, with [`doma_downloads::HELPER`].
pub(crate) fn helper() -> Result<PathBuf> {
    match HELPER.get() {
        Some(program) => Ok(program.clone()),
        None => doma_beside::program().map_err(Failure::io("/proc/self/exe")),
    }
}

pub fn list(service: &Service) -> Vec<Download> {
    downloads(service).list()
}

/// Starts to unpack a file. The job ends with `{"id": "download.…"}` once its app can be opened.
pub fn add(service: &Arc<Service>, file: &str) -> Result<String> {
    let file = PathBuf::from(file);
    let name = file
        .file_name()
        .map(|name| name.to_string_lossy().into_owned());
    let Some(name) = name.filter(|_| file.is_absolute()) else {
        return Err(Failure::refused(
            "A file has to be named with its whole path.",
        ));
    };
    let order = Order::new("apps", format!("Unpacking {name}")).about(file.to_string_lossy());
    let worker = Arc::clone(service);
    Ok(service.jobs.start(order, |job| async move {
        let service = worker;
        let (its_job, its_name) = (job.clone(), name.clone());
        let heard = Arc::new(Mutex::new(Instant::now()));
        let its_heard = Arc::clone(&heard);
        let added = service.apart(move |service| {
            let mut tell = |progress: Progress| {
                *its_heard.lock().unwrap_or_else(PoisonError::into_inner) = Instant::now();
                let done = progress.bytes_done.saturating_mul(100);
                its_job.say(
                    format!("Unpacking {its_name}"),
                    done.checked_div(progress.bytes)
                        .map(|percent| percent.min(100) as u8),
                );
            };
            let program = helper()?;
            let added =
                downloads(service).add(&file, &program, &mut tell, &|| its_job.stop.is_set());
            added.map_err(|e| why(&its_name, "opened", e))
        });
        let download = tokio::select! {
            added = job.unless_cancelled(added) => added?,
            () = silence(&heard) => {
                // Whatever still goes on ends as soon as it can.
                job.stop.stop();
                return Err(Failure::unavailable(format!(
                    "{name} can't be opened now, because the drive doesn't answer. Try again later."
                )));
            }
        };
        service.tell(News::Status);
        job.so_far(json!({ "id": download.id }));
        let link = downloads(&service).system();
        get_part(&service, &job, "usual-linux", &link, &USUAL_LINUX).await?;
        Ok(json!({ "id": download.id }))
    }))
}

/// How long unpacking may say nothing. Every file and every block of a large one says something.
const SILENCE: Duration = Duration::from_secs(120);

/// Ends once nothing was heard for that long.
pub(crate) async fn silence(heard: &Mutex<Instant>) {
    loop {
        let until = *heard.lock().unwrap_or_else(PoisonError::into_inner) + SILENCE;
        if Instant::now() >= until {
            return;
        }
        tokio::time::sleep_until(until).await;
    }
}

/// Gets the usual Linux around these apps, for **Open in VM**, which leaves nothing else behind. The job ends with `{"path": …}`.
pub fn get_usual_linux(service: &Arc<Service>) -> String {
    let order = Order::new("apps", USUAL_LINUX.text).about("usual-linux");
    let worker = Arc::clone(service);
    service.jobs.start(order, |job| async move {
        let link = downloads(&worker).system();
        let path = get_part(&worker, &job, "usual-linux", &link, &USUAL_LINUX).await?;
        Ok::<Value, Failure>(json!({ "path": path }))
    })
}

/// Once after each start: apps from before Doma knew about their links.
pub fn add_links(service: &Service) -> Result<()> {
    let done = downloads(service).add_links();
    let done = done.map_err(|e| why("The link of an app", "added", e))?;
    if done > 0 {
        tracing::info!("{done} apps from files can open their own links now.");
    }
    Ok(())
}

/// Takes an app away with everything it kept.
pub fn remove(service: &Service, id: &str) -> Result<()> {
    let title = downloads(service)
        .find(id)
        .map_or_else(|| id.to_owned(), |one| one.title);
    downloads(service)
        .remove(id)
        .map_err(|e| why(&title, "removed", e))?;
    service.tell(News::Status);
    Ok(())
}

pub(crate) fn why(name: &str, done: &str, error: Error) -> Failure {
    let text = format!("{name} can't be {done}, because {error}.");
    match error {
        Error::Stopped => Failure::cancelled(),
        Error::Full => Failure::new("disk-full", text),
        Error::Gone => Failure::not_found(text),
        _ => Failure::refused(text),
    }
}

/// Something that apps from elsewhere need, and that comes with the first of them.
pub(crate) struct Part {
    pub text: &'static str,
}

pub(crate) const USUAL_LINUX: Part = Part {
    text: "Getting what downloaded apps need. This happens only once",
};

/// Finds such a part where `link` leads to, or gets it. The link keeps it from being cleared away.
pub(crate) async fn get_part(
    service: &Arc<Service>,
    job: &Handle,
    name: &str,
    link: &Path,
    part: &Part,
) -> Result<PathBuf> {
    if let Ok(there) = link.canonicalize() {
        return Ok(there);
    }
    job.say(part.text, None);
    let maker = service.places.system.join(MAKER);
    let maker = maker.canonicalize().map_err(|_| {
        Failure::unavailable(
            "The running Doma can't get what apps from elsewhere need. Restart to finish its update.",
        )
    })?;
    let nix = nix::nix(&service.places)?;
    if let Some(folder) = link.parent() {
        std::fs::create_dir_all(folder).map_err(Failure::io(folder))?;
    }
    let made = job.unless_cancelled(async {
        let apps = [name.to_owned()];
        let plan = nix
            .work_out_set(&maker, &apps, None)
            .await
            .map_err(in_words)?;
        let built = nix.build_set(&plan, Some(link), |now| {
            if !now.text.contains(" doma-") {
                job.say(part.text, now.percent);
            }
        });
        built.await.map_err(in_words)
    });
    made.await
}
