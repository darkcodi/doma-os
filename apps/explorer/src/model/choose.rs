//! **Copy to**, **Move to** and **Extract to**: a small window with the tree of folders, to choose one.

use super::*;

/// What happens in the folder that is chosen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Bring {
    Copy,
    Move,
    Extract,
}

impl Bring {
    pub fn words(self) -> &'static str {
        match self {
            Bring::Copy => "Copy",
            Bring::Move => "Move",
            Bring::Extract => "Extract",
        }
    }
}

/// The question where something goes.
#[derive(Debug, Clone, PartialEq)]
pub struct Choose {
    pub bring: Bring,
    pub paths: Vec<PathBuf>,
    /// The folder that is chosen.
    pub at: Place,
}

impl Choose {
    pub fn title(&self) -> String {
        format!("{} to", self.bring.words())
    }

    /// Whether files can go there.
    pub fn can_go(&self) -> bool {
        let Place::Folder(to) = &self.at else {
            return false;
        };
        // Not into themselves, and a move to where they are changes nothing.
        let inside = self.paths.iter().any(|path| is_in(to, path));
        let here = self.paths.iter().any(|path| path.parent() == Some(to));
        !inside && (self.bring != Bring::Move || !here)
    }
}

const KEY: &str = "choose";

impl Explorer {
    pub(super) fn choose_folder(&mut self, key: &str, bring: Bring) {
        let paths = self.chosen(key);
        let Some(at) = self.place(key).filter(|_| !paths.is_empty()) else {
            return;
        };
        self.windows.retain(|window| window.key != KEY);
        let mut open: BTreeSet<Place> = BTreeSet::new();
        let mut above = Some(at.clone());
        while let Some(place) = above {
            above = self.above(&place);
            open.insert(place);
        }
        self.frames.insert(
            KEY.into(),
            Frame {
                tree: true,
                open,
                ..Frame::default()
            },
        );
        self.windows.push(Window {
            key: KEY.into(),
            parent: Some(key.to_owned()),
            what: Show::Choose(Choose { bring, paths, at }),
        });
        self.look_into_branches(KEY);
    }

    /// A folder in the tree of this question was chosen.
    pub fn choose_node(&mut self, key: &str, node: &Node) {
        if let (Some(Show::Choose(choose)), Node::Place(place)) =
            (self.window_mut(key).map(|window| &mut window.what), node)
        {
            choose.at = place.clone();
        }
    }

    pub(super) fn click_choose(&mut self, key: &str, id: &str) {
        let Some(Show::Choose(choose)) = self.window(key).map(|window| &window.what) else {
            return;
        };
        match id {
            "choose.go" if choose.can_go() => {
                let choose = choose.clone();
                let parent = self.window(key).and_then(|window| window.parent.clone());
                self.close(key);
                let (Place::Folder(into), parent) = (choose.at, parent.as_deref()) else {
                    return;
                };
                match choose.bring {
                    Bring::Extract => {
                        for archive in choose.paths {
                            self.extract(archive, into.clone(), None, parent);
                        }
                    }
                    bring => {
                        self.bring_into(parent, choose.paths, into, bring == Bring::Copy);
                    }
                }
            }
            "choose.cancel" => self.close(key),
            _ => {}
        }
    }
}
