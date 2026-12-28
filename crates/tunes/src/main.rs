//! Writes the sounds of Doma into a folder, for the package and for whoever wants to hear them.

use doma_tunes::{Event, RATE, Sound, measure, row, sound, wav};
use std::{fs, io, path::Path, process::ExitCode, time::Instant};

const HELP: &str = "\
doma-tunes write FOLDER    Every sound as FOLDER/EVENT.wav
doma-tunes row FILE        All sounds after each other, to listen to
doma-tunes measure         What can be said about them without ears";

fn main() -> ExitCode {
    let words: Vec<String> = std::env::args().skip(1).collect();
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    let done = match words[..] {
        ["write", folder] => write(Path::new(folder)),
        ["row", file] => fs::write(file, wav::bytes(&row())),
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

fn write(folder: &Path) -> io::Result<()> {
    fs::create_dir_all(folder)?;
    for event in Event::ALL {
        let file = folder.join(format!("{}.wav", event.name()));
        fs::write(file, wav::bytes(&sound(event)))?;
    }
    Ok(())
}

fn line(event: Event) -> Sound {
    let begun = Instant::now();
    let sound = sound(event);
    let took = begun.elapsed().as_micros();
    let whole = measure::Spectrum::new(&sound, 0.0, sound.seconds());
    let [first, last] = measure::ends(&sound);
    println!(
        "{:<13}{:>6.0}{:>7.1}{:>7.1}{:>7.1}{:>7.0}{:>7.0}{:>6.1}%{:>7.0}{:>7.0}{:>7.0}{:>7.2}{:>9}",
        event.name(),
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
    sound
}

fn table() {
    println!("At {RATE} Hz. Levels in dB, heights in Hz.\n");
    println!(
        "{:<13}{:>6}{:>7}{:>7}{:>7}{:>7}{:>7}{:>7}{:>7}{:>7}{:>7}{:>7}{:>8}",
        "",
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
    let sounds = Event::ALL.map(|event| (event, measure::picture(&line(event))));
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
