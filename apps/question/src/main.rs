//! A window that asks. See the library.

use doma_question::{app, kinds, turn};
use std::io::Read;
use std::path::Path;
use std::process::ExitCode;

/// More than any question has.
const LONGEST: u64 = 1 << 20;

fn main() -> ExitCode {
    use_the_private_socket();
    let kind = std::env::args().nth(1).unwrap_or_default();
    let mut text = String::new();
    if let Err(error) = std::io::stdin().take(LONGEST).read_to_string(&mut text) {
        eprintln!("doma-question: the question can't be read: {error}");
        return ExitCode::from(2);
    }
    let asked = match kinds::read(&kind, &text) {
        Ok(asked) => asked,
        Err(problem) => {
            eprintln!("doma-question: {problem}");
            return ExitCode::from(2);
        }
    };
    // Whoever has the turn keeps it until this program ends. The guard has a line of its own, in which each question waits.
    let _turn = if kinds::is_from_guard(&kind) {
        None
    } else {
        match turn::wait() {
            Ok(turn) => turn,
            Err(problem) => {
                eprintln!("doma-question: {problem}");
                return ExitCode::from(3);
            }
        }
    };
    doma_toolkit::run(app::APP, move |_, cx| app::Window::new(asked, cx))
}

/// Most programs have the socket for apps. Only the other one has a place above all windows. The guard hands over a connection
/// instead, because nobody but the owner gets to either.
fn use_the_private_socket() {
    if std::env::var_os("WAYLAND_SOCKET").is_some() {
        return;
    }
    let Some(runtime) = std::env::var_os("XDG_RUNTIME_DIR") else {
        return;
    };
    let socket = Path::new(&runtime).join("doma/wayland-shell");
    if socket.exists() {
        // SAFETY: this is the first thing the program does, so there is no other thread that could read it meanwhile.
        unsafe { std::env::set_var("WAYLAND_DISPLAY", socket) };
    }
}
