//! Reads one file with keys and passwords without any rights, and ends.

fn main() -> std::process::ExitCode {
    doma_key_import::reader::run()
}
