//! Doma Keys with the entries of its approved pictures, for the windows and programs that use it. The password is `amber`, as for the
//! made-up login. The guard is there with it, because the log and **Allowed now** come from there.

use crate::screen;
use doma_guard::fake::Fake as Guard;
use doma_keys::door;
use doma_keys::fake::{Fake, content};

pub async fn serve() -> Result<(), String> {
    let folder = door::folder();
    let odd = |e: std::io::Error| format!("{} can't be made: {e}.", folder.display());
    std::fs::create_dir_all(&folder).map_err(odd)?;
    let socket = folder.join("owner");
    // Of one that has ended.
    let _ = std::fs::remove_file(&socket);
    Fake::with_content().serve_by_name(&socket).map_err(odd)?;

    let guard = Guard::default();
    content::log()
        .into_iter()
        .rev()
        .for_each(|line| guard.has_logged(line));
    content::allowed()
        .into_iter()
        .for_each(|grant| guard.has_allowed(grant));
    let bus = guard.serve(&screen::bus("DBUS_SYSTEM_BUS_ADDRESS")?).await;
    let bus = bus.map_err(|e| format!("The made-up guard can't use the bus: {e}."))?;
    bus.closed().await;
    Ok(())
}
