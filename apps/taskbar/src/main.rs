//! The taskbar.

use doma_taskbar::app::{APP, Bar, Msg, Orders};
use doma_taskbar::engine::{self, System, received};
use doma_taskbar::installed::Places;
use doma_toolkit::Cx;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::mpsc;

fn main() -> std::process::ExitCode {
    doma_toolkit::run(APP, |start, cx| Bar::new(&start, cx, begin))
}

/// Starts everything outside the window, beside the interface.
fn begin(items: Vec<String>, cx: &mut Cx<Msg>) -> Orders {
    let (send, orders) = mpsc::unbounded_channel();
    if let Ok(state) = doma_build_server::State::discover() {
        cx.listen(move |sender| async move {
            let tell = Arc::new(move |news| sender.send(Msg::News(news)));
            if let Err(e) = engine::builds::follow(state, tell).await {
                tracing::warn!("the build server tray icon is unavailable: {e}");
            }
        });
    }
    cx.listen(move |sender| async move {
        let get = |name: &str| std::env::var(name).ok();
        let on_a_virtual_screen = get("DOMA_SCREEN").is_some_and(|name| !name.is_empty());
        let session_bus = zbus::Connection::session()
            .await
            .inspect_err(|e| tracing::error!("there is no session bus, so little works: {e}"))
            .ok();
        let home = std::env::var_os("HOME").map(PathBuf::from);
        let receiver = session_bus
            .clone()
            .zip(home.filter(|home| home.is_absolute()));
        let session = session_bus.clone();
        let system = async move {
            let system = match on_a_virtual_screen {
                true => System::pretend(session.as_ref()).await,
                false => System::real(session.as_ref())
                    .await
                    .inspect_err(|e| {
                        tracing::error!("there is no system bus, so the tray is empty: {e}")
                    })
                    .ok()?,
            };
            if let Some((bus, home)) = receiver {
                tokio::spawn(engine::refused::follow(bus.clone()));
                let downloads = home.join("Downloads");
                tokio::spawn(received::follow(bus, system.tailscale.clone(), downloads));
            }
            Some(system)
        };
        let setup = engine::Setup {
            session_bus,
            system: Box::pin(system),
            places: Places::from_environment(|name| std::env::var_os(name)),
            items,
            clock: engine::fixed_clock(get),
            patience: engine::PATIENCE,
        };
        let tell = Arc::new(move |news| sender.send(Msg::News(news)));
        engine::run(setup, orders, tell).await;
    });
    Box::new(move |sent| {
        // The engine ends only with this program.
        let _ = send.send(sent);
    })
}
