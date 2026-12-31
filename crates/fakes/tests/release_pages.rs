//! Check the pictures, summary and installer links of each release page (docs/DEVELOPMENT.md, "Release pages").

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

/// Where a release page has its pictures from. It knows no addresses inside of the repository.
const ADDRESS: &str = "https://raw.githubusercontent.com/darkcodi/doma-os/main/";
const PICTURES: &str = "docs/images/releases";

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The version of each page, such as `v0.2.0`, and its text.
fn pages() -> Vec<(String, String)> {
    let files = fs::read_dir(root().join("docs/releases")).unwrap();
    let pages: Vec<_> = files
        .map(|file| {
            let file = file.unwrap().path();
            let version = file.file_stem().unwrap().to_str().unwrap().to_owned();
            (version, fs::read_to_string(&file).unwrap())
        })
        .collect();
    assert!(!pages.is_empty());
    pages
}

#[test]
fn the_pictures_of_a_release_page_are_there_and_small() {
    for (version, text) in pages() {
        let named: BTreeSet<String> = text
            .split(ADDRESS)
            .skip(1)
            .map(|rest| rest.split(['"', ')', ' ']).next().unwrap().to_owned())
            .collect();
        let folder = format!("{PICTURES}/{version}");
        let there: BTreeSet<String> = fs::read_dir(root().join(&folder))
            .unwrap()
            .map(|file| format!("{folder}/{}", file.unwrap().file_name().display()))
            .collect();
        assert_eq!(named, there, "the pictures on the page of {version}");
        for name in there {
            let size = fs::metadata(root().join(&name)).unwrap().len();
            assert!(size < 300_000, "{name} has {size} bytes");
        }
    }
}

#[test]
fn a_release_page_says_in_short_what_is_new() {
    // The page of the first version is older than this rule.
    for (version, text) in pages().iter().filter(|(version, _)| version != "v0.1.0") {
        let lines = in_short(text).unwrap_or_else(|| panic!("{version} has no \"In short\""));
        assert!((3..=5).contains(&lines.len()), "{version}: {lines:?}");
        for line in lines {
            assert!(line.chars().count() <= 80, "{version}: too long: {line}");
            assert!(line.ends_with('.'), "{version}: no sentence: {line}");
            let marks = ['*', '`', '[', ']', '<', '>', '_'];
            assert!(!line.contains(marks), "{version}: only words: {line}");
        }
    }
}

/// The list below the heading, up to the first line that is empty.
fn in_short(text: &str) -> Option<Vec<&str>> {
    let (_, below) = text.split_once("\n\n## In short\n\n")?;
    below
        .lines()
        .take_while(|line| !line.is_empty())
        .map(|line| line.strip_prefix("- "))
        .collect()
}

/// From 0.2.7 on, only x.y.0 has a new installer. In the 0.2 series the last one was 0.2.6.
fn installer(version: &str) -> String {
    let (series, patch) = version.rsplit_once('.').unwrap();
    let patch = if series == "v0.2" {
        patch.parse::<u32>().unwrap().min(6)
    } else {
        0
    };
    format!("{series}.{patch}")
}

#[test]
fn release_pages_link_to_the_installer_for_their_version() {
    for (version, text) in pages() {
        let page = format!("docs/releases/{}.md", installer(&version));
        assert!(root().join(&page).is_file(), "{version}: missing {page}");
        check_links(&version, &text).unwrap_or_else(|why| panic!("{version}: {why}"));
    }
}

fn check_links(version: &str, text: &str) -> Result<(), String> {
    let (_, below) = text.split_once("\n## Try it\n").ok_or("missing Try it")?;
    let section = below.split("\n## ").next().unwrap();
    let require = |path: &str| {
        let url = format!("https://github.com/darkcodi/doma-os/releases/{path}");
        if section.contains(&format!("]({url})")) {
            Ok(())
        } else {
            Err(format!("Try it needs a link to {url}"))
        }
    };
    if text.contains("/releases/latest/download/") {
        return Err("the latest release may have no installer".into());
    }
    let tag = installer(version);
    if tag != version {
        if text.contains(&format!("/releases/download/{version}/")) {
            return Err(format!("the installer belongs to {tag}"));
        }
        return require(&format!("tag/{tag}#try-it"));
    }

    let download = |file: &str| require(&format!("download/{version}/{file}"));
    download("doma.iso")?;
    download("doma.iso.sha256")?;
    download("try-doma.sh")?;
    // The Try Doma app first came with 0.2.3.
    if !matches!(version, "v0.1.0" | "v0.2.0" | "v0.2.1" | "v0.2.2") {
        let number = version.strip_prefix('v').unwrap();
        download(&format!("try-doma_{number}_amd64.deb"))?;
        download(&format!("Try-Doma-{number}-x86_64.AppImage"))?;
    }
    Ok(())
}

#[test]
fn patches_use_the_previous_installer_until_the_next_series() {
    let patch = "Update first.\n\n## Try it\n\n[Installer](https://github.com/darkcodi/doma-os/releases/tag/v0.2.6#try-it)";
    check_links("v0.2.7", patch).unwrap();
    check_links("v0.2.10", patch).unwrap();
    assert!(check_links("v0.3.1", patch).is_err());
    check_links("v0.3.1", &patch.replace("v0.2.6", "v0.3.0")).unwrap();
    for path in ["download/v0.2.7", "latest/download"] {
        let page = format!(
            "{patch}\n\n## Files\n\n[ISO](https://github.com/darkcodi/doma-os/releases/{path}/doma.iso)"
        );
        assert!(check_links("v0.2.7", &page).is_err());
    }
}

#[test]
fn a_new_series_needs_its_own_downloads() {
    let page = fs::read_to_string(root().join("docs/releases/v0.2.6.md")).unwrap();
    assert!(check_links("v0.3.0", &page).is_err());
    let next = page.replace("0.2.6", "0.3.0");
    check_links("v0.3.0", &next).unwrap();
    assert!(check_links("v0.3.0", &next.replace("doma.iso.sha256", "doma.iso")).is_err());
}
