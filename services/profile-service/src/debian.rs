//! Software can name an app, never a download URL, an archive path, a signing key or a list of dependencies.
//! The profile sets the sources. The service checks the signed indexes again before installing.

use crate::caller::Caller;
use crate::downloads::{self, USUAL_LINUX, get_part};
use crate::jobs::{Handle, Order};
use crate::service::News;
use crate::{Failure, Result, Service};
use doma_debian::{App, Sources};
use doma_downloads::{Deb, Debian, Downloads};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::Arc;

pub(crate) fn sources(preferences: Value) -> Result<Sources> {
    let sources: Sources = serde_json::from_value(preferences)?;
    sources
        .validate()
        .map_err(|why| Failure::refused(why.to_string()))?;
    Ok(sources)
}

fn settings(service: &Service) -> Result<Sources> {
    sources(service.loaded()?.setup.preferences("software"))
}

fn unchanged(service: &Service, wanted: &Sources) -> Result<()> {
    if &settings(service)? != wanted {
        return Err(Failure::new(
            "changed",
            "The Debian package sources changed. Search again in Software.",
        ));
    }
    Ok(())
}

/// A cancelled task can still be waiting for the network on its worker thread. The worker holds the lock until it ends.
async fn turn(service: &Service, job: &Handle) -> Result<tokio::sync::OwnedMutexGuard<()>> {
    job.unless_cancelled(async { Ok(Arc::clone(&service.debian).lock_owned().await) })
        .await
}

pub(crate) fn read(service: &Arc<Service>, query: String) -> Result<String> {
    if query.len() > 512 || query.chars().any(char::is_control) {
        return Err(Failure::refused(
            "Use a short name to look for a Debian package.",
        ));
    }
    let about = format!("debian:{query}");
    let order = Order::new("list", "Getting the list of Debian packages")
        .about(&about)
        .app(Some(about));
    let worker = Arc::clone(service);
    Ok(service.jobs.start(order, |job| async move {
        let service = worker;
        let guard = turn(&service, &job).await?;
        if service.is_metered().await {
            return Err(Failure::unavailable(
                "This network costs money, so the list of Debian packages waits for another one.",
            ));
        }
        let read = service.apart(move |service| {
            let _guard = guard;
            let wanted = settings(service)?;
            doma_debian::refresh(&service.places.home, &wanted, &query).map_err(|why| {
                Failure::unavailable(format!(
                    "Doma couldn't get the list of Debian packages. {why:#}"
                ))
            })?;
            Ok(Value::Null)
        });
        job.unless_cancelled(read).await
    }))
}

/// The local cache is enough to show a name to the owner. It never supplies the files to install.
fn selected(service: &Service, id: &str) -> Result<(Sources, App)> {
    let sources = settings(service)?;
    let app = doma_debian::apps(&service.places.home, &sources)
        .into_iter()
        .find(|app| app.id == id);
    let app = app.ok_or_else(|| {
        Failure::not_found(
            "This Debian package isn't in the selected sources. Search again in Software.",
        )
    })?;
    Ok((sources, app))
}

pub(crate) async fn install(service: &Arc<Service>, caller: &Caller, id: String) -> Result<String> {
    if !doma_downloads::debian_id(&id) {
        return Err(Failure::not_found(
            "This isn't the name of a Debian app in Software.",
        ));
    }
    let (wanted, app) = service.apart(move |service| selected(service, &id)).await?;
    let wants = format!(
        "install the Debian package {} from {}",
        app.package, app.source
    );
    caller.confirm(&service.places, &wants, Vec::new()).await?;
    let order = Order::new("apps", format!("Getting {} ready", app.title))
        .about(&app.id)
        .app(Some(app.id.clone()));
    let worker = Arc::clone(service);
    Ok(service.jobs.start(order, |job| async move {
        let service = worker;
        let guard = turn(&service, &job).await?;
        let (its, lookup, chosen) = (job.clone(), wanted.clone(), app.clone());
        let fetching = service.apart(move |service| {
            let _guard = guard;
            unchanged(service, &lookup)?;
            fetch(service, &its, &lookup, &chosen)
        });
        let (temporary, packages) = job.unless_cancelled(fetching).await?;
        unchanged(&service, &wanted)?;
        let downloads = Downloads::new(&service.places.home);
        get_part(
            &service,
            &job,
            "usual-linux",
            &downloads.system(),
            &USUAL_LINUX,
        )
        .await?;
        let unpack = service.apart(move |service| {
            let _temporary = temporary;
            job.check()?;
            unchanged(service, &wanted)?;
            let program = doma_beside::program().map_err(Failure::io("/proc/self/exe"))?;
            let runtime = std::env::var_os("XDG_RUNTIME_DIR")
                .map(PathBuf::from)
                .filter(|path| path.is_absolute())
                .unwrap_or_else(|| {
                    format!("/run/user/{}", rustix::process::getuid().as_raw()).into()
                });
            let install = Debian {
                id: &app.id,
                source: &app.source,
                packages: &packages,
                runtime: &runtime,
            };
            job.say(format!("Unpacking {}", app.title), None);
            let stopped = || job.stop.is_set() || unchanged(service, &wanted).is_err();
            let added = downloads.install_debian(install, &program, &mut |_| {}, &stopped);
            if let Err(error) = added {
                unchanged(service, &wanted)?;
                return Err(downloads::why(&app.title, "installed", error));
            }
            service.tell(News::Status);
            Ok(json!({ "id": app.id }))
        });
        unpack.await
    }))
}

/// The temporary folder stays next to the cache so even large apps fit without relying on a memory-backed /tmp.
fn fetch(
    service: &Service,
    job: &Handle,
    wanted: &Sources,
    app: &App,
) -> Result<(tempfile::TempDir, Vec<Deb>)> {
    let home = &service.places.home;
    let cache = home.join(".cache/doma");
    std::fs::create_dir_all(&cache).map_err(Failure::io(&cache))?;
    let temporary = tempfile::Builder::new()
        .prefix(".debian-")
        .tempdir_in(&cache)
        .map_err(Failure::io(&cache))?;
    let text = format!("Downloading {} and the packages it needs", app.title);
    job.say(&*text, None);
    let tell = |done: u64, total: u64| {
        let percent = done
            .saturating_mul(100)
            .checked_div(total)
            .map(|n| n.min(100) as u8);
        job.say(&*text, percent);
    };
    let got = doma_debian::fetch(home, wanted, &app.id, temporary.path(), tell, || {
        job.stop.is_set()
    });
    job.check()?;
    let got = got
        .map_err(|why| Failure::unavailable(format!("Doma couldn't get {}. {why:#}", app.title)))?;
    if got
        .first()
        .is_none_or(|root| root.package != app.package || root.version != app.version)
    {
        return Err(Failure::new(
            "changed",
            "The package changed while Software was open. Search again.",
        ));
    }
    let packages = got
        .into_iter()
        .map(|deb| Deb {
            file: deb.file,
            sha256: deb.sha256,
            package: deb.package,
            version: deb.version,
        })
        .collect();
    Ok((temporary, packages))
}
