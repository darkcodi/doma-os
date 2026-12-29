//! Mail for Doma. Each address has its own Gmail inbox.
//!
//! [app] keeps the current account and message, [reply] edits one draft at a
//! time and [view] draws the windows. Only [worker] talks to Gmail or the disk.

mod app;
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
    doma_toolkit::run_once(APP, app::Window::new)
}
