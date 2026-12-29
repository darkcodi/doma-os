//! Newer versions from the real Flathub, with the real Flatpak. It downloads two runtimes of the app, which are some gigabytes on the disk:
//!
//! ```sh
//! DOMA_TEST_FLATPAK=/nix/store/…-flatpak-1.18.6 DOMA_TEST_APP=org.gnome.clocks DOMA_TEST_COMMIT=3acf5d86… \
//!     cargo test -p doma-updates --test flathub -- --ignored --nocapture
//! ```

#![cfg(feature = "updates")]

use doma_updates::flathub::{Flathub, Newest};
use std::collections::BTreeMap;
use std::os::unix::fs::symlink;
use std::path::Path;

fn runtimes(flathub: &Flathub) -> Vec<String> {
    let all = walkdir(&flathub.folder().join("runtime"), 3);
    let mut all: Vec<String> = all.into_iter().collect();
    all.sort();
    all
}

/// The folders this far below another one.
fn walkdir(folder: &Path, depth: usize) -> Vec<String> {
    let mut all = vec![(folder.to_owned(), String::new())];
    for _ in 0..depth {
        let below = all.iter().flat_map(|(folder, name)| {
            let folders = std::fs::read_dir(folder).into_iter().flatten().flatten();
            let folders = folders.filter(|one| one.file_type().is_ok_and(|kind| kind.is_dir()));
            folders
                .map(|one| {
                    let own = one.file_name().to_string_lossy().into_owned();
                    (one.path(), format!("{name}/{own}"))
                })
                .collect::<Vec<_>>()
        });
        all = below.collect();
    }
    all.into_iter().map(|(_, name)| name).collect()
}

#[tokio::test]
#[ignore = "needs Flatpak, the network and some gigabytes"]
async fn a_real_app_gets_newer_and_goes_back() {
    let var = |name| std::env::var(name).expect(name);
    let (app, old) = (var("DOMA_TEST_APP"), var("DOMA_TEST_COMMIT"));
    let home = tempfile::tempdir().unwrap();
    let flathub = Flathub::new(home.path());
    std::fs::create_dir_all(flathub.folder()).unwrap();
    symlink(var("DOMA_TEST_FLATPAK"), flathub.tool()).unwrap();
    let tell = |percent| eprint!("{percent}% ");

    flathub.get(&app, &old, tell).await.unwrap();
    eprintln!("\nThe old one is there: {:?}", runtimes(&flathub));
    let pinned = BTreeMap::from([
        (app.clone(), old.clone()),
        ("org.example.Nonesuch".into(), old.clone()),
    ]);
    let cache = home.path().join(".cache/doma");
    let begun = std::time::Instant::now();
    let newest = flathub.look(&pinned, &cache, Newest::default()).await;
    eprintln!(
        "After {:?}: {newest:#?}\n{:?}",
        begun.elapsed(),
        newest.notes()
    );
    assert_eq!(newest.gone, ["org.example.Nonesuch"]);
    let newer = &newest.list[0];

    flathub.fetch(&app, &newer.to, tell).await.unwrap();
    eprintln!("\nFetched");
    assert_eq!(flathub.there()[&app], old);
    let begun = std::time::Instant::now();
    flathub.get(&app, &newer.to, tell).await.unwrap();
    eprintln!("\nThe new one is there after {:?}", begun.elapsed());
    assert_eq!(flathub.there()[&app], newer.to);
    flathub.tidy().await;
    eprintln!("Cleared away: {:?}", runtimes(&flathub));

    flathub.get(&app, &old, tell).await.unwrap();
    assert_eq!(flathub.there()[&app], old);
}
