//! Saves the pictures of the lock screen and says how long each took: `cargo run --release -p doma-lock --example scenes -- FOLDER`.
use doma_lock::scene::{self, Moment};
use doma_profile::Scene;
use std::time::Instant;

fn main() {
    let folder = std::path::PathBuf::from(std::env::args().nth(1).expect("a folder"));
    std::fs::create_dir_all(&folder).unwrap();
    let approved = |hour: u32, minute: u32, awake: f64| Moment {
        hour: f64::from(hour) + f64::from(minute) / 60.0,
        awake,
        minute: None,
        sun: (6.0, 19.6),
        winter: false,
        aside: 0,
        back: false,
        lit: 0,
    };
    for (name, shows, now) in [
        ("street", Scene::DomaStreet, approved(22, 10, 0.55)),
        ("village", Scene::Village, approved(13, 20, 0.5)),
        ("village-night", Scene::Village, approved(22, 10, 0.55)),
        (
            "village-winter",
            Scene::Village,
            Moment {
                winter: true,
                ..approved(13, 20, 0.3)
            },
        ),
        ("lighthouse", Scene::Lighthouse, approved(22, 10, 0.55)),
    ] {
        for (width, height) in [(1920, 1080), (5120, 2160), (330, 186), (1080, 1920)] {
            scene::paint(shows, width, height, &now);
            let started = Instant::now();
            for _ in 0..3 {
                scene::paint(shows, width, height, &now);
            }
            let whole = started.elapsed() / 3;
            let part = scene::yours(shows, width, height, &now).unwrap();
            let typed = now.with_letters(3);
            let started = Instant::now();
            for _ in 0..3 {
                scene::paint_part(shows, width, height, &typed, part);
            }
            let lights = started.elapsed() / 3;
            println!("{name} {width}x{height}: {whole:.1?}, only the lights {lights:.1?}");
        }
        for (width, height, more) in [(1920, 1080, ""), (1080, 1920, "-high")] {
            let picture = scene::paint(shows, width, height, &now).unwrap();
            doma_toolkit::write_png(&picture, folder.join(format!("{name}{more}.png"))).unwrap();
            let picture = scene::paint(shows, width, height, &now.with_letters(3)).unwrap();
            doma_toolkit::write_png(&picture, folder.join(format!("{name}{more}-3.png"))).unwrap();
        }
    }
}
