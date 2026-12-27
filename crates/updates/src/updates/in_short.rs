//! What is new in Doma, for people: a few lines from the page of a release, or the titles of commits. Strangers wrote them, so
//! they are cut to a size, and nothing in them is hidden.

use super::world::in_address;
use crate::catalog::make::clean;
use doma_bus::types::News;
use doma_profile::Origin;

/// More lines than that are no summary.
pub(super) const MOST: usize = 5;
/// The bytes of a line. A page keeps to 80 letters (docs/DEVELOPMENT.md, "In short"), and a title to 72.
const LINE: usize = 120;
const HEADING: &str = "## In short";

/// One line, as it can be shown.
pub(super) fn line(text: &str) -> String {
    clean(text, LINE)
}

/// The list below the heading **In short**. Empty if the page has none, such as that of the first release.
pub(super) fn lines(page: &str) -> Vec<String> {
    let mut below = page.lines().skip_while(|line| line.trim_end() != HEADING);
    below.next();
    below
        .skip_while(|line| line.trim().is_empty())
        .map_while(|text| Some(line(text.strip_prefix("- ")?)))
        .filter(|line| !line.is_empty())
        .take(MOST)
        .collect()
}

/// What the line about Doma in the list says, also in windows of an earlier Doma: `“Refuse import cycles” and 3 more.`
pub(super) fn sentence(news: &News) -> Option<String> {
    let first = news.lines.first()?;
    let more = news.more.map(|more| more + news.lines.len() as u64 - 1);
    Some(match more {
        Some(0) => format!("“{first}”"),
        Some(more) => format!("“{first}” and {more} more."),
        None => format!("“{first}” and more."),
    })
}

/// The address of a page in a repository. Only GitHub has pages that Doma knows.
pub(super) fn page(origin: &Origin, path: &str) -> Option<String> {
    let (owner, name) = origin.on_github()?;
    Some(format!(
        "https://github.com/{owner}/{name}/{}",
        in_address(path)
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_release_page_says_in_short_what_is_new() {
        let page = |version: &str| {
            let place = concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/releases");
            std::fs::read_to_string(format!("{place}/{version}.md")).unwrap()
        };
        let lines = lines(&page("v0.2.0"));
        assert_eq!(lines.len(), 5);
        assert_eq!(lines[1], "Doma has its own Terminal and Calculator now.");
        assert_eq!(super::lines(&page("v0.1.0")), [""; 0]);
    }

    #[test]
    fn a_page_of_a_stranger_is_cut_to_size() {
        let long = "word ".repeat(100);
        let page = format!(
            "Hi\r\n\r\n## In short\r\n\r\n- One\u{202e}\u{7}\u{1b}[31m thing.\r\n- {long}\n- \u{200b}\n{}\n- Not this.",
            "- More.\n".repeat(9)
        );
        let lines = lines(&page);
        assert_eq!(lines.len(), MOST);
        assert_eq!(lines[0], "One[31m thing.");
        assert!(
            lines[1].len() <= LINE + 3 && lines[1].ends_with('…'),
            "{}",
            lines[1]
        );
        assert_eq!(lines[2], "More.");
        for nothing in ["", "## In short", "## In short\n\nNo list.\n- Too late."] {
            assert_eq!(super::lines(nothing), [""; 0]);
        }
    }

    #[test]
    fn a_page_is_always_in_the_repository_that_doma_comes_from() {
        let page = |build: &str| page(&Origin::of(build), "releases/tag/v1.0 \"><x>");
        assert_eq!(
            page("https://github.com/ada/doma-os#next").as_deref(),
            Some("https://github.com/ada/doma-os/releases/tag/v1.0%20%22%3E%3Cx%3E")
        );
        assert_eq!(page("https://example.org/doma"), None);
    }
}
