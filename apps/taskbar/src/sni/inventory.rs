//! Control Panel asks once, when opening Tray Icons. Only the taskbar has to
//! follow an app's icon, and an app that never answers cannot hold up the list.

use super::{Icon, Item, Shown};
use crate::model::apps;
use crate::model::tray::Picture;
use tokio::sync::{mpsc, oneshot};

/// When two icons give the same ID, keep their choices separate. Keep the key
/// for the lifetime of the icon, even if the first one goes away.
pub(super) fn keep_key(item: &mut Item, shown: &[Shown], at: usize) {
    if let Some(previous) = &shown[at].item {
        item.preference.clone_from(&previous.preference);
        return;
    }
    let base = &item.preference;
    let taken = |key: &str| {
        shown
            .iter()
            .filter_map(|s| s.item.as_ref())
            .any(|other| other.preference == key)
    };
    if taken(base) {
        for n in 2.. {
            let next = format!("{base} ({n})");
            if !taken(&next) {
                item.preference = next;
                break;
            }
        }
    }
}

type Entry = (String, String, Picture);
type Request = oneshot::Sender<Vec<Entry>>;

pub(super) struct Inventory(mpsc::Sender<Request>);

pub(super) fn channel() -> (Inventory, mpsc::Receiver<Request>) {
    let (send, receive) = mpsc::channel(1);
    (Inventory(send), receive)
}

pub(super) fn collect(shown: &[Shown]) -> Vec<Entry> {
    let mut names = std::collections::BTreeMap::new();
    shown
        .iter()
        .filter_map(|s| s.item.as_ref())
        .map(|item| {
            let count = names.entry(&item.name).or_insert(0);
            *count += 1;
            let name = if *count == 1 {
                item.name.clone()
            } else {
                format!("{} ({count})", item.name)
            };
            (item.preference.clone(), name, item.picture.clone())
        })
        .collect()
}

#[zbus::interface(name = "os.doma.TrayIcons1")]
impl Inventory {
    async fn icons(&self) -> Vec<Icon> {
        let (send, receive) = oneshot::channel();
        if self.0.send(send).await.is_err() {
            return Vec::new();
        }
        let rows = receive.await.unwrap_or_default();
        tokio::task::spawn_blocking(move || rows.into_iter().map(icon).collect())
            .await
            .unwrap_or_default()
    }
}

fn icon((key, name, picture): Entry) -> Icon {
    match picture {
        Picture::Pixels(pixels) => (key, name, pixels.width, pixels.height, pixels.rgba.clone()),
        Picture::Icon(apps::Icon::File(path)) => {
            let Some(p) = crate::pictures::read(&path) else {
                return (key, name, 0, 0, vec![]);
            };
            // The look stores pixels multiplied by alpha. Send straight RGBA,
            // just as for icons supplied directly by an app.
            let rgba = p
                .pixels
                .iter()
                .flat_map(|&[r, g, b, a]| {
                    let color =
                        |c| (u16::from(c) * 255).checked_div(u16::from(a)).unwrap_or(0) as u8;
                    [color(r), color(g), color(b), a]
                })
                .collect();
            (key, name, p.width, p.height, rgba)
        }
        Picture::Icon(_) => (key, name, 0, 0, vec![]),
    }
}
