//! Check that a release page has only what is new: its pictures, its summary, and the image with its checksum (docs/DEVELOPMENT.md,
//! "Release pages").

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
    let mut named = BTreeSet::new();
    for (version, text) in pages() {
        let own = format!("{PICTURES}/{version}/");
        let mut has_own = false;
        for rest in text.split(ADDRESS).skip(1) {
            let name = rest.split(['"', ')', ' ']).next().unwrap();
            assert!(root().join(name).is_file(), "{version}: {name} is missing");
            has_own |= name.starts_with(&own);
            named.insert(name.to_owned());
        }
        assert!(has_own, "{version} has no picture of its own");
    }
    // A page can show an older version beside the new one, so the pages share what is there.
    for folder in fs::read_dir(root().join(PICTURES)).unwrap() {
        let folder = folder.unwrap().file_name().display().to_string();
        for file in fs::read_dir(root().join(PICTURES).join(&folder)).unwrap() {
            let file = file.unwrap();
            let name = format!("{PICTURES}/{folder}/{}", file.file_name().display());
            assert!(named.contains(&name), "{name} is on no page");
            let size = file.metadata().unwrap().len();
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

/// Stands for the SHA-256 of an image that isn't made yet. The page is in the source that the image is made from, so it can't know it.
const NO_SHA_YET: &str = "SHA256-OF-DOMA-ISO";
const RELEASES: &str = "https://github.com/darkcodi/doma-os/releases/";

/// The version whose image goes with this one. From 0.2.7 on, only x.y.0 has one. In the 0.2 series the last one is that of 0.2.5.
fn installer(version: &str) -> String {
    let (series, patch) = version.rsplit_once('.').unwrap();
    let patch = if series == "v0.2" {
        patch.parse::<u32>().unwrap().min(5)
    } else {
        0
    };
    format!("{series}.{patch}")
}

#[test]
fn a_release_page_has_only_what_is_new_and_the_image() {
    let number = |version: &str| -> Vec<u32> {
        let parts = version.trim_start_matches('v').split('.');
        parts.map(|part| part.parse().unwrap()).collect()
    };
    let pages = pages();
    let newest = pages.iter().map(|(version, _)| number(version)).max();
    let mut sums = BTreeSet::new();
    for (version, text) in &pages {
        let page = format!("docs/releases/{}.md", installer(version));
        assert!(root().join(&page).is_file(), "{version}: missing {page}");
        let is_newest = Some(number(version)) == newest;
        let sum = check_page(version, text, is_newest);
        if let Some(sum) = sum.unwrap_or_else(|why| panic!("{version}: {why}")) {
            assert!(sums.insert(sum), "{version}: the SHA-256 of another");
        }
    }
}

/// The SHA-256 of the image on this page, if it has one.
fn check_page(version: &str, text: &str, is_newest: bool) -> Result<Option<String>, String> {
    if !text.starts_with("# ") {
        return Err("the first line says what the version is about".into());
    }
    for old in [
        "\n## Update",
        "\n## Try it",
        "\n## Good to know",
        "<details>",
        "doma.iso.sha256",
        "programs.json",
        "try-doma",
        "Try-Doma",
        "/releases/latest",
    ] {
        if text.contains(old) {
            return Err(format!("no release page has {:?}", old.trim()));
        }
    }
    let (_, last) = text
        .split_once("\n## Download\n")
        .ok_or("missing Download")?;
    if last.contains("\n## ") {
        return Err("Download is the last part".into());
    }

    let files: Vec<&str> = text
        .split("/releases/download/")
        .skip(1)
        .map(|rest| rest.split([')', '"', ' ', '\n']).next().unwrap())
        .collect();
    let sums: Vec<&str> = text
        .split(|sign: char| !sign.is_ascii_alphanumeric() && sign != '-')
        .filter(|word| {
            let is_sum = word.len() == 64 && word.bytes().all(|b| b.is_ascii_hexdigit());
            is_sum || *word == NO_SHA_YET
        })
        .collect();
    let tag = installer(version);
    if tag != version {
        if !files.is_empty() || !sums.is_empty() || text.contains("sha256sum") {
            return Err(format!("the image belongs to {tag}"));
        }
        let link = format!("]({RELEASES}tag/{tag}#download)");
        return match last.contains(&link) {
            true => Ok(None),
            false => Err(format!("Download needs a link to {tag}")),
        };
    }

    let image = format!("{version}/doma.iso");
    if files != [image.as_str()] || !last.contains(&format!("]({RELEASES}download/{image})")) {
        return Err(format!(
            "the one file to download is {image}, not {files:?}"
        ));
    }
    for words in [
        "`sha256sum doma.iso`",
        "erases the whole disk",
        "/docs/INSTALLER.md)",
        "/docs/STATUS.md)",
    ] {
        if !last.contains(words) {
            return Err(format!("Download needs {words}"));
        }
    }
    match sums[..] {
        [NO_SHA_YET] if is_newest => Ok(None),
        [NO_SHA_YET] => Err("the image has a SHA-256 by now".into()),
        [sum] if last.contains(&format!("`{sum}`")) => Ok(Some(sum.into())),
        _ => Err(format!("Download has one SHA-256, not {sums:?}")),
    }
}

#[test]
fn a_patch_leads_to_the_image_of_its_series() {
    let link = |tag: &str| {
        format!("# New\n\n## Download\n\n[doma.iso]({RELEASES}tag/{tag}#download) of {tag}\n")
    };
    assert_eq!(check_page("v0.3.1", &link("v0.3.0"), true), Ok(None));
    assert_eq!(check_page("v0.3.10", &link("v0.3.0"), false), Ok(None));
    for tag in ["v0.2.5", "v0.3.1"] {
        assert!(check_page("v0.3.1", &link(tag), true).is_err(), "{tag}");
    }
    for more in [
        format!("[doma.iso]({RELEASES}download/v0.3.0/doma.iso)"),
        format!("[doma.iso]({RELEASES}latest/download/doma.iso)"),
        format!("Its SHA-256 has to be `{NO_SHA_YET}`."),
    ] {
        let page = format!("{}{more}\n", link("v0.3.0"));
        assert!(check_page("v0.3.1", &page, true).is_err(), "{more}");
    }
}

#[test]
fn a_page_with_an_image_has_nothing_beside_it() {
    let page = fs::read_to_string(root().join("docs/releases/v0.2.5.md")).unwrap();
    let sum = check_page("v0.2.5", &page, false).unwrap().unwrap();
    assert!(check_page("v0.4.0", &page, true).is_err());
    let next = page.replace("0.2.5", "0.4.0");
    assert_eq!(check_page("v0.4.0", &next, true), Ok(Some(sum.clone())));
    // Before the image is made, and only until the next version.
    let waits = next.replace(&sum, NO_SHA_YET);
    assert_eq!(check_page("v0.4.0", &waits, true), Ok(None));
    assert!(check_page("v0.4.0", &waits, false).is_err());
    for wrong in [
        next.replace(&sum, &sum[1..]),
        next.replace("sha256sum doma.iso", "md5sum doma.iso"),
        next.replace("erases the whole disk", "is quick"),
        format!("{next}\n## Update\n\nOpen Doma Update.\n"),
        format!("{next}\n## More\n\nA part below.\n"),
    ] {
        assert!(check_page("v0.4.0", &wrong, true).is_err());
    }
    for file in [
        "doma.iso.sha256",
        "doma_0.4.0_amd64.deb",
        "Doma-0.4.0-x86_64.AppImage",
        "start.sh",
        "programs.json",
    ] {
        let more = format!("{next}\n[more]({RELEASES}download/v0.4.0/{file})\n");
        assert!(check_page("v0.4.0", &more, true).is_err(), "{file}");
    }
}
