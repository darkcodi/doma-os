//! The names of Search's controls, as in the approved mock.

/// The layer, and the root of the tree.
pub const SEARCH: &str = "search";
pub const INPUT: &str = "search.input";
pub const RESULTS: &str = "search.results";
/// What is shown instead of results. Its value is `nothing` or `looking`.
pub const STATUS: &str = "search.status";
/// Says when files are still being found.
pub const HINT: &str = "search.hint";
pub const OPEN: &str = "search.open";
pub const CANCEL: &str = "search.cancel";
/// The x in the title.
pub const CLOSE: &str = "search.close";

/// `search.result.0` is the first one.
pub fn result(row: usize) -> String {
    format!("search.result.{row}")
}

/// In the menu of a file: where it is.
pub fn its_folder(row: usize) -> String {
    format!("search.open-its-folder.{row}")
}

/// The row that an ID belongs to.
pub fn row(id: &str) -> Option<usize> {
    id.strip_prefix("search.result.")?.parse().ok()
}
