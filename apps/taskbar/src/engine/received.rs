//! Files that other devices send over Tailscale. The taskbar is the only program that takes them, because it always runs.
//!
//! They go to `~/Downloads`, and a balloon says so. Tailscale doesn't tell who has sent a file, so the balloon can't either.

use doma_platform::tailscale::{Status, Tailscale};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::time::Instant;
use zbus::{Connection, Variant};

/// As long as a balloon shows. Files that come within this time after another one share it.
const TOGETHER: Duration = Duration::from_secs(7);
/// So many names have room in a balloon.
const NAMES: usize = 3;

/// Takes every file for as long as the taskbar runs. `downloads` is made if it isn't there, but not before Tailscale is used.
pub async fn follow(bus: Connection, tailscale: Arc<dyn Tailscale>, downloads: PathBuf) {
    let mut state = tailscale.state();
    if state
        .wait_for(|now| now.status == Status::On)
        .await
        .is_err()
    {
        return;
    }
    let mut files: Vec<PathBuf> = Vec::new();
    let mut last: Option<(u32, Instant)> = None;
    let mut trouble = String::new();
    loop {
        // If that doesn't work, the first file says why.
        let _ = tokio::fs::create_dir_all(&downloads).await;
        let (title, text, shows) = match tailscale.receive(&downloads).await {
            Ok(file) => {
                trouble.clear();
                if last.is_none_or(|(_, when)| when.elapsed() > TOGETHER) {
                    (files, last) = (Vec::new(), None);
                }
                files.push(file);
                let (title, text) = words(&files, &downloads);
                (title, text, files.last())
            }
            Err(e) => {
                let why = e.to_string();
                // Nobody has to read the same again.
                if why == trouble {
                    continue;
                }
                trouble.clone_from(&why);
                (files, last) = (Vec::new(), None);
                ("A file wasn't received".into(), why, None)
            }
        };
        let replaces = last.map_or(0, |(id, _)| id);
        match balloon(&bus, replaces, &title, &text, shows.map(PathBuf::as_path)).await {
            Ok(id) if shows.is_some() => last = Some((id, Instant::now())),
            Ok(_) => {}
            Err(e) => tracing::warn!("nobody was told that {title}: {e}"),
        }
    }
}

fn name(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

/// The title and the text for files that have arrived.
fn words(files: &[PathBuf], downloads: &Path) -> (String, String) {
    let place = name(downloads);
    if let [file] = files {
        let text = format!("It came over Tailscale and is in {place}. Click here to see it.");
        return (format!("{} has arrived", name(file)), text);
    }
    let names: Vec<String> = files.iter().map(|file| name(file)).collect();
    let names = match names.as_slice() {
        [most @ .., last] if names.len() <= NAMES => format!("{} and {last}", most.join(", ")),
        all => format!("{} and {} more", all[..NAMES].join(", "), all.len() - NAMES),
    };
    let text = format!("{names} came over Tailscale and are in {place}. Click here to see them.");
    (format!("{} files have arrived", files.len()), text)
}

/// Shows a balloon in the place of `replaces`, and returns its number. A click shows the file in Explorer.
async fn balloon(
    bus: &Connection,
    replaces: u32,
    title: &str,
    text: &str,
    shows: Option<&Path>,
) -> zbus::Result<u32> {
    let nothing: &[&str] = &[];
    // The names come from others, and `<` in them isn't a tag.
    let text = text.replace('&', "&amp;").replace('<', "&lt;");
    let mut hints: HashMap<&str, Variant<'_>> = HashMap::new();
    let icon = match shows {
        Some(file) => {
            let address = format!("doma:explorer/show/{}", file.display());
            hints.insert("x-doma-address", address.into());
            "downloads"
        }
        None => "warn",
    };
    let body = ("Doma", replaces, icon, title, text, nothing, hints, -1i32);
    let reply = bus
        .call_method(
            Some("org.freedesktop.Notifications"),
            "/org/freedesktop/Notifications",
            Some("org.freedesktop.Notifications"),
            "Notify",
            &body,
        )
        .await?;
    reply.body().deserialize()
}
