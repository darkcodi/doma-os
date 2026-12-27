//! `doma-portal`: started by the session bus when an app asks something of the desktop, and gone half a minute later.
//!
//! `doma-portal dialog` shows one dialog instead: see [`doma_portal::dialogs`]. The service starts itself like that for every
//! question.
//!
//! `doma-portal clipboard` runs in a preview: see [`doma_portal::clipboard`].
//!
//! `doma-portal picture` takes a picture of the screen for the owner. The session manager starts it for that shortcut.

use std::{process::ExitCode, time::Duration};

use doma_portal::{
    cast::Places,
    clipboard, dialogs,
    service::{NAME, Portal, Windows, screenshot::for_the_owner},
};

/// The bus starts it again with the next question.
const REST: Duration = Duration::from_secs(30);

fn main() -> ExitCode {
    match std::env::args().nth(1).as_deref() {
        Some(dialogs::DIALOG) => return dialogs::view::run(),
        Some("clipboard") => return clipboard(),
        Some("picture") => return picture(),
        Some(other) => {
            eprintln!(
                "\"{other}\" means nothing here. The session bus starts doma-portal without anything, and doma-portal {} \
                 shows the question on its standard input.",
                dialogs::DIALOG
            );
            return ExitCode::from(2);
        }
        None => {}
    }
    doma_log::start("info");
    match serve() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            tracing::error!("{error}");
            ExitCode::FAILURE
        }
    }
}

/// Shares the clipboard of a preview with the desktop around it, for as long as this one runs.
fn clipboard() -> ExitCode {
    if clipboard::port().is_none() {
        eprintln!("Only a preview has a clipboard to share.");
        return ExitCode::from(2);
    }
    let runtime = std::env::var_os("XDG_RUNTIME_DIR").unwrap_or_default();
    let desktop = std::path::Path::new(&runtime).join("doma/wayland-shell");
    let shared = std::os::unix::net::UnixStream::connect(&desktop)
        .map_err(|error| format!("{} doesn't answer: {error}", desktop.display()))
        .and_then(|desktop| clipboard::run(desktop, clipboard::open_port));
    match shared {
        Ok(()) => ExitCode::SUCCESS,
        Err(why) => {
            eprintln!("{why}");
            ExitCode::FAILURE
        }
    }
}

/// Takes a picture of the screen, and tells the owner where it is. A click on that opens it in Paint, ready to mark something.
fn picture() -> ExitCode {
    let home = std::env::var_os("HOME").unwrap_or_default();
    let taken = for_the_owner(&Places::default(), home.as_ref());
    let (title, text, edit) = match &taken {
        Ok(path) => {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            let text = format!("{name} is in Pictures.");
            (
                "Picture taken",
                text,
                Some(format!("doma:paint/mark/{}", path.display())),
            )
        }
        Err(why) => ("No picture was taken", why.clone(), None),
    };
    if let Err(error) = tell(title, &text, edit.as_deref()) {
        eprintln!("{title}. {text} There is no notification: {error}");
    }
    match taken {
        Ok(_) => ExitCode::SUCCESS,
        Err(_) => ExitCode::FAILURE,
    }
}

/// `leads` is an address in one of Doma's apps. The notification leads there by itself, so nobody has to wait for a click.
fn tell(title: &str, text: &str, leads: Option<&str>) -> Result<(), Box<dyn std::error::Error>> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    runtime.block_on(async {
        let bus = zbus::Connection::session().await?;
        let hint = leads.map(|address| ("x-doma-address", zbus::Variant::from(address)));
        let hints: std::collections::HashMap<&str, zbus::Variant<'_>> = hint.into_iter().collect();
        let actions = leads.map_or(Vec::new(), |address| vec![address, "Edit"]);
        let body = ("Doma", 0u32, "", title, text, &actions[..], hints, -1i32);
        let call = bus.call_method(
            Some("org.freedesktop.Notifications"),
            "/org/freedesktop/Notifications",
            Some("org.freedesktop.Notifications"),
            "Notify",
            &body,
        );
        tokio::time::timeout(Duration::from_secs(30), call).await??;
        Ok(())
    })
}

fn serve() -> Result<(), String> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| format!("doma-portal can't start: {error}"))?;
    runtime.block_on(async {
        let bus = |error: zbus::Error| {
            format!("doma-portal can't answer on the session bus: {error}. Is another one running?")
        };
        let connection = zbus::Connection::session().await.map_err(bus)?;
        let portal = Portal::new(Windows, Places::default());
        portal.serve(&connection).await.map_err(bus)?;
        loop {
            portal.rest(REST).await;
            // From here on, the bus starts a new one. A question that came a moment before is still answered.
            connection.release_name(NAME).await.map_err(bus)?;
            let late = tokio::time::timeout(Duration::from_millis(200), portal.is_needed());
            if late.await.is_err() {
                return Ok(());
            }
            connection.request_name(NAME).await.map_err(bus)?;
        }
    })
}
