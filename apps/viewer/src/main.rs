//! Picture Viewer.

fn main() -> std::process::ExitCode {
    doma_limits::give_up("viewer");
    doma_toolkit::run_once(doma_viewer::APP, doma_viewer::Viewer::new)
}
