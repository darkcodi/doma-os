//! Doma's own notifications. The session bus starts this program when somebody sends one.

use doma_notifications::app::{APP, Acts, Msg, Notifications};
use doma_notifications::desk;
use doma_notifications::model::Saved;
use doma_notifications::refused::Guard;
use doma_notifications::service::Apps;
use doma_taskbar::installed::Places;
use doma_toolkit::Cx;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::sync::mpsc;

fn main() -> std::process::ExitCode {
    use_the_private_socket();
    doma_toolkit::run(APP, |start, cx| Notifications::new(&start, cx, begin))
}

/// The bus gives every program the socket for apps. Only the other one has a place above all windows.
fn use_the_private_socket() {
    let Some(runtime) = std::env::var_os("XDG_RUNTIME_DIR") else {
        return;
    };
    let socket = Path::new(&runtime).join("doma/wayland-shell");
    if socket.exists() {
        // SAFETY: this is the first thing the program does, so there is no other thread that could read it meanwhile.
        unsafe { std::env::set_var("WAYLAND_DISPLAY", socket) };
    }
}

/// Doma's folder for what a computer remembers.
fn state() -> PathBuf {
    let named = |name: &str| std::env::var_os(name).map(PathBuf::from);
    let home = || named("HOME").unwrap_or_default().join(".local/state/doma");
    named("DOMA_STATE").unwrap_or_else(home)
}

/// Starts everything outside the windows, beside the interface.
fn begin(saved: Saved, cx: &mut Cx<Msg>) -> Acts {
    let (send, acts) = mpsc::unbounded_channel();
    cx.listen(move |sender| async move {
        let places = Places::from_environment(|name| std::env::var_os(name));
        let apps = tokio::task::spawn_blocking(move || Apps::read(places))
            .await
            .unwrap_or_default()
            .with_guard(Guard::new(state()));
        let tell = {
            let sender = sender.clone();
            move |picture| sender.send(Msg::Desk(Box::new(picture)))
        };
        // The clock of a virtual screen stands still.
        let clock = doma_taskbar::engine::fixed_clock(|name| std::env::var(name).ok());
        match zbus::Connection::session().await {
            Ok(bus) => {
                let work = desk::run(bus, Arc::new(apps), saved, desk::IDLE, clock, acts, tell);
                if let Err(e) = work.await {
                    tracing::error!("{e}");
                }
            }
            Err(e) => {
                tracing::error!("There is no session bus, so nobody can send a notification: {e}")
            }
        }
        sender.send(Msg::End);
    });
    Box::new(move |act, token| {
        // The other side ends only right before this program.
        let _ = send.send((act, token));
    })
}
