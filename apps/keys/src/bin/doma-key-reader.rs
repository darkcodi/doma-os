//! Reads one file with keys and passwords without any rights, and ends. It is here and not in `crates/key-import`, because only the programs
//! of apps and services get into the package.

fn main() -> std::process::ExitCode {
    doma_key_import::reader::run()
}
