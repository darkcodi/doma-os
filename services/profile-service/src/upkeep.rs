//! What follows a change of the profile without anybody waiting for it: the copy of the wallpaper for the greeter, and
//! clearing away what is older than the owner wants to keep.

use crate::builds;
use crate::error::{Failure, Result};
use crate::places::write_whole;
use crate::service::{Loaded, Now, Service};
use doma_bus::ActivationProxy;
use doma_profile::Fit;
use image::{DynamicImage, GenericImageView, ImageDecoder, ImageReader};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

/// No display that Doma runs on needs a wallpaper with more.
const WIDEST: u32 = 5120;
const HIGHEST: u32 = 2880;

/// Memory for one picture. A display's worth of pixels takes 60 MB.
const MOST_MEMORY: u64 = 512 * 1024 * 1024;

/// Snapshots that nobody has used for this long go away, unless a system on the disk was made from them.
const UNUSED: Duration = Duration::from_secs(14 * 24 * 60 * 60);

/// `greeter.json`: what the greeter and the lock screen show before anybody has signed in.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
struct Greeter {
    version: u32,
    users: Vec<User>,
    /// The name of a file next to this one.
    wallpaper: Option<String>,
    fit: Fit,
    keyboard: String,
    language: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
struct User {
    name: String,
    full_name: Option<String>,
}

/// Never ends.
pub async fn follow(service: Arc<Service>) {
    let mut days = None;
    loop {
        if let Now::Good(loaded) = service.now() {
            if let Err(failure) = tell_greeter(&service, &loaded).await {
                tracing::warn!("The greeter goes on showing the wallpaper from before: {failure}");
            }
            let wanted = Some(loaded.setup.storage.versions_days);
            if days != wanted {
                days = wanted;
                if let Err(failure) = tidy(&service).await {
                    tracing::warn!("Old versions are still on the disk: {failure}");
                }
            }
        }
        service.settings_changed.notified().await;
    }
}

// For the greeter.

async fn tell_greeter(service: &Arc<Service>, loaded: &Arc<Loaded>) -> Result<()> {
    let folder = service.places.greeter.clone();
    let wallpaper = loaded.setup.appearance.wallpaper.clone();
    let picture = match &wallpaper {
        Some(wallpaper) => {
            let from = service.places.profile.join(&wallpaper.file);
            let hashed = from.clone();
            let hash = service
                .apart(move |_| {
                    let bytes = std::fs::read(&hashed).map_err(Failure::io(&hashed))?;
                    Ok(hex::encode(&Sha256::digest(&bytes)[..8]))
                })
                .await?;
            // Another picture has another name, so nobody ever sees one half of each.
            Some((from, format!("wallpaper-{hash}.png")))
        }
        None => None,
    };
    let account = loaded.setup.account.clone();
    let name = account.as_ref().map(|account| account.name.clone());
    let name = name
        .or_else(|| std::env::var("USER").ok())
        .unwrap_or_default();
    let wanted = Greeter {
        version: 1,
        users: vec![User {
            name,
            full_name: account.and_then(|account| account.full_name),
        }],
        wallpaper: picture.as_ref().map(|(_, name)| name.clone()),
        fit: wallpaper.map(|wallpaper| wallpaper.fit).unwrap_or_default(),
        keyboard: loaded.setup.system.keyboard.clone(),
        language: loaded.setup.system.language.clone(),
    };
    let (there, place) = (folder.clone(), folder.join("greeter.json"));
    let ready = service
        .apart(move |_| {
            // Without Doma's own NixOS underneath, there is no greeter that would want to know.
            if std::fs::create_dir_all(&there).is_err() {
                return Ok(None);
            }
            let known = std::fs::read(there.join("greeter.json")).ok();
            Ok(Some(known.and_then(|text| {
                serde_json::from_slice::<Greeter>(&text).ok()
            })))
        })
        .await?;
    let Some(known) = ready else {
        return Ok(());
    };
    let complete = picture
        .as_ref()
        .is_none_or(|(_, name)| folder.join(name).exists());
    if known.as_ref() == Some(&wanted) && complete {
        return Ok(());
    }
    if let Some((from, name)) = &picture
        && !complete
    {
        shrink_apart(from, &folder.join(name)).await?;
    }
    service
        .apart(move |_| {
            write_for_all(&place, &serde_json::to_vec_pretty(&wanted)?)?;
            let keep = wanted.wallpaper;
            for entry in std::fs::read_dir(&folder).into_iter().flatten().flatten() {
                let name = entry.file_name().into_string().unwrap_or_default();
                if name.starts_with("wallpaper") && Some(&name) != keep.as_ref() {
                    let _ = std::fs::remove_file(entry.path());
                }
            }
            Ok(())
        })
        .await
}

/// The greeter runs as a user of its own, so it has to be able to read this.
fn write_for_all(path: &Path, bytes: &[u8]) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    write_whole(path, bytes)?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o644))
        .map_err(Failure::io(path))
}

/// Decodes a picture in a process of its own. That one gives back all its memory, and takes nothing along if a strange
/// file breaks it.
async fn shrink_apart(from: &Path, to: &Path) -> Result<()> {
    let program = std::env::current_exe().map_err(Failure::io("/proc/self/exe"))?;
    let output = tokio::process::Command::new(program)
        .arg("shrink-picture")
        .args([from, to])
        .env_clear()
        .kill_on_drop(true)
        .output()
        .await
        .map_err(Failure::io(from))?;
    match output.status.success() {
        true => Ok(()),
        false => Err(Failure::failed(
            String::from_utf8_lossy(&output.stderr).trim().to_owned(),
        )),
    }
}

/// Writes a picture as PNG, no larger than any display needs it.
pub fn shrink(from: &Path, to: &Path) -> Result<()> {
    let cant = |error: &dyn std::fmt::Display| {
        Failure::failed(format!("{} can't be shown: {error}", from.display()))
    };
    let mut reader = ImageReader::open(from)
        .and_then(ImageReader::with_guessed_format)
        .map_err(|error| cant(&error))?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(MOST_MEMORY);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().map_err(|error| cant(&error))?;
    // Phones store how they were held, and not a turned picture.
    let turned = decoder.orientation().map_err(|error| cant(&error))?;
    let mut picture = DynamicImage::from_decoder(decoder).map_err(|error| cant(&error))?;
    picture.apply_orientation(turned);
    let (width, height) = picture.dimensions();
    let picture = match width > WIDEST && height > HIGHEST {
        // Still large enough to cover the largest display.
        true => picture.resize_to_fill(WIDEST, HIGHEST, image::imageops::FilterType::Triangle),
        false => picture,
    };
    let mut bytes = std::io::Cursor::new(Vec::new());
    DynamicImage::from(picture.into_rgb8())
        .write_to(&mut bytes, image::ImageFormat::Png)
        .map_err(|error| cant(&error))?;
    write_for_all(to, bytes.get_ref())
}

// Clearing away.

/// Removes versions of the system that are older than the owner wants to keep, and what they were made from.
pub async fn tidy(service: &Arc<Service>) -> Result<()> {
    let days = service.loaded()?.setup.storage.versions_days;
    if let Some(bus) = service.helper(doma_bus::ACTIVATION).await? {
        let helper = ActivationProxy::new(&bus).await?;
        let removed = helper.tidy(days).await?;
        if removed > 0 {
            tracing::info!("{removed} old versions of the system are gone.");
        }
    }
    service
        .apart(|service| {
            let places = &service.places;
            let keep: Vec<String> = builds::systems(places)
                .into_values()
                .filter(|ready| ready.system.exists())
                .map(|ready| ready.snapshot)
                .collect();
            doma_snapshot::collect_garbage(&places.snapshots(), &keep, UNUSED)?;
            // What a visit left behind that was interrupted.
            let visits: PathBuf = places.state.join("visits");
            for left in std::fs::read_dir(&visits).into_iter().flatten().flatten() {
                let old = left.metadata().and_then(|about| about.modified());
                let old = old.ok().and_then(|time| time.elapsed().ok());
                if old.is_some_and(|age| age > UNUSED) {
                    let _ = std::fs::remove_dir_all(left.path());
                }
            }
            Ok(())
        })
        .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_large_picture_gets_smaller_and_a_broken_one_is_refused() {
        let folder = tempfile::tempdir().unwrap();
        let (from, to) = (folder.path().join("a.png"), folder.path().join("b.png"));
        let large = image::RgbImage::from_pixel(6000, 3000, image::Rgb([200, 100, 50]));
        large.save(&from).unwrap();
        shrink(&from, &to).unwrap();
        let small = image::open(&to).unwrap();
        assert_eq!(small.dimensions(), (WIDEST, HIGHEST));
        assert_eq!(small.to_rgb8().get_pixel(7, 7).0, [200, 100, 50]);
        std::fs::write(&from, "no picture").unwrap();
        assert!(
            shrink(&from, &to)
                .unwrap_err()
                .text
                .contains("can't be shown")
        );
    }
}
