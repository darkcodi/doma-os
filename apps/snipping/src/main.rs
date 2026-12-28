//! Snipping Tool. The file chooser runs in a separate process, the same way as in the portal.
fn main() -> std::process::ExitCode {
    if std::env::args().nth(1).as_deref() == Some(doma_portal::dialogs::DIALOG) {
        return doma_portal::dialogs::view::run();
    }
    doma_toolkit::run_once(doma_snipping::APP, doma_snipping::Snips::new)
}
