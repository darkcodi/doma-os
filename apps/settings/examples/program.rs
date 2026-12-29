//! What the properties of an app would say about its program on this computer: `cargo run -p doma-settings --example program -- firefox`.
//! It only reads.

use doma_settings::program::{Here, Programs};
use doma_taskbar::installed::Places;

fn main() {
    let places = Places::from_environment(|name| std::env::var_os(name));
    let home = std::env::var_os("HOME").unwrap_or_default();
    let here = Here::new(places, home.into());
    for app in std::env::args().skip(1) {
        let start = std::time::Instant::now();
        let program = here.look(&app);
        println!("{app}, {:?}: {program:#?}", start.elapsed());
    }
}
