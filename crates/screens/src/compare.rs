//! What is different between two runs of a case, such as before and after a change: in the picture, in the controls
//! and in the profile (docs/TESTING.md, "Boot the exact change").

use crate::error::{Error, Result};
use crate::picture::{Picture, PictureDifference, Tolerance, compare_pictures, difference_picture};
use crate::profile::{ProfileChanges, ProfileFiles};
use crate::protocol::Node;
use crate::tree::{keyed, same_alone};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

/// A run keeps what it ended with in a folder of its own, under these names.
pub(crate) const LAST_PICTURE: &str = "pictures/last.png";
pub(crate) const LAST_TREE: &str = "trees/last.json";
pub(crate) const LAST_PROFILE: &str = "profile";

/// What isn't the same at the end of two runs.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct RunDifference {
    pub picture: Option<PictureDifference>,
    /// The later picture with the differences marked.
    pub marked: Option<PathBuf>,
    pub controls: Vec<ControlDifference>,
    pub profile: ProfileChanges,
}

/// One control that isn't the same. `None`: it isn't there.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct ControlDifference {
    pub before: Option<Node>,
    pub after: Option<Node>,
}

impl RunDifference {
    /// Whether both runs ended the same way.
    pub fn is_empty(&self) -> bool {
        self.picture.is_none()
            && self.controls.is_empty()
            && self.profile == ProfileChanges::default()
    }
}

/// Compares two trees control by control.
pub fn compare_trees(before: &Node, after: &Node) -> Vec<ControlDifference> {
    let (old, new) = (keyed(before), keyed(after));
    let mut found = Vec::new();
    for (key, node) in &old {
        match new.get(key) {
            Some(now) if same_alone(node, now) => {}
            now => found.push(ControlDifference {
                before: Some(node.alone()),
                after: now.map(|now| now.alone()),
            }),
        }
    }
    for (key, node) in &new {
        if !old.contains_key(key) {
            found.push(ControlDifference {
                before: None,
                after: Some(node.alone()),
            });
        }
    }
    found
}

/// Compares what two runs ended with. `before` and `after` are the folders of one case in each, `marked` is where a
/// picture of the differences goes.
pub fn compare_runs(before: &Path, after: &Path, marked: Option<&Path>) -> Result<RunDifference> {
    let tree = |folder: &Path| -> Result<Node> {
        let path = folder.join(LAST_TREE);
        let text = fs::read_to_string(&path).map_err(Error::reading(&path))?;
        serde_json::from_str(&text)
            .map_err(|e| Error::refused(format!("{} can't be read: {e}.", path.display())))
    };
    let (old, new) = (
        Picture::load(&before.join(LAST_PICTURE))?,
        Picture::load(&after.join(LAST_PICTURE))?,
    );
    let exact = Tolerance::default();
    let picture = compare_pictures(&old, &new, &exact);
    let marked = match (&picture, marked) {
        (Some(_), Some(path)) => {
            difference_picture(&old, &new, &exact).save(path)?;
            Some(path.to_owned())
        }
        _ => None,
    };
    let profile = |folder: &Path| ProfileFiles::read_in(folder, Path::new(LAST_PROFILE));
    Ok(RunDifference {
        picture,
        marked,
        controls: compare_trees(&tree(before)?, &tree(after)?),
        profile: profile(before)?.changes(&profile(after)?)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::{control, folder};

    #[test]
    fn controls_that_came_went_and_changed() {
        let mut before = control("w", "window", "Home", 0.0, 0.0, 300.0, 300.0);
        before.children = vec![
            folder("Sample", 0),
            control("a", "button", "Old", 0.0, 0.0, 1.0, 1.0),
        ];
        let mut after = before.clone();
        after.children[0].selected = true;
        after.children[1] = control("b", "button", "New", 0.0, 0.0, 1.0, 1.0);
        let found = compare_trees(&before, &after);
        assert_eq!(found.len(), 3);
        let count = |f: fn(&ControlDifference) -> bool| found.iter().filter(|d| f(d)).count();
        assert_eq!(count(|d| d.before.is_none()), 1);
        assert_eq!(count(|d| d.after.is_none()), 1);
        assert!(compare_trees(&before, &before).is_empty());
    }
}
