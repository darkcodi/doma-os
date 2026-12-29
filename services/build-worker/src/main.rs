//! Runs only inside a private build sandbox.
fn main() {
    if let Err(error) = doma_build_engine::worker() {
        eprintln!("doma-build-worker: {error:#}");
        std::process::exit(127);
    }
}
