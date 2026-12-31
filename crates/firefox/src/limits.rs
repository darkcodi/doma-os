//! How much of everything is still read. Somebody else can have written these files: a website, an extension, or the owner of another
//! repository. **What is over a limit is [unknown](crate::Unknown) and never cut off.**

/// `firefox.toml`, in bytes.
pub const SETTINGS_FILE: usize = 1 << 20;
/// `firefox-bookmarks.toml`, in bytes. `crates/snapshot` refuses a larger one.
pub const BOOKMARKS_FILE: usize = 4 << 20;
/// Each JSON file of Firefox, and what a `mozlz4` says that it unpacks to.
pub const JSON: usize = 8 << 20;
/// `permissions.sqlite` and `content-prefs.sqlite`, each with what is beside it.
pub const SMALL_DATABASE: usize = 32 << 20;
/// Entries in one [part](crate::Part).
pub const ENTRIES: usize = 2000;
pub const BOOKMARKS: usize = 23_000;
/// So deep folders can lie in each other. Nobody has so many, and `serde_json` reads no more than 128 levels, three for each folder: in the
/// [memory](crate::look::Memory), and on the way to the program that reads Firefox's files and back.
pub const DEPTH: usize = 30;
/// Of a bookmark or a folder, in units of UTF-16. Firefox cuts it there, too.
pub const TITLE: usize = 4096;
pub const ADDRESS: usize = 2048;
/// Of an extension, an engine, a container, a keyword.
pub const NAME: usize = 200;
/// Of a tag, in units of UTF-16. Firefox takes no longer one.
pub const TAG: usize = 100;
/// Of buttons in one row, and of shortcuts of one extension.
pub const LIST: usize = 200;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bookmarks::{Folder, Item, Keyword, Mark, Tree};
    use crate::look::{Import, Memory, Plan, Refused, Seen, Step};

    /// `serde_json` writes any depth and reads only 128. A memory that can't be read again would be as good as none.
    #[test]
    fn the_deepest_tree_is_still_there_in_the_next_session() {
        let mut item = Item::Mark(Mark {
            tags: vec!["dev".into()],
            keywords: vec![Keyword::default()],
            ..Mark::default()
        });
        for _ in 0..DEPTH {
            item = Item::Folder(Folder {
                items: vec![item],
                ..Folder::default()
            });
        }
        let tree = Tree {
            menu: vec![item],
            ..Tree::default()
        };
        let step = Step {
            plan: Plan {
                bookmarks: Some(tree.clone()),
                ..Plan::default()
            },
            ..Step::default()
        };
        let import = Import {
            tree: tree.clone(),
            ..Import::default()
        };
        let seen = Seen {
            bookmarks: Some(tree.clone()),
            step: Some(step),
            import: Some(import),
            ..Seen::default()
        };
        let memory = Memory {
            agreed_bookmarks: Some(tree.clone()),
            refused: Some(Refused {
                bookmarks: Some(tree),
                ..Refused::default()
            }),
            seen: [("a.default".into(), seen)].into(),
            ..Memory::default()
        };
        let text = serde_json::to_vec(&memory).unwrap();
        let again: Result<Memory, _> = serde_json::from_slice(&text);
        assert!(again.is_ok_and(|again| again == memory));
    }
}
