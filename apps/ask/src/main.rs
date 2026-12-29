//! The window that asks what an app may do. The bus starts it. `doma-ask open-in-vm FILE` asks about a download and prints the
//! choice.

use doma_ask::{app, vm};
use std::path::Path;

fn main() -> std::process::ExitCode {
    use_the_private_socket();
    match std::env::args().nth(1).as_deref() {
        Some("open-in-vm") => doma_toolkit::run(vm::APP, vm::Vm::new),
        _ => doma_toolkit::run(app::APP, app::Ask::new),
    }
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
