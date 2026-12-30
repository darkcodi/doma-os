//! What the properties of an app would say about its program on this computer: `cargo run -p doma-settings --example program -- firefox`,
//! and with `firefox?4711` about the window of a process. It only reads.

use doma_settings::program::{Here, Programs};
use doma_taskbar::installed::Places;

fn main() {
    let places = Places::from_environment(|name| std::env::var_os(name));
    let here = Here::new(places);
    for wanted in std::env::args().skip(1) {
        let (app, process) = wanted.split_once('?').unwrap_or((&wanted, ""));
        let process = process.parse().ok();
        let start = std::time::Instant::now();
        let program = here.look(app, process);
        let found = start.elapsed();
        let numbers = here.count(&program);
        println!(
            "{app}, {found:?}: {program:#?}\n{:?}: {numbers:#?}",
            start.elapsed()
        );
    }
}
