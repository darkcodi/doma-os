//! `look HOME STATE` looks at a folder as if it were a home folder, and says what it finds and how long that takes. The list goes into
//! the folder `STATE`. It prints no key.

use doma_loose_keys::look::Where;
use doma_loose_keys::{Key, Limits, look, words};
use jiff::Timestamp;
use jiff::tz::TimeZone;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::time::Instant;

fn main() -> std::io::Result<()> {
    let words: Vec<PathBuf> = std::env::args().skip(1).map(PathBuf::from).collect();
    let [home, state] = &words[..] else {
        eprintln!("Say which folder, and where the list goes.");
        std::process::exit(2);
    };
    let places = Where {
        home,
        state,
        guarded: &[],
    };
    for time in ["The first look", "The second one"] {
        let start = Instant::now();
        let list = look(&places, &Limits::default(), &AtomicBool::new(false))?;
        let keys: Vec<Key> = list.open().cloned().collect();
        if time.starts_with("The first") {
            let now = Timestamp::now().to_zoned_datetime(TimeZone::system());
            print!("{}", words::table(&keys, &now));
        }
        println!("{time} took {:.1?}.", start.elapsed());
    }
    Ok(())
}
