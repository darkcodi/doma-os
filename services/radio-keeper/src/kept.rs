//! What was chosen, in a file for each sort of radio. A file has one word, and any other content counts as no file.

use doma_switches::Sort;
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::Path;

pub fn word(on: bool) -> &'static str {
    match on {
        true => "on",
        false => "off",
    }
}

pub fn read(folder: &Path) -> BTreeMap<Sort, bool> {
    let choice = |sort: &Sort| {
        let mut text = String::new();
        let file = File::open(folder.join(sort.name())).ok()?;
        file.take(16).read_to_string(&mut text).ok()?;
        match text.trim_end() {
            "on" => Some((*sort, true)),
            "off" => Some((*sort, false)),
            _ => {
                tracing::warn!("nobody knows what {} was", sort.name());
                None
            }
        }
    };
    let sorts = Sort::EACH.iter().filter(|sort| **sort != Sort::All);
    sorts.filter_map(choice).collect()
}

/// After a power cut, the old choice is there or the new one, and never half of it.
pub fn write(folder: &Path, sort: Sort, on: bool) -> io::Result<()> {
    let beside = folder.join(".new");
    let mut file = File::create(&beside)?;
    writeln!(file, "{}", word(on))?;
    file.sync_all()?;
    fs::rename(&beside, folder.join(sort.name()))?;
    File::open(folder)?.sync_all()
}
