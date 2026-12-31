//! The guard of a virtual screen. It is the real one (`services/guard`), as whoever runs the screen and not as root, so it can't stop
//! anybody. `guard-wish open FILE` is a program that asks first and does as it is told: it opens the file, or it is refused and the
//! balloon comes.

use crate::screen::{self, Screen};
use doma_bus::GUARD;
use std::os::unix::process::CommandExt;
use std::process::Command;

/// Turns into the real one, and comes back only if that doesn't work.
pub fn become_the_real_one(screen: &Screen) -> Result<(), String> {
    let bus = screen::bus("DBUS_SYSTEM_BUS_ADDRESS")?;
    let sockets = std::env::var_os("XDG_RUNTIME_DIR").ok_or("XDG_RUNTIME_DIR isn't set.")?;
    let sockets = std::path::PathBuf::from(sockets).join("doma-guard");
    let state = screen.state.join("guard");
    // systemd makes these on a computer.
    for folder in [&sockets, &state] {
        std::fs::create_dir_all(folder)
            .map_err(|e| format!("{} can't be made: {e}.", folder.display()))?;
    }
    let program = std::env::current_exe()
        .map_err(|e| format!("doma-fake can't find itself: {e}."))?
        .with_file_name("doma-guard-service");
    let error = Command::new(&program)
        .args(["--for-myself", "--bus", &bus, "--state"])
        .arg(&state)
        .arg("--running")
        .arg(&sockets)
        .arg("--socket")
        .arg(sockets.join("root.sock"))
        .arg("--proofs")
        .arg(sockets.join("proof.sock"))
        .arg("--files")
        .arg(&screen.store)
        .exec();
    Err(format!("{} can't be started: {error}.", program.display()))
}

/// `false` if the guard refuses it.
pub async fn wish(screen: &Screen, words: &[String]) -> Result<bool, String> {
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    let ["open", file] = words[..] else {
        return Err("A program can wish: open ~/.ssh/id_ed25519".into());
    };
    let file = match file.strip_prefix("~/") {
        Some(rest) => screen.home.join(rest),
        None => std::path::absolute(file).map_err(|e| e.to_string())?,
    };
    let address = screen::bus("DBUS_SYSTEM_BUS_ADDRESS")?;
    let asked = async {
        let bus = zbus::connection::Builder::address(address.as_str());
        let bus = bus.build().await?;
        let (place, face) = ("/os/doma/PretendedKernel", "os.doma.PretendedKernel1");
        let said = bus.call_method(Some(GUARD.bus), place, Some(face), "Opens", &file);
        said.await?.body().deserialize::<bool>()
    };
    let asked: zbus::Result<bool> = asked.await;
    let may = asked.map_err(|e| format!("The guard doesn't answer: {e}."))?;
    if !may {
        eprintln!("{}: Operation not permitted", file.display());
        return Ok(false);
    }
    let mut text = std::fs::File::open(&file).map_err(|e| format!("{}: {e}", file.display()))?;
    std::io::copy(&mut text, &mut std::io::stdout()).map_err(|e| e.to_string())?;
    Ok(true)
}
