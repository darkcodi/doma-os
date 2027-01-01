//! Tray icons of third-party apps, through
//! [StatusNotifierItem](https://www.freedesktop.org/wiki/Specifications/StatusNotifierItem/) as KDE's and Ayatana's libraries
//! speak it.
//!
//! The taskbar owns the name with which apps announce their icons. Each icon then has a task of its own, so that an app that
//! doesn't answer holds up nothing else. Between two signals, nothing here wakes up.

mod inventory;
mod item;
mod menu;
mod picture;
mod watcher;

use crate::installed::Places;
use crate::model::ItemUse;
use crate::model::tray::Item;
use futures_util::stream::FuturesUnordered;
use item::{Address, Asked, Fate};
use std::sync::Arc;
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;
use watcher::{Addresses, Registered, Watcher};
use zbus::Connection;
use zbus::fdo::RequestNameFlags;

/// More than this isn't a tray any more.
const MOST: usize = 64;

/// Profile key, name, width, height and RGBA pixels. No path from another
/// process is opened by Control Panel.
type Icon = (String, String, u32, u32, Vec<u8>);

pub(crate) async fn icons(bus: &Connection) -> zbus::Result<Vec<Icon>> {
    let answer = bus
        .call_method(
            Some(watcher::NAME),
            watcher::PATH,
            Some("os.doma.TrayIcons1"),
            "Icons",
            &(),
        )
        .await?;
    answer.body().deserialize()
}

/// Something to do with the icon that has this key. The answer is a sentence if it didn't work.
pub struct Request {
    pub key: String,
    pub what: ItemUse,
    pub answer: oneshot::Sender<Result<(), String>>,
}

struct Shown {
    key: String,
    /// `None` until the app has described it.
    item: Option<Item>,
    asked: mpsc::UnboundedSender<Asked>,
    task: JoinHandle<()>,
}

impl Drop for Shown {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// Shows the icons of third-party apps for as long as the bus is there. `before` has the keys of those that were there when
/// the taskbar ended last, because not every app announces its icon a second time.
pub async fn run(
    connection: Connection,
    places: Arc<Places>,
    before: Vec<String>,
    mut requests: mpsc::UnboundedReceiver<Request>,
    tell: impl Fn(Vec<Item>),
) -> zbus::Result<()> {
    let (registered, mut arrivals) = mpsc::unbounded_channel::<Registered>();
    let (news, mut heard) = mpsc::unbounded_channel::<(String, Fate)>();
    let addresses = Addresses::default();
    let served = Watcher {
        registered,
        addresses: addresses.clone(),
    };
    connection.object_server().at(watcher::PATH, served).await?;
    let (inventory, mut requests_for_icons) = inventory::channel();
    connection
        .object_server()
        .at(watcher::PATH, inventory)
        .await?;
    let mut shown: Vec<Shown> = Vec::new();
    for address in before.iter().filter_map(|key| Address::parse(key)) {
        add(&connection, &places, address, &mut shown, &news);
    }
    // Apps announce their icons as soon as they see this name.
    let flags = RequestNameFlags::REPLACE_EXISTING | RequestNameFlags::DO_NOT_QUEUE;
    connection
        .request_name_with_flags(watcher::NAME, flags)
        .await?;
    let interface = connection
        .object_server()
        .interface::<_, Watcher>(watcher::PATH)
        .await?;
    let _ = Watcher::status_notifier_host_registered(interface.signal_emitter()).await;

    // Finding out who owns a name can take a moment, and must not hold up the others.
    let mut finding = FuturesUnordered::new();
    loop {
        tokio::select! {
            Some(registered) = arrivals.recv() => finding.push(find(connection.clone(), registered)),
            Some(address) = futures_util::StreamExt::next(&mut finding), if !finding.is_empty() => {
                let Some(address) = address else { continue };
                if add(&connection, &places, address.clone(), &mut shown, &news) {
                    publish(&addresses, &shown);
                    let key = address.key();
                    let emitter = interface.signal_emitter();
                    let _ = Watcher::status_notifier_item_registered(emitter, &key).await;
                }
            }
            Some((key, fate)) = heard.recv() => {
                let Some(at) = shown.iter().position(|other| other.key == key) else { continue };
                match fate {
                    Fate::Shown(mut item) => {
                        inventory::keep_key(&mut item, &shown, at);
                        if shown[at].item.as_ref() == Some(&*item) {
                            continue;
                        }
                        shown[at].item = Some(*item);
                    }
                    Fate::Gone => {
                        shown.remove(at);
                        publish(&addresses, &shown);
                        let emitter = interface.signal_emitter();
                        let _ = Watcher::status_notifier_item_unregistered(emitter, &key).await;
                    }
                }
                tell(shown.iter().filter_map(|shown| shown.item.clone()).collect());
            }
            Some(answer) = requests_for_icons.recv() => {
                let _ = answer.send(inventory::collect(&shown));
            }
            Some(request) = requests.recv() => {
                match shown.iter().find(|shown| shown.key == request.key) {
                    // Without a receiver, the answer is dropped, which says the same.
                    Some(shown) => drop(shown.asked.send((request.what, request.answer))),
                    None => drop(request.answer.send(Err("The app has quit.".into()))),
                }
            }
            else => return Ok(()),
        }
    }
}

fn publish(addresses: &Addresses, shown: &[Shown]) {
    *addresses.lock().unwrap_or_else(|e| e.into_inner()) =
        shown.iter().map(|shown| shown.key.clone()).collect();
}

/// Starts to follow an icon. False if it is there already, or if there are too many.
fn add(
    connection: &Connection,
    places: &Arc<Places>,
    address: Address,
    shown: &mut Vec<Shown>,
    news: &mpsc::UnboundedSender<(String, Fate)>,
) -> bool {
    let key = address.key();
    if shown.len() >= MOST || shown.iter().any(|other| other.key == key) {
        return false;
    }
    let (ask, asked) = mpsc::unbounded_channel();
    let tell = {
        let (news, key) = (news.clone(), key.clone());
        move |fate| drop(news.send((key.clone(), fate)))
    };
    let failed = tell.clone();
    let work = item::follow(connection.clone(), address, places.clone(), asked, tell);
    let task = tokio::spawn(async move {
        if let Err(e) = work.await {
            tracing::warn!("a tray icon can't be followed: {e}");
            failed(Fate::Gone);
        }
    });
    shown.push(Shown {
        key,
        item: None,
        asked: ask,
        task,
    });
    true
}

/// Who has an icon where. Apps say a name on the bus, or the path of an object of their own.
async fn find(connection: Connection, registered: Registered) -> Option<Address> {
    let Registered { sender, service } = registered;
    if service.starts_with('/') {
        return Address::parse(&format!("{sender}{service}"));
    }
    let (name, path) = match service.find('/') {
        Some(slash) => service.split_at(slash),
        None => (service.as_str(), "/StatusNotifierItem"),
    };
    let owner = if name.starts_with(':') {
        name.to_owned()
    } else {
        let bus = zbus::fdo::DBusProxy::new(&connection).await.ok()?;
        let name = zbus::names::BusName::try_from(name).ok()?;
        bus.get_name_owner(name).await.ok()?.to_string()
    };
    Address::parse(&format!("{owner}{path}"))
}
