//! Reads files as Explorer and the viewer do, and says how long it took:
//!
//!   cargo run -p doma-pictures --example read -- READER SIDE FILE… [--to FOLDER]
//!
//! With a SIDE of 0 it reads them whole. `--to` writes what came back as PNG.

use std::{path::PathBuf, time::Instant};

fn main() {
    let mut words = std::env::args().skip(1);
    let reader = PathBuf::from(words.next().expect("the program that reads"));
    let side: u32 = words
        .next()
        .and_then(|side| side.parse().ok())
        .expect("a side");
    doma_pictures::testing::read_with(reader, Vec::new());
    let words: Vec<String> = words.collect();
    let to = words.iter().position(|word| word == "--to");
    let folder = to.map(|at| PathBuf::from(&words[at + 1]));
    for file in &words[..to.unwrap_or(words.len())] {
        let file = PathBuf::from(file);
        let began = Instant::now();
        let read = match side {
            0 => doma_pictures::whole(&file, 64_000_000).map(|shown| {
                let level = shown.levels[0];
                let about = format!("{} x {}, moves: {}", shown.width, shown.height, shown.moves);
                (
                    about,
                    level.width,
                    level.height,
                    shown.pixels(&level).to_vec(),
                )
            }),
            side => doma_pictures::small(&file, side)
                .map(|small| (String::new(), small.width, small.height, small.pixels)),
        };
        let time = began.elapsed();
        let name = file.file_name().unwrap_or_default().to_string_lossy();
        match read {
            Err(problem) => println!("{time:>10.1?}  {name}: {problem}"),
            Ok((about, width, height, pixels)) => {
                println!("{time:>10.1?}  {name}: {width} x {height}  {about}");
                if let Some(folder) = &folder {
                    let picture = image::RgbaImage::from_raw(width, height, pixels.concat());
                    let saved = picture
                        .expect("all of it")
                        .save(folder.join(format!("{name}.png")));
                    saved.expect("a folder to write to");
                }
            }
        }
    }
}
