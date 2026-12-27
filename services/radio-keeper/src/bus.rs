//! NetworkManager and BlueZ on the system bus. There is a connection only while there is something to say. Neither is started
//! for it, and neither can make this program wait for long.

use doma_switches::Sort;
use std::collections::HashMap;
use std::time::Duration;
use zbus::proxy::{Builder, CacheProperties, MethodFlags};
use zbus::{Connection, DBusError, OwnedObjectPath, OwnedVariant, Proxy, Variant};

const PATIENCE: Duration = Duration::from_secs(5);

/// `None` is the system bus. Tests have one of their own.
#[derive(Debug, Clone, Default)]
pub struct Bus(pub Option<String>);

/// A sort of radio that NetworkManager has a switch of its own for.
#[derive(Debug, Clone, Copy)]
pub struct Radio {
    /// On the bus.
    property: &'static str,
    /// In its file.
    key: &'static str,
}

impl Radio {
    pub fn of(sort: Sort) -> Option<Radio> {
        let (property, key) = match sort {
            Sort::Wifi => ("WirelessEnabled", "WirelessEnabled"),
            Sort::Wwan => ("WwanEnabled", "WWANEnabled"),
            _ => return None,
        };
        Some(Radio { property, key })
    }

    /// Whether it is on in this file. It is, unless the file says something else.
    pub fn is_on(self, file: &str) -> bool {
        let mut values = file.lines().filter_map(|line| line.split_once('='));
        !values.any(|(key, value)| key.trim() == self.key && value.trim() == "false")
    }
}

type Objects = HashMap<OwnedObjectPath, HashMap<String, HashMap<String, OwnedVariant>>>;

impl Bus {
    /// Turns NetworkManager's own switch.
    pub async fn tell_network_manager(&self, radio: Radio, on: bool) -> zbus::Result<()> {
        let name = "org.freedesktop.NetworkManager";
        let properties = "org.freedesktop.DBus.Properties";
        let body = (name, radio.property, Variant::from(on));
        self.within(async |bus| {
            let network_manager =
                service(bus, name, "/org/freedesktop/NetworkManager", properties).await?;
            let flags = MethodFlags::NO_AUTO_START;
            let told = network_manager.call_with_flags::<_, _, ()>("Set", flags, &body);
            match told.await {
                // It reads its file when it starts, and nobody can help that from here.
                Err(e) if !is_missing(&e) => Err(e),
                _ => Ok(()),
            }
        })
        .await
    }

    /// Whether a program has turned off all radios without the switch.
    ///
    /// BlueZ says `off` only for a radio that somebody asked it to turn off. One that couldn't be turned on is `on` there,
    /// without being powered, and a restart is what may help that one. With the switch, it is `off-blocked`.
    pub async fn bluetooth_was_turned_off(&self) -> zbus::Result<bool> {
        let objects = self.within(async |bus| {
            let manager = "org.freedesktop.DBus.ObjectManager";
            let bluez = service(bus, "org.bluez", "/", manager).await?;
            let flags = MethodFlags::NO_AUTO_START;
            bluez
                .call_with_flags::<_, _, Objects>("GetManagedObjects", flags, &())
                .await
        });
        let objects = match objects.await {
            Ok(objects) => objects.unwrap_or_default(),
            // It doesn't run, so nobody asked it for anything.
            Err(e) if is_missing(&e) => return Ok(false),
            Err(e) => return Err(e),
        };
        let radios = objects
            .values()
            .filter_map(|object| object.get("org.bluez.Adapter1"));
        let states = radios.map(|radio| radio.get("PowerState").map(|state| &**state));
        let mut states = states.peekable();
        Ok(states.peek().is_some() && states.all(|state| state == Some(&Variant::from("off"))))
    }

    async fn within<T>(
        &self,
        work: impl AsyncFnOnce(&Connection) -> zbus::Result<T>,
    ) -> zbus::Result<T> {
        let work = async {
            let bus = match &self.0 {
                Some(address) => zbus::connection::Builder::address(address.as_str()),
                None => zbus::connection::Builder::system(),
            };
            work(&bus.build().await?).await
        };
        let answer = tokio::time::timeout(PATIENCE, work).await;
        answer.unwrap_or_else(|_| Err(zbus::Error::Failure("no answer".into())))
    }
}

/// Whether nobody has the name on the bus.
fn is_missing(error: &zbus::Error) -> bool {
    let name = match error {
        zbus::Error::MethodError(name, ..) => name.to_string(),
        zbus::Error::FDO(error) => error.name().to_string(),
        _ => return false,
    };
    let missing = ["ServiceUnknown", "NameHasNoOwner"];
    let kind = name.strip_prefix("org.freedesktop.DBus.Error.");
    kind.is_some_and(|kind| missing.contains(&kind))
}

async fn service<'a>(
    bus: &Connection,
    name: &'a str,
    path: &'a str,
    interface: &'a str,
) -> zbus::Result<Proxy<'a>> {
    Builder::new(bus)
        .destination(name)
        .path(path)
        .interface(interface)
        .cache_properties(CacheProperties::No)
        .build()
        .await
}
