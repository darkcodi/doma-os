//! Reads and writes the files of a Firefox profile without any rights, and ends. It is here and not in `crates/firefox-files`, because only the
//! programs of apps and services get into the package.

fn main() -> std::process::ExitCode {
    doma_firefox_files::reader::run()
}
