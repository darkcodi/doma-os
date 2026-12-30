//! The links between the pages of the docs: the page is there, and so is the heading. Several people often write one page, and a
//! heading that somebody has changed looks like any other in a diff.

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

#[test]
fn every_link_in_the_docs_leads_somewhere() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut pages = vec![root.join("AGENTS.md"), root.join("README.md")];
    for folder in ["docs", "docs/releases", "design"] {
        let files = fs::read_dir(root.join(folder)).unwrap();
        pages.extend(files.map(|file| file.unwrap().path()));
    }
    pages.retain(|page| page.extension().is_some_and(|end| end == "md"));
    let mut headings = BTreeMap::new();
    let mut wrong = Vec::new();
    for page in pages {
        let text = fs::read_to_string(&page).unwrap();
        for (number, line) in prose(&text) {
            for link in links(&without_code(line)) {
                let (file, heading) = link.split_once('#').unwrap_or((link, ""));
                let file = match file {
                    "" => page.clone(),
                    file => page.with_file_name(file),
                };
                let is_right =
                    if heading.is_empty() || !file.extension().is_some_and(|end| end == "md") {
                        file.exists()
                    } else {
                        headings
                            .entry(file)
                            .or_insert_with_key(|file| anchors(file))
                            .contains(heading)
                    };
                if !is_right {
                    let page = page.strip_prefix(&root).unwrap().display();
                    wrong.push(format!("{page}:{number}: {link}"));
                }
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "these lead nowhere:\n{}",
        wrong.join("\n")
    );
}

/// The lines outside of blocks of code, with their numbers.
fn prose(text: &str) -> impl Iterator<Item = (usize, &str)> {
    let mut is_code = false;
    let lines = text.lines().enumerate().filter(move |(_, line)| {
        let is_fence = line.trim_start().starts_with("```");
        is_code ^= is_fence;
        !is_code && !is_fence
    });
    lines.map(|(at, line)| (at + 1, line))
}

/// What stands between two backticks is no link.
fn without_code(line: &str) -> String {
    let parts = line.split('`').enumerate();
    parts
        .filter(|(at, _)| at % 2 == 0)
        .map(|(_, part)| part)
        .collect()
}

/// The addresses in `[…](here)` and `<img src="here">` that lead to a file.
fn links(line: &str) -> impl Iterator<Item = &str> {
    let starts = ["](", "src=\""].into_iter();
    starts
        .flat_map(|start| line.split(start).skip(1))
        .filter_map(|rest| rest.split([')', '"', ' ']).next())
        .filter(|link| !link.is_empty() && !link.contains("://") && !link.starts_with("mailto:"))
}

/// The names that GitHub gives to the headings of a page.
fn anchors(page: &PathBuf) -> HashSet<String> {
    let text = fs::read_to_string(page).unwrap_or_default();
    let mut names = HashSet::new();
    for (_, line) in prose(&text) {
        let Some(heading) = line.strip_prefix('#') else {
            continue;
        };
        let heading = heading.trim_start_matches('#').trim();
        let name: String = heading
            .to_lowercase()
            .chars()
            .filter(|sign| sign.is_alphanumeric() || " -_".contains(*sign))
            .map(|sign| if sign == ' ' { '-' } else { sign })
            .collect();
        let mut own = name.clone();
        for again in 1.. {
            if names.insert(own.clone()) {
                break;
            }
            own = format!("{name}-{again}");
        }
    }
    names
}
