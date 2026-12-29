//! Build Monitor. Control Panel opens the settings directly with --settings.

fn main() -> std::process::ExitCode {
    doma_toolkit::run_once(doma_builds::APP, doma_builds::Monitor::new)
}
