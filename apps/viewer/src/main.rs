//! Picture Viewer.

fn main() -> std::process::ExitCode {
    doma_toolkit::run_once(doma_viewer::APP, doma_viewer::Viewer::new)
}
