//! `org.kde.StatusNotifierWatcher`, where apps announce their tray icons. The written specification calls it
//! `org.freedesktop.StatusNotifierWatcher`, but this is the name that apps use.

use std::sync::{Arc, Mutex};
use tokio::sync::mpsc;
use zbus::message::Header;
use zbus::object_server::SignalEmitter;

pub const NAME: &str = "org.kde.StatusNotifierWatcher";
pub const PATH: &str = "/StatusNotifierWatcher";

/// What an app asked for: who it is on the bus, and what it said.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Registered {
    pub sender: String,
    pub service: String,
}

/// The addresses of the icons that are there, for apps that ask.
pub type Addresses = Arc<Mutex<Vec<String>>>;

pub struct Watcher {
    pub registered: mpsc::UnboundedSender<Registered>,
    pub addresses: Addresses,
}

#[zbus::interface(name = "org.kde.StatusNotifierWatcher")]
impl Watcher {
    fn register_status_notifier_item(&self, service: String, #[zbus(header)] header: Header<'_>) {
        let Some(sender) = header.sender() else {
            return;
        };
        let registered = Registered {
            sender: sender.to_string(),
            service,
        };
        // Nobody listens any more only when the taskbar is about to end.
        let _ = self.registered.send(registered);
    }

    /// The taskbar shows the icons itself. Others may watch, but nothing is different for that.
    fn register_status_notifier_host(&self, _service: String) {}

    #[zbus(property)]
    fn registered_status_notifier_items(&self) -> Vec<String> {
        // The list is whole at any time.
        self.addresses
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    #[zbus(property)]
    fn is_status_notifier_host_registered(&self) -> bool {
        true
    }

    #[zbus(property)]
    fn protocol_version(&self) -> i32 {
        0
    }

    #[zbus(signal)]
    pub async fn status_notifier_item_registered(
        emitter: &SignalEmitter<'_>,
        service: &str,
    ) -> zbus::Result<()>;

    #[zbus(signal)]
    pub async fn status_notifier_item_unregistered(
        emitter: &SignalEmitter<'_>,
        service: &str,
    ) -> zbus::Result<()>;

    #[zbus(signal)]
    pub async fn status_notifier_host_registered(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;
}
