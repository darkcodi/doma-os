//! **Try**: somebody else's desktop in a virtual machine next to your own (docs/ARCHITECTURE.md, "Trying another
//! desktop"). The machine itself is the work of `doma-preview`.
//!
//! A preview is known by the ID of its job. The job runs for as long as the machine does. The files that were made
//! inside stay until [`end`], also when the machine crashed.

use super::calls::with_own;
use super::{copies, nix, open, save_as};
use crate::jobs::{Handle, Order};
use crate::places::Places;
use crate::service::Service;
use crate::{Failure, Result};
use doma_activation_helper::nix::Progress;
use doma_bus::types::{PreviewRunning, SharedFile};
use doma_preview::{End, Ended, Kept, News, Options, Preview, Programs, Request, System, Yours};
use doma_snapshot::{Build, Snapshot};
use serde_json::json;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use tokio::sync::{oneshot, watch};

/// What a Doma build offers for a preview: a whole system that starts in a machine without hardware settings.
const SYSTEM: &str = "nixosConfigurations.preview.config.system.build.toplevel";
/// How long the machine may take to go away once it was told to. It turns itself off long before that.
const PATIENCE: Duration = Duration::from_secs(60);

/// The previews of this session, by the ID of their job.
#[derive(Default)]
pub struct Previews(Mutex<HashMap<String, Arc<One>>>);

struct One {
    /// The snapshot that is being tried.
    snapshot: String,
    kept: Kept,
    /// `None` once the machine is off.
    machine: Mutex<Option<Preview>>,
    /// True once the machine is off and its job has seen what was made inside.
    over: watch::Sender<bool>,
}

fn hold<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl From<doma_preview::Error> for Failure {
    fn from(error: doma_preview::Error) -> Failure {
        Failure::new(error.code(), error.to_string())
    }
}

impl Previews {
    fn get(&self, job: &str) -> Result<Arc<One>> {
        let list = hold(&self.0);
        let one = list.get(job).cloned();
        one.ok_or_else(|| Failure::not_found("This preview has ended, and its files are gone."))
    }
}

/// Where previews are on this computer. Sockets need a folder of the session's own.
fn preview_places(places: &Places) -> Result<doma_preview::Places> {
    let runtime = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from);
    let runtime = runtime.filter(|runtime| runtime.is_absolute());
    let runtime = runtime.ok_or_else(|| {
        Failure::unavailable("A preview needs a session, and there is no XDG_RUNTIME_DIR.")
    })?;
    Ok(doma_preview::Places::new(&places.state, &runtime))
}

/// Boots an opened profile. Returns the ID of the job, whose result is a [`PreviewRunning`] while the desktop runs.
pub async fn start(service: &Arc<Service>, snapshot: &str) -> Result<String> {
    let id = snapshot.to_owned();
    let snapshot = with_own(service, move |_, here| open::reviewed(here.places, &id)).await?;
    let title = snapshot.setup.name.clone();
    let order = Order::new("try", format!("Getting {title} ready")).about(snapshot.reference());
    let service = Arc::clone(service);
    Ok(Arc::clone(&service.jobs).start(order, |handle| async move {
        let programs = programs(&service, &handle).await?;
        let system = make_system(&service, &snapshot, &programs, &handle).await?;
        run(&service, snapshot, title, system, programs, &handle).await
    }))
}

/// What the machine is made of. QEMU takes a lot of space, so it comes with the first preview. The running system says which
/// one it is, and never the setup that is tried, because QEMU is what stands between the two.
async fn programs(service: &Arc<Service>, handle: &Handle) -> Result<Programs> {
    let places = &service.places;
    let nix = nix::nix(places)?;
    let mut programs = Programs {
        nix: nix.places.nix.join("nix"),
        ..Programs::default()
    };
    let recorded = places.system.join("doma/qemu");
    // Without one, it is on this computer already, such as where Doma is developed.
    if let Ok(recorded) = std::fs::read_to_string(&recorded) {
        let kept = kept(places)?.join("qemu");
        let progress = handle.clone();
        let fetch = async {
            let say = |now: Progress| progress.say(now.text, now.percent);
            let fetched = nix.fetch(Path::new(recorded.trim()), Some(&kept), say);
            fetched.await.map_err(|why| {
                Failure::failed(format!(
                    "The first preview needs a network, because QEMU has to be downloaded for it.\n\n{why}"
                ))
            })
        };
        let folder = handle.unless_cancelled(fetch).await?;
        programs.qemu = folder.join("bin").join(programs.qemu);
    }
    Ok(programs)
}

/// Links to what Nix has to keep for previews.
fn kept(places: &Places) -> Result<PathBuf> {
    let kept = places.state.join("previews");
    std::fs::create_dir_all(&kept).map_err(Failure::io(&kept))?;
    Ok(kept)
}

/// Builds or downloads the whole other system.
async fn make_system(
    service: &Arc<Service>,
    snapshot: &Snapshot,
    programs: &Programs,
    handle: &Handle,
) -> Result<System> {
    let places = &service.places;
    let nix = nix::nix(places)?;
    let plan = nix::work_out(places, &nix, snapshot, None, SYSTEM, handle).await?;
    // **Use on This Machine** finds everything in place, so the last one that was tried stays on the disk.
    let built = nix::build(&nix, &plan, Some(&kept(places)?.join("system")), handle).await?;
    let programs = programs.clone();
    service
        .apart(move |_| Ok(System::of(&programs, &built)?))
        .await
}

async fn run(
    service: &Arc<Service>,
    snapshot: Snapshot,
    title: String,
    system: System,
    programs: Programs,
    handle: &Handle,
) -> Result<serde_json::Value> {
    handle.check()?;
    handle.say("Starting the other desktop", None);
    let (tell, ended) = oneshot::channel::<Ended>();
    let progress = handle.clone();
    let id = snapshot.reference();
    let machine = with_own(service, move |service, here| {
        let places = preview_places(&service.places)?;
        // Those in which nothing was made go away here. The others wait for their owner.
        if let Err(error) = doma_preview::leftovers(&places) {
            tracing::warn!("Earlier previews can't be tidied up: {error}");
        }
        copies::tidy(&service.places);
        let own = [here.places.profile.clone(), here.places.state.clone()];
        let yours = Yours::look(&here.places.home, &here.setup.files, &own)?;
        // Whoever opened the profile has seen this list: it is `Opened::gone`.
        let seen = yours.gone.iter().map(|gone| gone.path.clone()).collect();
        let mut tell = Some(tell);
        let request = Request {
            snapshot: snapshot.reference(),
            title,
            system,
            home: &here.places.home,
            yours,
            seen,
            author: Some(&snapshot),
            options: Options::default(),
        };
        let machine = Preview::start(&places, &programs, request, move |news| {
            match news {
                News::NetworkLost => progress.say("The preview has no network any more", None),
                News::Ended(ended) => {
                    if let Some(tell) = tell.take() {
                        // Whoever waited may be gone, together with the whole service.
                        let _ = tell.send(ended);
                    }
                }
            }
        })?;
        Ok(machine)
    })
    .await?;

    let running = PreviewRunning {
        display: machine.display().map(|socket| socket.display().to_string()),
    };
    let one = Arc::new(One {
        snapshot: id,
        kept: machine.kept().clone(),
        machine: Mutex::new(Some(machine)),
        over: watch::Sender::new(false),
    });
    hold(&service.others.previews.0).insert(handle.id.clone(), Arc::clone(&one));
    handle.so_far(serde_json::to_value(running)?);
    handle.say("The other desktop is running", None);

    let closing = Arc::clone(&one);
    handle.stop.then(move || {
        if let Some(machine) = &*hold(&closing.machine) {
            machine.begin_closing();
        }
    });
    let ended = ended.await;
    let last = Arc::clone(&one);
    let files = service
        .apart(move |_| {
            // Its thread has said its last word, so this waits for nothing.
            if let Some(machine) = hold(&last.machine).take() {
                machine.wait();
            }
            made(&last.kept)
        })
        .await;
    one.over.send_replace(true);
    let files = files?;
    handle.check()?;
    match ended.map(|ended| ended.how) {
        Ok(End::Closed | End::TurnedOff) => Ok(json!({"new-files": files})),
        Ok(End::Crashed(why)) => Err(Failure::failed(why)),
        Err(_) => Err(Failure::failed("The preview ended without a word.")),
    }
}

/// What the owner may want to take along. Settings and caches of apps aren't among them.
fn made(kept: &Kept) -> Result<Vec<SharedFile>> {
    let made = kept.made_or_changed()?;
    let made = made.into_iter().filter(|file| !file.by_apps);
    Ok(made
        .map(|file| SharedFile {
            path: file.path,
            size: file.size,
        })
        .collect())
}

/// The files that were made or changed inside so far.
pub async fn files(service: &Arc<Service>, job: &str) -> Result<Vec<SharedFile>> {
    let one = service.others.previews.get(job)?;
    service.apart(move |_| made(&one.kept)).await
}

/// Copies files into the owner's home folder, never in place of one that is there. Returns the names they got.
pub async fn take(service: &Arc<Service>, job: &str, paths: Vec<String>) -> Result<Vec<String>> {
    let one = service.others.previews.get(job)?;
    let work = move |service: &Arc<Service>| {
        let taken = one.kept.take(&service.places.home, &paths)?;
        Ok(taken.into_iter().map(|taken| taken.is_now).collect())
    };
    service.apart(work).await
}

/// Freezes the other desktop's profile with everything that was changed inside. Returns the name of the snapshot.
pub async fn setup(service: &Arc<Service>, job: &str) -> Result<String> {
    let one = service.others.previews.get(job)?;
    with_own(service, move |service, here| {
        let tried = open::reviewed(here.places, &one.snapshot)?;
        let folder = one.kept.profile().ok_or_else(|| {
            Failure::not_found("The preview has no profile any more, so there is nothing to save.")
        })?;
        let build = service.others.opener.build_folder(&tried.reference());
        let snapshot = copies::make(here, &tried, build.as_deref(), |copy| {
            save_as::copy_folder(&folder, copy)
        })?;
        if let (Some(build), Build::Folder) = (build, snapshot.manifest()?.build) {
            let opener = &service.others.opener;
            opener.remember_build(&snapshot.reference(), &build);
        }
        Ok(snapshot.reference())
    })
    .await
}

/// Ends a preview and throws away what wasn't taken.
pub async fn end(service: &Arc<Service>, job: &str) -> Result<()> {
    let one = service.others.previews.get(job)?;
    let mut over = one.over.subscribe();
    if let Some(machine) = &*hold(&one.machine) {
        machine.begin_closing();
    }
    let over = tokio::time::timeout(PATIENCE, over.wait_for(|over| *over));
    if over.await.is_err() {
        return Err(Failure::new(
            "timeout",
            "The preview doesn't end. Its files are still there. Try it again in a moment.",
        ));
    }
    let kept = one.kept.clone();
    service.apart(move |_| Ok(kept.discard()?)).await?;
    hold(&service.others.previews.0).remove(job);
    Ok(())
}
