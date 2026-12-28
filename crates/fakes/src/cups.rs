//! The print service, CUPS. On a screen it is made up, with printers that nobody has, and says on the bus of the screen when
//! something changes.

use crate::screen;
use doma_printing::Cups;
use doma_printing::fake::{self, FakeCups, World};
use std::path::Path;

/// Serves until the bus of the screen goes away.
pub async fn serve(world: World) -> Result<(), String> {
    let odd = |e: zbus::Error| format!("The made-up print service can't use the bus: {e}.");
    let address = screen::bus("DBUS_SYSTEM_BUS_ADDRESS")?;
    let bus = zbus::connection::Builder::address(address.as_str())
        .build()
        .await
        .map_err(odd)?;
    let cups = Cups::here();
    let service = FakeCups::serve(cups.socket(), world)
        .map_err(|e| format!("{} can't be made: {e}.", cups.socket().display()))?;
    let mut changes = service.changes();
    loop {
        tokio::select! {
            () = bus.closed() => return Ok(()),
            changed = changes.changed() => if changed.is_err() { return Ok(()) },
        }
        let (path, interface) = ("/org/cups/cupsd/Notifier", "org.cups.cupsd.Notifier");
        bus.emit_signal(None::<&str>, path, interface, "JobState", &("",))
            .await
            .map_err(odd)?;
    }
}

/// Lets something happen in it, see [`World::wish`].
pub async fn wish(words: &str) -> Result<(), String> {
    let done = fake::wish(&Cups::here(), words).await;
    done.map_err(|_| format!("The made-up print service isn't there, or doesn't know \"{words}\"."))
}

/// What a system that was just activated brings along: with printing, there is a print service, and it stays.
pub fn activated(system: &Path) {
    let setup = std::fs::read(system.join("doma/setup.json")).unwrap_or_default();
    let setup: serde_json::Value = serde_json::from_slice(&setup).unwrap_or_default();
    if setup["services"]["printing"] == true && !Cups::here().is_there() {
        tokio::spawn(async {
            let world = World {
                printers: Vec::new(),
                default: String::new(),
                ..World::quiet()
            };
            if let Err(e) = serve(world).await {
                eprintln!("{e}");
            }
        });
    }
}

/// The world of this name.
pub fn world(name: &str) -> Result<World, String> {
    match name {
        "studio" => Ok(World::studio()),
        "quiet" => Ok(World::quiet()),
        "none" => Ok(World::default()),
        _ => Err(format!("\"{name}\" isn't studio, quiet or none.")),
    }
}
