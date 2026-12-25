//! The Deskbar.

use doma_deskbar::app::{APP, Bar, Msg, Orders};
use doma_deskbar::engine::{self, System};
use doma_deskbar::installed::Places;
use doma_toolkit::Cx;
use std::sync::Arc;
use tokio::sync::mpsc;

fn main() -> std::process::ExitCode {
    doma_toolkit::run(APP, |start, cx| Bar::new(&start, cx, begin))
}

/// Starts everything outside the window, beside the interface.
fn begin(items: Vec<String>, cx: &mut Cx<Msg>) -> Orders {
    let (send, orders) = mpsc::unbounded_channel();
    cx.listen(move |sender| async move {
        let get = |name: &str| std::env::var(name).ok();
        let on_a_virtual_screen = get("DOMA_SCREEN").is_some_and(|name| !name.is_empty());
        let session_bus = zbus::Connection::session()
            .await
            .inspect_err(|e| tracing::error!("there is no session bus, so little works: {e}"))
            .ok();
        let system = async move {
            if on_a_virtual_screen {
                return Some(System::pretend().await);
            }
            System::real()
                .await
                .inspect_err(|e| {
                    tracing::error!("there is no system bus, so the tray is empty: {e}")
                })
                .ok()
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
