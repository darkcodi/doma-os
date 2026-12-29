//! The promises of docs/DESIGN.md, "Software": everything in nixpkgs, well-known apps first, with a title and an icon.
//!
//! `data/packages-*.json` are recorded: some packages from the lists that nixpkgs published for two versions of
//! `nixos-26.11`, without the fields that nobody reads.

#![cfg(feature = "make")]

use doma_updates::Catalog;
use doma_updates::catalog::make::{
    Error, Listings, Made, Maker, Package, read_appstream, unpacked,
};
use doma_updates::catalog::{FILE, PICTURES, Renown};
use std::io::Write;
use std::path::Path;

const OLD: &str = include_str!("data/packages-old.json");
const NEW: &str = include_str!("data/packages-new.json");
const APPSTREAM: &str = include_str!("data/appstream.xml");
const OLD_REVISION: &str = "d33083e70a19ddc785e800fe616d5458c4651efb";
const NEW_REVISION: &str = "a70507a5bf7d2cf17e49402ec3da4471a4d2867d";

fn listings() -> Listings {
    let mut listings = Listings::new();
    read_appstream(APPSTREAM.as_bytes(), &mut listings).unwrap();
    listings
}

fn read_packages(list: impl std::io::Read) -> Result<Vec<Package>, Error> {
    let mut packages = Vec::new();
    let read = doma_updates::catalog::make::read_packages(list, &mut |p| packages.push(p));
    read.map(|()| packages)
}

fn made(mut maker: Maker, packages: Vec<Package>, revision: &str, time: i64) -> Made {
    packages.into_iter().for_each(|package| maker.add(package));
    maker.finish(revision, time).unwrap()
}

fn file(list: &str, revision: &str, time: i64) -> Vec<u8> {
    let packages = read_packages(list.as_bytes()).unwrap();
    made(Maker::new(listings()).unwrap(), packages, revision, time).file
}

fn catalog() -> Catalog {
    Catalog::from_bytes(file(NEW, NEW_REVISION, 1_797_992_934)).unwrap()
}

/// The names of the first results.
fn found(catalog: &Catalog, typed: &str, most: usize) -> Vec<String> {
    let places = catalog.search(typed).into_iter().take(most);
    places
        .map(|place| catalog.app(place).unwrap().name)
        .collect()
}

fn first(typed: &str) -> String {
    found(&catalog(), typed, 1).pop().unwrap_or_default()
}

#[test]
fn everything_is_there_by_its_name() {
    let catalog = catalog();
    let all: serde_json::Value = serde_json::from_str(NEW).unwrap();
    let all = all["packages"].as_object().unwrap();
    assert_eq!(catalog.count() as usize, all.len());
    for (name, package) in all {
        let place = catalog.place(name).unwrap_or_else(|| panic!("{name}"));
        let app = catalog.app(place).unwrap();
        assert_eq!(app.name, *name);
        assert_eq!(
            app.version.as_deref().unwrap_or(""),
            package["version"],
            "{name}"
        );
        assert_eq!(catalog.version(name), app.version.as_deref());
        assert_eq!(app.unfree, package["meta"]["unfree"], "{name}");
    }
    assert_eq!(catalog.revision(), NEW_REVISION);
    assert_eq!(catalog.time(), 1_797_992_934);
    for name in ["", "blende", "Blender", "zzz", "kate", "blender\0Blender"] {
        assert_eq!(catalog.place(name), None, "{name:?}");
    }
    assert_eq!(catalog.app(catalog.count()), None);
    assert_eq!(catalog.app(u32::MAX), None);
}

#[test]
fn well_known_apps_come_first_and_look_like_themselves() {
    let catalog = catalog();
    let known: Vec<_> = catalog
        .well_known()
        .map(|place| catalog.app(place).unwrap())
        .collect();
    assert_eq!(known[0].name, "firefox");
    assert!(known.len() > 20);
    assert!(
        known
            .iter()
            .all(|app| !app.title.is_empty() && !app.summary.is_empty())
    );
    assert!(known.iter().all(|app| app.renown == Renown::WellKnown));

    let blender = catalog.find("blender").unwrap();
    assert_eq!(blender.title, "Blender");
    assert_eq!(blender.summary, "3D modelling, animation and rendering");
    assert_eq!(
        blender.about.as_deref(),
        Some("Models, animation & film, in one window.")
    );
    assert_eq!(blender.maker.as_deref(), Some("Blender Foundation"));
    assert_eq!(blender.homepage.as_deref(), Some("https://www.blender.org"));
    assert_eq!(blender.icon.as_deref(), Some("blender"));
    assert_eq!(blender.has_window, Some(true));
    assert!(!blender.unfree);
    assert!(catalog.find("steam").unwrap().unfree);
    // Doma's own look has a picture for it, under a shorter name.
    assert_eq!(
        catalog.find("obs-studio").unwrap().icon.as_deref(),
        Some("obs")
    );
    assert_eq!(
        catalog.find("neovim").unwrap().program.as_deref(),
        Some("nvim")
    );
    assert_eq!(catalog.find("neovim").unwrap().has_window, Some(false));
    assert_eq!(catalog.find("koito").unwrap().has_window, None);
}

#[test]
fn an_app_describes_itself() {
    let catalog = catalog();
    let blobby = catalog.find("blobby").unwrap();
    assert_eq!(blobby.title, "Blobby Volley 2");
    assert_eq!(blobby.summary, "Volleyball for two blobs");
    assert_eq!(blobby.renown, Renown::App);
    assert_eq!(first("beach"), "blobby");
    assert!(
        !found(&catalog, "strand", 9).contains(&"blobby".into()),
        "another language"
    );
    // What nixpkgs says is enough for the rest.
    let hello = catalog.find("hello").unwrap();
    assert_eq!(
        (hello.title.as_str(), hello.renown),
        ("Hello", Renown::Program)
    );
    assert!(hello.summary.starts_with("Program that produces"));
    // The part for another app isn't the app.
    assert_eq!(catalog.find("ghostty").unwrap().title, "Ghostty");
}

#[test]
fn the_obvious_comes_first() {
    for (typed, name) in [
        ("bl", "blender"),
        ("BLEND", "blender"),
        ("browser", "firefox"),
        ("web browser", "firefox"),
        ("tor", "tor-browser"),
        ("email", "thunderbird"),
        ("1password", "_1password-gui"),
        ("java", "jdk"),
        ("firefox", "firefox"),
        ("office", "libreoffice"),
        ("excel", "libreoffice"),
        ("photoshop", "gimp"),
        ("image editor", "gimp"),
        ("code", "vscode"),
        ("vs code", "vscode"),
        ("chrome", "google-chrome"),
        ("obs", "obs-studio"),
        ("7zip", "p7zip"),
        ("node", "nodejs"),
        ("files", "nautilus"),
        ("terminal", "gnome-terminal"),
        ("term gho", "ghostty"),
        ("kate", "kdePackages.kate"),
        ("numpy", "python313Packages.numpy"),
        ("python313Packages.numpy", "python313Packages.numpy"),
        ("hello", "hello"),
        ("r", "R"),
        ("go", "go"),
        ("volley", "blobby"),
        ("uber box", "blackbox-terminal"),
        ("ÜBER", "blackbox-terminal"),
        ("  steam  ", "steam"),
        ("ssh", "openssh"),
    ] {
        assert_eq!(first(typed), name, "{typed:?}");
    }
}

/// With all well-known apps there, as in the real catalog. The recorded lists have only some of them.
#[test]
fn of_all_browsers_the_best_known_comes_first() {
    let known: toml::Table = include_str!("../data/well-known.toml").parse().unwrap();
    let mut maker = Maker::new(Listings::new()).unwrap();
    for app in known["apps"].as_array().unwrap() {
        maker.add(Package {
            name: app["name"].as_str().unwrap().into(),
            version: "1".into(),
            ..Package::default()
        });
    }
    let made = maker.finish(NEW_REVISION, 0).unwrap();
    let catalog = Catalog::from_bytes(made.file).unwrap();
    for typed in ["browser", "web", "internet"] {
        let place = catalog.search(typed)[0];
        assert_eq!(catalog.app(place).unwrap().name, "firefox", "{typed:?}");
    }
}

#[test]
fn one_slip_is_forgiven() {
    for (typed, name) in [
        ("blendr", "blender"),
        ("fierfox", "firefox"),
        ("fire fox", "firefox"),
        ("signla", "signal-desktop"),
        ("libreofice", "libreoffice"),
        ("liberoffcie", "libreoffice"),
    ] {
        assert_eq!(first(typed), name, "{typed:?}");
    }
    assert_eq!(first("qqqq"), "");
    assert_eq!(first("bln"), "", "too short to guess");
    let catalog = catalog();
    assert_eq!(catalog.meant("blendr").as_deref(), Some("blender"));
    assert_eq!(catalog.meant("Firefox").as_deref(), Some("firefox"));
    assert_eq!(catalog.meant("something-else"), None);
    assert_eq!(catalog.meant("ab"), None);
}

#[test]
fn whoever_offers_a_result_can_install_it() {
    let catalog = catalog();
    for (name, broken) in [("animeko", true), ("darwin.Csu", false)] {
        let app = catalog.find(name).unwrap_or_else(|| panic!("{name}"));
        assert_eq!(app.broken, broken);
        assert!(
            !found(&catalog, name, 9).contains(&name.to_owned()),
            "{name}"
        );
        assert!(!catalog.is_offered(catalog.place(name).unwrap()));
    }
    // It has a hole that nobody has fixed. The owner decides, so it is found and says so.
    assert!(catalog.find("koito").unwrap().insecure);
    assert_eq!(first("koito"), "koito");
}

#[test]
fn a_title_for_every_sentence() {
    let catalog = catalog();
    for (name, title) in [
        ("obs-studio", "OBS Studio"),
        ("kdePackages.kate", "Kate"),
        ("hello", "Hello"),
        ("not-in-nixpkgs", "Not-in-nixpkgs"),
        ("", ""),
    ] {
        assert_eq!(catalog.title(name), title);
    }
}

#[test]
fn nobody_hides_behind_a_title() {
    let catalog = catalog();
    let eve = catalog.find("hyprscratch").unwrap();
    assert_eq!(eve.title, "Firexof");
    let box_ = catalog.find("blackbox-terminal").unwrap();
    assert_eq!((box_.icon, box_.picture), (None, None));
    assert!(
        box_.homepage
            .is_none_or(|page| page.starts_with("https://"))
    );
    assert_eq!(box_.summary, "Tabs & panes");
}

#[test]
fn odd_packages_do_not_cost_the_others() {
    let packages = r#"{"more":{"x":[1,2]},"packages":{
        "one":{"version":"1\n2\u0000","meta":{"description":"  A\u202e b\n c.  ","homepage":["https://a.org/","x"]}},
        "two":{"version":7,"meta":{"description":null,"homepage":"file:///etc/passwd","mainProgram":"../../bin/sh"}},
        "three":{"meta":[]},
        "../four":{"version":"1","meta":{}},
        "one two":{"version":"1","meta":{}},
        "one":{"version":"9","meta":{}},
        "five":{"version":"1","meta":{"unfree":"yes","platforms":[{"a":1}],"description":{"a":["b"]},"broken":1.5}}
    },"version":"2"}"#;
    let packages = read_packages(packages.as_bytes()).unwrap();
    let made = made(Maker::new(Listings::new()).unwrap(), packages, "abc", 1);
    assert!(made.missing.contains(&"firefox".to_owned()));
    let catalog = Catalog::from_bytes(made.file).unwrap();
    assert_eq!(catalog.count(), 4);
    let one = catalog.find("one").unwrap();
    assert_eq!(
        (one.version.as_deref(), one.summary.as_str()),
        (Some("1 2"), "A b c")
    );
    assert_eq!(one.homepage.as_deref(), Some("https://a.org/"));
    let two = catalog.find("two").unwrap();
    assert_eq!((two.version, two.homepage, two.program), (None, None, None));
    assert!(!catalog.find("five").unwrap().unfree);
}

#[test]
fn another_version_of_the_list_is_refused() {
    let error = read_packages(r#"{"version":"3","packages":{}}"#.as_bytes()).unwrap_err();
    assert!(error.to_string().contains("version 3"), "{error}");
    assert!(read_packages(&b"{\"version\":\"2\",\"packages\":{\"a\""[..]).is_err());
    assert!(read_packages(&b"<html>"[..]).is_err());
}

#[test]
fn the_packed_list_is_read_as_it_arrives() {
    // `{"version":"2","packages":{}}`, packed as one uncompressed part, the way brotli allows it.
    let text = br#"{"version":"2","packages":{}}"#;
    let mut packed = Vec::new();
    // Window of 16 bits, then one uncompressed metablock, then the empty last one.
    let length = text.len() as u32 - 1;
    let bits: u32 = (length << 4) | (1 << 20);
    packed.extend(&bits.to_le_bytes()[..3]);
    packed.extend(text);
    packed.push(0x03);
    assert!(read_packages(unpacked(&packed[..])).unwrap().is_empty());
    assert!(
        read_packages(unpacked(&packed[..20])).is_err(),
        "broken off"
    );
    assert!(read_packages(unpacked(&b"no brotli at all"[..])).is_err());
}

#[test]
fn packed_appstream_data_is_read_too() {
    let mut packed = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    packed.write_all(APPSTREAM.as_bytes()).unwrap();
    let mut listings = Listings::new();
    read_appstream(&packed.finish().unwrap()[..], &mut listings).unwrap();
    assert_eq!(listings, self::listings());
    assert_eq!(listings["libreoffice"].picture, "libreoffice_all.png");
    assert!(listings["libreoffice"].words.contains("LibreOffice Writer"));
    assert!(read_appstream(&b"<components><component></oops>"[..], &mut listings).is_err());
}

#[test]
fn a_new_version_keeps_what_apps_say_about_themselves() {
    let old = Catalog::from_bytes(file(OLD, OLD_REVISION, 1)).unwrap();
    let packages = read_packages(NEW.as_bytes()).unwrap();
    let renewed =
        Catalog::from_bytes(made(Maker::after(&old).unwrap(), packages, NEW_REVISION, 2).file)
            .unwrap();
    let fresh = catalog();
    assert_eq!(renewed.revision(), NEW_REVISION);
    assert_eq!(renewed.count(), fresh.count());
    for place in 0..fresh.count() {
        assert_eq!(renewed.app(place), fresh.app(place));
    }
    assert_eq!(old.version("firefox"), Some("162.0.1"));
    assert_eq!(renewed.version("firefox"), Some("162.0.2"));
    for typed in ["beach", "7zip", "uber", "office", "writer"] {
        assert_eq!(renewed.search(typed), fresh.search(typed), "{typed}");
    }
}

#[test]
fn the_newest_file_counts_and_a_damaged_one_does_not() {
    let folder = tempfile::tempdir().unwrap();
    let (shipped, cache) = (folder.path().join("share"), folder.path().join("cache"));
    std::fs::create_dir_all(shipped.join(PICTURES)).unwrap();
    std::fs::create_dir_all(&cache).unwrap();
    assert!(Catalog::newest(&shipped, &cache).is_err());

    std::fs::write(shipped.join(FILE), file(OLD, OLD_REVISION, 1)).unwrap();
    let open = || Catalog::newest(&shipped, &cache).unwrap();
    assert_eq!(open().revision(), OLD_REVISION);
    let picture = open().find("blender").unwrap().picture;
    assert_eq!(
        picture,
        Some(shipped.join(PICTURES).join("blender_blender.png"))
    );

    let new = file(NEW, NEW_REVISION, 2);
    std::fs::write(cache.join(FILE), &new).unwrap();
    assert_eq!(open().revision(), NEW_REVISION);
    // The pictures are those of the build.
    let picture = open().find("blender").unwrap().picture;
    assert_eq!(
        picture,
        Some(shipped.join(PICTURES).join("blender_blender.png"))
    );

    std::fs::write(cache.join(FILE), &new[..new.len() - 1]).unwrap();
    assert_eq!(open().revision(), OLD_REVISION);
    std::fs::write(cache.join(FILE), file(OLD, NEW_REVISION, 0)).unwrap();
    assert_eq!(open().revision(), OLD_REVISION, "an older one");
}

#[test]
fn a_damaged_file_never_ends_the_program() {
    let good = file(NEW, NEW_REVISION, 2);
    for bytes in [&b""[..], b"doma-cat", &good[..100], &good[..good.len() / 2]] {
        assert!(Catalog::from_bytes(bytes.to_vec()).is_err());
    }
    let mut other = good.clone();
    other[8] = 9;
    let error = Catalog::from_bytes(other).unwrap_err().to_string();
    assert!(error.contains("another version of Doma"), "{error}");
    // One byte after the other is something else. Whatever still opens has to answer.
    for at in (0..good.len()).step_by(7) {
        for value in [0, 0xff] {
            let mut bytes = good.clone();
            bytes[at] = value;
            let Ok(catalog) = Catalog::from_bytes(bytes) else {
                continue;
            };
            catalog.search("bl");
            catalog.find("blender");
            catalog.title("firefox");
            catalog.app(at as u32 % 80);
        }
    }
}

#[test]
fn hostile_searches_do_no_harm() {
    let catalog = catalog();
    let long = "a".repeat(100_000);
    let many = "a ".repeat(50_000);
    for typed in [
        "",
        " ",
        "\0",
        "=",
        ".",
        "..",
        "💥",
        "\u{301}",
        "İ",
        "é\u{301}",
        &long,
        &many,
        "\u{202e}",
    ] {
        catalog.search(typed);
        catalog.meant(typed);
        catalog.title(typed);
    }
    assert!(catalog.search("").is_empty());
    // A mark inside the file is nothing to find.
    assert!(catalog.search("=chrome").is_empty());
}

#[test]
fn the_catalog_is_made_of_the_packages_that_doma_uses() {
    let read = |path: &str| {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join(path);
        let text = std::fs::read(path).ok()?;
        Some(serde_json::from_slice::<serde_json::Value>(&text).unwrap())
    };
    // A build of the package alone doesn't have them.
    let (Some(lock), Some(sources)) = (read("flake.lock"), read("nix/catalog/sources.json")) else {
        return;
    };
    let root = lock["root"].as_str().unwrap();
    let node = lock["nodes"][root]["inputs"]["nixpkgs"].as_str().unwrap();
    assert_eq!(
        sources["nixpkgs"]["revision"], lock["nodes"][node]["locked"]["rev"],
        "flake.lock has moved: run nix/catalog/update.sh"
    );
}

#[test]
fn the_apps_of_flathub_are_a_catalog_of_their_own() {
    let app = |id: &str, branch: &str, more: &str| {
        format!(
            "<component type=\"desktop-application\"><id>{id}</id><name>Paint &amp; More</name><name xml:lang=\"de\">Malen</name>\
             <summary>Draw</summary><summary xml:lang=\"de\">Zeichnen</summary><description><p>Draws a lot.</p></description>\
             <project_license>LicenseRef-proprietary</project_license><developer><name>Ada</name></developer>\
             <icon type=\"cached\" width=\"64\">{id}.png</icon><bundle type=\"flatpak\">app/{id}/x86_64/{branch}</bundle>{more}</component>"
        )
    };
    let release =
        "<releases><release version=\"3.1\" timestamp=\"1\"/><release version=\"3.0\"/></releases>";
    let data = format!(
        "<components>{}{}{}{}</components>",
        app("org.example.Paint", "stable", release),
        app("org.example.Next", "beta", release),
        // Its name ends up in commands and paths.
        app("--user/../x", "stable", ""),
        "<component type=\"runtime\"><id>org.example.Platform</id><name>Parts</name></component>",
    );
    let file = doma_updates::catalog::make::flathub(data.as_bytes(), 7).unwrap();
    let catalog = Catalog::from_bytes(file).unwrap();
    assert_eq!((catalog.count(), catalog.time()), (1, 7));
    let paint = catalog.find("org.example.Paint").unwrap();
    assert_eq!((&*paint.title, &*paint.summary), ("Paint & More", "Draw"));
    assert_eq!(paint.version.as_deref(), Some("3.1"));
    assert_eq!(paint.maker.as_deref(), Some("Ada"));
    assert!(paint.unfree);
    assert_eq!(
        (paint.about.as_deref(), paint.renown),
        (Some("Draws a lot."), Renown::App)
    );
    assert_eq!(catalog.search("paint"), [0]);
}
