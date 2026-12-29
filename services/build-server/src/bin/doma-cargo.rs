//! Installed as the Cargo command in the Doma session and its development shells.
fn main() {
    match doma_build_server::launch(std::env::args_os().skip(1).collect()) {
        Ok(code) => std::process::exit(code),
        Err(error) => {
            eprintln!("error: {error:#}");
            std::process::exit(101);
        }
    }
}
