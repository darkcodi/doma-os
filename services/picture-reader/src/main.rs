//! Reads one picture without any rights, and ends.

fn main() -> std::process::ExitCode {
    let words: Vec<String> = std::env::args().skip(1).collect();
    doma_picture_reader::run(&words)
}
