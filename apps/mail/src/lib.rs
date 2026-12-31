//! Mail for Doma. Each address has its own Gmail inbox.
//!
//! [app] keeps the current account and message, [reply] edits one draft at a
//! time and [view] draws the windows. Only [worker] talks to Gmail or the disk.

mod app;
mod fetch;
mod logos;
mod preferences;
mod render;
#[doc(hidden)]
pub use render::{render_at, render_with_pictures};
mod reply;
#[cfg(test)]
mod tests;
mod view;
mod worker;

const APP: doma_toolkit::AppInfo = doma_toolkit::AppInfo {
    id: "mail",
    name: "Mail",
};

pub fn run() -> std::process::ExitCode {
    if std::env::args_os()
        .nth(1)
        .is_some_and(|v| v == "--render-message")
    {
        return render::child();
    }
    // The password of each account is in here.
    doma_toolkit::leaves_no_copy();
    doma_toolkit::run_once(APP, app::Window::new)
}
