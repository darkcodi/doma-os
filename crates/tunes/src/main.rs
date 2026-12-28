//! Writes the sounds of Doma into a folder, for the package and for whoever wants to hear them.

use doma_tunes::{Event, Paper, RATE, Set, Sound, measure, paper, row, sound, wav};
use std::{fs, io, path::Path, process::ExitCode, time::Instant};

const HELP: &str = "\
doma-tunes write FOLDER    Every sound as FOLDER/SET/EVENT.wav
doma-tunes rows FOLDER     All sounds of a set after each other, as FOLDER/SET/all.wav
doma-tunes trash FOLDER    The ways to empty the Trash, as FOLDER/trash/trash-1.wav and so on
doma-tunes measure         What can be said about them without ears";

fn main() -> ExitCode {
    let words: Vec<String> = std::env::args().skip(1).collect();
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    let done = match words[..] {
        ["write", folder] => write(Path::new(folder)),
        ["rows", folder] => rows(Path::new(folder)),
        ["trash", folder] => papers(Path::new(folder)),
        ["measure"] => {
            table();
            Ok(())
        }
        _ => {
            eprintln!("{HELP}");
            return ExitCode::from(2);
        }
    };
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("doma-tunes: {error}");
            ExitCode::FAILURE
        }
    }
}

fn save(folder: &Path, set: &str, name: &str, sound: &Sound) -> io::Result<()> {
    let folder = folder.join(set);
    fs::create_dir_all(&folder)?;
    fs::write(folder.join(format!("{name}.wav")), wav::bytes(sound))
}

fn write(folder: &Path) -> io::Result<()> {
    for set in Set::ALL {
        for event in Event::ALL {
            save(folder, set.name(), event.name(), &sound(set, event))?;
        }
    }
    Ok(())
}

fn rows(folder: &Path) -> io::Result<()> {
    for set in Set::ALL {
        save(folder, set.name(), "all", &row(set))?;
    }
    Ok(())
}

fn papers(folder: &Path) -> io::Result<()> {
    for (i, which) in Paper::ALL.into_iter().enumerate() {
        save(folder, "trash", &format!("trash-{}", i + 1), &paper(which))?;
    }
    Ok(())
}

fn line(name: &str, make: impl Fn() -> Sound) {
    let begun = Instant::now();
    let sound = make();
    let took = begun.elapsed().as_micros();
    let whole = measure::Spectrum::new(&sound, 0.0, sound.seconds());
    let [first, last] = measure::ends(&sound);
    println!(
        "{:<13}{:>6.0}{:>7.1}{:>7.1}{:>7.1}{:>7.0}{:>7.0}{:>6.1}%{:>7.0}{:>7.0}{:>7.0}{:>7.2}{:>9}",
        name,
        sound.seconds() * 1000.0,
        measure::loudness(&sound),
        measure::loudness_on_a_laptop(&sound),
        20.0 * sound.peak().log10(),
        measure::click(&sound),
        measure::end(&sound),
        100.0 * whole.below(200.0),
        whole.middle(),
        first,
        last,
        whole.rough(),
        took
    );
}

fn table() {
    println!("At {RATE} Hz. Levels in dB, heights in Hz.");
    for set in Set::ALL {
        println!(
            "\n{:<13}{:>6}{:>7}{:>7}{:>7}{:>7}{:>7}{:>7}{:>7}{:>7}{:>7}{:>7}{:>8}",
            set.name(),
            "ms",
            "LUFS",
            "laptop",
            "peak",
            "click",
            "end",
            "<200",
            "middle",
            "first",
            "last",
            "rough",
            "µs"
        );
        for event in Event::ALL {
            line(event.name(), || sound(set, event));
        }
        let sounds = Event::ALL.map(|event| (event, measure::picture(&sound(set, event))));
        let mut pairs = Vec::new();
        for (i, (one, a)) in sounds.iter().enumerate() {
            for (two, b) in &sounds[i + 1..] {
                pairs.push((measure::alike(a, b), one.name(), two.name()));
            }
        }
        pairs.sort_by(|a, b| b.0.total_cmp(&a.0));
        for (alike, one, two) in pairs.iter().take(4) {
            println!("  alike {alike:.2}: {one} and {two}");
        }
    }
    println!("\nThe ways to empty the Trash");
    for which in Paper::ALL {
        line(&format!("{which:?}"), || paper(which));
    }
}
