//! Says what a Firefox profile has, as `firefox.toml`, and brings such a file into it: `profile FOLDER [FIREFOX.TOML]`.
//!
//! **Only for a made-up profile.** Nobody looks here whether a Firefox has it open, and nobody keeps what was there before. It is for trying a new
//! Firefox: write everything, start it, and see whether it says the same afterwards. The home folder is `HOME`.

use doma_firefox::look::Plan;
use doma_firefox::{Key, Known, Settings, changes};
use doma_firefox_files::extensions::manifest;
use doma_firefox_files::{Contents, File, Place, Wish, whole};
use std::collections::BTreeSet;
use std::error::Error;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

fn main() -> Result<(), Box<dyn Error>> {
    let mut words = std::env::args_os().skip(1).map(PathBuf::from);
    let folder = words.next().ok_or("profile FOLDER [FIREFOX.TOML]")?;
    let place = Place {
        home: std::env::var("HOME")?,
        folder: folder.to_string_lossy().into(),
    };
    if let Some(file) = words.next() {
        bring(&folder, &place, &std::fs::read_to_string(file)?)?;
    }
    let found = whole::read(&contents(&folder), &place);
    let Known { settings, unknown } = &found.known;
    let all = changes(&Settings::new(), settings);
    print!("{}", doma_firefox::write("", &all)?);
    for part in &unknown.parts {
        println!("# Nobody can say: {}", part.name());
    }
    for key in &unknown.keys {
        println!("# Nobody can say: {key}");
    }
    for id in &found.facts.arriving {
        println!("# On its way: {id}");
    }
    Ok(())
}

fn contents(folder: &Path) -> Contents {
    let read = |file: File| Some((file, std::fs::read(folder.join(file.name())).ok()?));
    File::SETTINGS.into_iter().filter_map(read).collect()
}

fn bring(folder: &Path, place: &Place, text: &str) -> Result<(), Box<dyn Error>> {
    let read = doma_firefox::read(text)?;
    for note in &read.notes {
        eprintln!("{}: {}", note.entry, note.why);
    }
    let whole = read.known.settings;
    let before = contents(folder);
    let wanted = changes(&whole::read(&before, place).known.settings, &whole);
    let mut park = BTreeSet::new();
    let mut searches = BTreeSet::new();
    for (key, value) in &wanted {
        let Key::Extension(id) = key else { continue };
        if value.is_none() {
            park.insert(id.clone());
        }
        // Whoever starts this has put the file of a new one there.
        let file = std::fs::read(folder.join(format!("extensions/{id}.xpi")));
        if file.is_ok_and(|file| manifest(&file).is_ok_and(|it| it.wants_searches)) {
            searches.insert(id.clone());
        }
    }
    let wish = Wish {
        plan: Plan {
            changes: wanted,
            whole,
            park,
            ..Plan::default()
        },
        place: place.clone(),
        now: SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis() as i64,
        searches,
    };
    let new = whole::prepare(&before, &wish)?;
    for key in &new.left {
        eprintln!("This Firefox can't have it: {key}");
    }
    if new.forgets_extensions {
        eprintln!("webext.sc.lz4 in the cache has to go");
    }
    for (file, bytes) in &new.contents {
        std::fs::write(folder.join(file.name()), bytes)?;
    }
    Ok(())
}
