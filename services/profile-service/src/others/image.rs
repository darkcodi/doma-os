//! **Export to ISO** (docs/INSTALLER.md, "Making an image"). Nix builds the live system and the one to install.
//! `doma-installer` then adds the reviewed export, so that nothing of the owner's gets into the Nix store.

use super::calls::with_own;
use super::share::Reviewed;
use super::{nix, short};
use crate::jobs::Handle;
use crate::places::Places;
use crate::service::Service;
use crate::{Failure, Result, sets};
use doma_bus::types::ImageFacts;
use doma_installer::image::{Contents, finish};
use doma_installer::{Job, Kind, Report};
use doma_snapshot::Snapshot;
use doma_snapshot::share::Review;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, BufReader};

/// What a Doma build offers for the two kinds of image.
const OFFLINE: &str = "nixosConfigurations.installer.config.system.build.domaImage";
const LIGHTWEIGHT: &str = "nixosConfigurations.installer-lightweight.config.system.build.domaImage";

impl From<doma_installer::Error> for Failure {
    fn from(error: doma_installer::Error) -> Failure {
        if error.is_cancelled() {
            return Failure::cancelled();
        }
        if !error.details.is_empty() {
            tracing::warn!("{} {}", error.message, error.details);
        }
        let text = format!("{} {}", error.message, error.fix);
        match error.kind {
            Kind::Refused => Failure::refused(text.trim()),
            _ => Failure::failed(text.trim()),
        }
    }
}

/// What is known before anything is built. Working it out exactly takes as long as evaluating three systems, so this goes by
/// the image that was made before, and else by the system that is running.
pub fn facts(places: &Places, review: &Review, lightweight: bool) -> ImageFacts {
    let along = review.size() + review.other_files.iter().map(|file| file.size).sum::<u64>();
    let before = kept(places, lightweight);
    let image = std::fs::metadata(before.join("doma.iso")).map(|image| image.len());
    let known = image.is_ok();
    let size = image.unwrap_or(match lightweight {
        true => LIGHTWEIGHT_SIZE,
        false => like_this_system(places).unwrap_or(OFFLINE_SIZE),
    });
    ImageFacts {
        size: size + along,
        download: if known { 0 } else { FIRST_DOWNLOAD },
        platform: format!("{}-linux", std::env::consts::ARCH),
    }
}

/// Measured with a small desktop.
const OFFLINE_SIZE: u64 = 3_000_000_000;
const LIGHTWEIGHT_SIZE: u64 = 1_500_000_000;
/// The live system and the tools for the last parts, beside the system to install.
const LIVE_SIZE: u64 = 500_000_000;
/// The same before it is packed.
const FIRST_DOWNLOAD: u64 = 1_500_000_000;

/// What an offline image of the running system and its apps would have. Packed, they take about two fifths of their size.
fn like_this_system(places: &Places) -> Option<u64> {
    let nix = nix::nix(places).ok()?.places.nix.join("nix");
    let said = std::process::Command::new(nix)
        .args(["--extra-experimental-features", "nix-command"])
        // Each path once, whatever needs it.
        .args(["path-info", "--recursive", "--size"])
        .arg(&places.system)
        .args(sets::present(places).map(|set| set.path))
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    let said = String::from_utf8(said.stdout).ok()?;
    let sizes = said
        .lines()
        .filter_map(|line| line.split_whitespace().last()?.parse::<u64>().ok());
    let size: u64 = sizes.sum();
    (size > 0).then_some(size / 5 * 2 + LIVE_SIZE)
}

/// Where the last image from Nix stays, so that the next one is there sooner.
fn kept(places: &Places, lightweight: bool) -> PathBuf {
    let name = match lightweight {
        true => "lightweight",
        false => "offline",
    };
    places.state.join("images").join(name)
}

/// Builds the image that was reviewed. Returns the result of the job.
pub async fn make(
    service: &Arc<Service>,
    reviewed: &Arc<Reviewed>,
    handle: &Handle,
) -> Result<Value> {
    let places = &service.places;
    let name = reviewed.snapshot()?.to_owned();
    // Said now, and not after an hour.
    let to = match reviewed.drive() {
        Some(_) => None,
        None => Some(reviewed.target(places, "image")?),
    };
    if let Some(to) = &to {
        if to.exists() {
            return Err(Failure::refused(format!(
                "{} is there already. Choose another name.",
                to.display()
            )));
        }
        if !to.parent().is_some_and(Path::is_dir) {
            return Err(Failure::refused(format!(
                "There is no folder for {}.",
                to.display()
            )));
        }
    }
    let snapshot = with_own(service, move |_, here| {
        Ok(Snapshot::open(&here.places.snapshots(), &name)?)
    })
    .await?;
    let lightweight = reviewed.lightweight();
    let what = if lightweight { LIGHTWEIGHT } else { OFFLINE };
    let nix = nix::nix(places)?;
    let plan = nix::work_out(places, &nix, &snapshot, None, what, handle).await?;
    let link = kept(places, lightweight);
    let above = link.parent().unwrap_or(&places.state);
    std::fs::create_dir_all(above).map_err(Failure::io(above))?;
    let built = nix::build(&nix, &plan, Some(&link), handle).await?;

    // Beside the place it goes to, because it can be larger than the memory, and moving it is free there.
    let folder = to
        .as_deref()
        .and_then(Path::parent)
        .unwrap_or(&places.state);
    let work = tempfile::Builder::new()
        .prefix(".doma-image-")
        .tempdir_in(folder)
        .map_err(Failure::io(folder))?;
    let image = to
        .clone()
        .unwrap_or_else(|| work.path().join("written.iso"));
    let (progress, review) = (handle.clone(), Arc::clone(reviewed));
    let job = Job::new(move |report| {
        if let Report::Progress(now) = report {
            progress.say(now.text, now.percent);
        }
    });
    let stop = job.clone();
    handle.stop.then(move || stop.stop());
    let (into, inside) = (image.clone(), work.path().to_owned());
    let digest = service
        .apart(move |_| {
            let bundle = inside.join("export.doma");
            review
                .review()
                .to_bundle(&bundle, &mut |_| !job.is_stopped())?;
            let folder = inside.join("image");
            std::fs::create_dir(&folder).map_err(Failure::io(&folder))?;
            let contents = Contents {
                built: &built,
                snapshot: (&snapshot.id, &snapshot.folder),
                bundle: &bundle,
            };
            Ok(finish(&contents, &into, &folder, &job)?)
        })
        .await?;
    let digest: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
    if let Some(drive) = reviewed.drive() {
        write_to(places, drive, &image, &digest, handle).await?;
        return Ok(json!({"drive": drive, "sha256": digest}));
    }
    // As `sha256sum --check` reads it.
    let name = image.file_name().unwrap_or_default().to_string_lossy();
    let mut beside = image.clone().into_os_string();
    beside.push(".sha256");
    let beside = PathBuf::from(beside);
    std::fs::write(&beside, format!("{digest}  {name}\n")).map_err(Failure::io(&beside))?;
    tracing::info!("Image {} is at {}", short(&digest), image.display());
    Ok(json!({"path": image, "sha256": digest}))
}

/// Has the installer write the image to the drive, because only root can.
async fn write_to(
    places: &Places,
    drive: &str,
    image: &Path,
    digest: &str,
    handle: &Handle,
) -> Result<()> {
    let cannot =
        |error: std::io::Error| Failure::failed(format!("The drive can't be written to: {error}."));
    let mut child = tokio::process::Command::new("sudo")
        .args(["-n", "--"])
        .arg(places.programs.join("doma-installer"))
        .args(["--write-image", drive])
        .arg(image)
        .arg(digest)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .map_err(cannot)?;
    // Closing it tells the program to stop. It runs as root, so nothing else reaches it.
    let mut input = child.stdin.take();
    let output = child.stdout.take();
    let mut lines = output.map(|output| BufReader::new(output).lines());
    let mut failed = None;
    while let Some(lines) = &mut lines {
        let line = tokio::select! {
            line = lines.next_line() => line.map_err(cannot)?,
            () = handle.stop.set(), if input.is_some() => {
                input = None;
                continue;
            }
        };
        let Some(line) = line else { break };
        let said: Value = serde_json::from_str(&line).unwrap_or_default();
        let text = said["text"].as_str().unwrap_or_default().to_owned();
        match said["failed"].as_bool() {
            Some(true) => failed = Some(text),
            _ => handle.say(text, said["percent"].as_u64().map(|percent| percent as u8)),
        }
    }
    let ended = child.wait().await.map_err(cannot)?;
    handle.check()?;
    match failed {
        Some(why) => Err(Failure::failed(why)),
        None if ended.success() => Ok(()),
        None => Err(Failure::failed(
            "The drive can't be written to, because Doma isn't allowed to.",
        )),
    }
}
