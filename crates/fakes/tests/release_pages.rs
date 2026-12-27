//! The pages of releases in `docs/releases` (docs/DEVELOPMENT.md, "Release pages"): their pictures are there, and a program finds
//! the lines about what is new.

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
