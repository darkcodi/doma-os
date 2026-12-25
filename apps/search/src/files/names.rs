//! Names and what they are in, packed tightly: twelve bytes for each, and one long text for all of them.

use super::Hit;
use crate::rank::{Fit, Fitting, Query, Scratch, file_points};
use std::collections::HashMap;

/// A file or folder. The home folder is 0, and a folder always comes before what is in it.
pub type Id = u32;

const FOLDER: u8 = 1;
const GONE: u8 = 2;

#[derive(Debug, Clone, Copy)]
struct Entry {
    parent: Id,
    /// Where its name is in the text.
    at: u32,
    len: u8,
    flags: u8,
}

#[derive(Debug)]
pub struct Names {
    text: String,
    entries: Vec<Entry>,
    gone: usize,
}

impl Names {
    pub fn new() -> Names {
        Names {
            text: String::new(),
            entries: vec![Entry {
                parent: 0,
                at: 0,
                len: 0,
                flags: FOLDER,
            }],
            gone: 0,
        }
    }

    pub fn len(&self) -> usize {
        self.entries.len() - self.gone
    }

    /// `None` if the name can't be a name.
    pub fn add(&mut self, parent: Id, name: &str, folder: bool) -> Option<Id> {
        let len = u8::try_from(name.len()).ok().filter(|len| *len > 0)?;
        let id = Id::try_from(self.entries.len()).ok()?;
        let at = u32::try_from(self.text.len()).ok()?;
        self.text.push_str(name);
        self.entries.push(Entry {
            parent,
            at,
            len,
            flags: if folder { FOLDER } else { 0 },
        });
        Some(id)
    }

    pub fn name(&self, id: Id) -> &str {
        let entry = &self.entries[id as usize];
        &self.text[entry.at as usize..entry.at as usize + entry.len as usize]
    }

    pub fn is_folder(&self, id: Id) -> bool {
        self.entries[id as usize].flags & FOLDER != 0
    }

    pub fn is_gone(&self, id: Id) -> bool {
        self.entries
            .get(id as usize)
            .is_none_or(|e| e.flags & GONE != 0)
    }

    /// The path below the home folder: `Projects/blocks.blend`.
    pub fn below_home(&self, id: Id) -> String {
        let mut names = Vec::new();
        let mut at = id;
        while at != 0 {
            names.push(self.name(at));
            at = self.entries[at as usize].parent;
        }
        names.reverse();
        names.join("/")
    }

    fn depth(&self, id: Id) -> usize {
        let mut depth = 0;
        let mut at = self.entries[id as usize].parent;
        while at != 0 {
            depth += 1;
            at = self.entries[at as usize].parent;
        }
        depth
    }

    /// Finds many names in one go through everything. Changes come in heaps, and one go each would take too long.
    pub fn find<V>(&self, wanted: &HashMap<(Id, String), V>) -> HashMap<(Id, String), Id> {
        let folders: std::collections::HashSet<Id> = wanted.keys().map(|(id, _)| *id).collect();
        self.all()
            .filter(|(_, entry)| folders.contains(&entry.parent))
            .filter_map(|(id, entry)| {
                let key = (entry.parent, self.name(id).to_string());
                wanted.contains_key(&key).then_some((key, id))
            })
            .collect()
    }

    /// What is in these folders, directly.
    pub fn children(&self, folders: &[Id]) -> HashMap<Id, HashMap<&str, bool>> {
        let mut found: HashMap<Id, HashMap<&str, bool>> =
            folders.iter().map(|id| (*id, HashMap::new())).collect();
        for (id, entry) in self.all() {
            if let Some(children) = found.get_mut(&entry.parent) {
                children.insert(self.name(id), self.is_folder(id));
            }
        }
        found
    }

    fn all(&self) -> impl Iterator<Item = (Id, &Entry)> {
        self.entries
            .iter()
            .enumerate()
            .skip(1)
            .filter(|(_, e)| e.flags & GONE == 0)
            .map(|(id, e)| (id as Id, e))
    }

    /// Removes these with everything in them. Folders in `emptied` stay, without what is in them.
    pub fn remove(&mut self, ids: &[Id], emptied: &[Id]) {
        if ids.is_empty() && emptied.is_empty() {
            return;
        }
        for id in ids {
            self.entries[*id as usize].flags |= GONE;
        }
        for at in 1..self.entries.len() {
            let parent = self.entries[at].parent;
            if self.entries[parent as usize].flags & GONE != 0 || emptied.contains(&parent) {
                self.entries[at].flags |= GONE;
            }
        }
        self.gone = self.entries.iter().filter(|e| e.flags & GONE != 0).count();
    }

    /// Whether giving back the memory of what is gone is worth the work.
    pub fn is_wasteful(&self) -> bool {
        self.gone > 4096 && self.gone * 4 > self.entries.len()
    }

    /// Gives back the memory of what is gone. Returns the new number of everything, by its old one.
    pub fn compact(&mut self) -> Vec<Option<Id>> {
        let mut moved: Vec<Option<Id>> = Vec::with_capacity(self.entries.len());
        let mut packed = Names::new();
        packed.entries.reserve_exact(self.len());
        moved.push(Some(0));
        for id in 1..self.entries.len() {
            let entry = self.entries[id];
            // A folder comes before what is in it, so its new number is known.
            let parent = moved[entry.parent as usize].filter(|_| entry.flags & GONE == 0);
            let folder = entry.flags & FOLDER != 0;
            moved.push(parent.and_then(|p| packed.add(p, self.name(id as Id), folder)));
        }
        packed.text.shrink_to_fit();
        *self = packed;
        moved
    }

    /// The names that fit, the best first.
    pub fn search(&self, query: &Query, most: usize, chosen: &HashMap<String, i32>) -> Vec<Hit> {
        let mut scratch = Scratch::default();
        let mut place = Scratch::default();
        let mut place_of = None;
        let mut fitting: Vec<(i32, Id)> = Vec::new();
        for (id, entry) in self.all() {
            let name = self.name(id);
            if !query.may_fit(name) {
                continue;
            }
            let fit = match query.fit_name(&mut scratch, name) {
                Fitting::Fits(fit) => fit,
                Fitting::No => continue,
                Fitting::Partly => {
                    // What is in one folder comes in a row, so its place is worked out once.
                    if place_of != Some(entry.parent) {
                        place_of = Some(entry.parent);
                        place.set(&self.below_home(entry.parent));
                    }
                    if !query.fits_place(&scratch, &place) {
                        continue;
                    }
                    Fit::Place
                }
            };
            fitting.push((self.points(id, fit, chosen), id));
        }
        let order = |a: &(i32, Id), b: &(i32, Id)| {
            b.0.cmp(&a.0)
                .then_with(|| self.is_folder(b.1).cmp(&self.is_folder(a.1)))
                .then_with(|| self.name(a.1).len().cmp(&self.name(b.1).len()))
                .then_with(|| self.name(a.1).cmp(self.name(b.1)))
                .then_with(|| self.below_home(a.1).cmp(&self.below_home(b.1)))
        };
        if fitting.len() > most && most > 0 {
            fitting.select_nth_unstable_by(most - 1, order);
            fitting.truncate(most);
        }
        fitting.sort_unstable_by(order);
        fitting
            .into_iter()
            .map(|(points, id)| Hit {
                path: format!("~/{}", self.below_home(id)),
                folder: self.is_folder(id),
                points,
            })
            .collect()
    }

    fn points(&self, id: Id, fit: Fit, chosen: &HashMap<String, i32>) -> i32 {
        let mut points = file_points(fit, self.depth(id), self.name(id));
        if !chosen.is_empty() {
            points += chosen
                .get(&format!("~/{}", self.below_home(id)))
                .copied()
                .unwrap_or(0);
        }
        points
    }

    #[cfg(test)]
    pub fn bytes(&self) -> usize {
        self.text.capacity() + self.entries.capacity() * std::mem::size_of::<Entry>()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mock() -> Names {
        let mut names = Names::new();
        let projects = names.add(0, "Projects", true).unwrap();
        names.add(0, "studio-notes.txt", false).unwrap();
        names.add(projects, "blocks.blend", false).unwrap();
        names.add(projects, "blueprints", true).unwrap();
        let film = names.add(projects, "film", true).unwrap();
        names.add(film, "robot.blend", false).unwrap();
        names.add(film, "shots", true).unwrap();
        names
    }

    fn search(names: &Names, typed: &str) -> Vec<String> {
        names
            .search(&Query::new(typed), 9, &HashMap::new())
            .into_iter()
            .map(|h| h.path)
            .collect()
    }

    #[test]
    fn the_files_of_the_mock_in_its_order() {
        assert_eq!(
            search(&mock(), "bl"),
            [
                "~/Projects/blueprints",
                "~/Projects/blocks.blend",
                "~/Projects/film/robot.blend"
            ]
        );
        assert_eq!(
            search(&mock(), "film robot"),
            ["~/Projects/film/robot.blend"]
        );
        assert_eq!(search(&mock(), "nothing"), [] as [&str; 0]);
    }

    #[test]
    fn a_chosen_file_comes_first() {
        let chosen = HashMap::from([("~/Projects/film/robot.blend".to_string(), 300)]);
        let hits = mock().search(&Query::new("bl"), 9, &chosen);
        assert_eq!(hits[0].name(), "robot.blend");
        assert!(!hits[0].folder);
    }

    #[test]
    fn what_is_in_a_folder_goes_with_it() {
        let mut names = mock();
        let wanted = HashMap::from([
            ((0, "Projects".to_string()), ()),
            ((0, "x".to_string()), ()),
        ]);
        let found = names.find(&wanted);
        assert_eq!(found.len(), 1);
        let projects = found[&(0, "Projects".to_string())];
        names.remove(&[projects], &[]);
        assert_eq!(names.len(), 2);
        assert_eq!(search(&names, "bl"), [] as [&str; 0]);
        let moved = names.compact();
        assert_eq!(moved.len(), 8);
        assert_eq!((names.len(), names.gone), (2, 0));
        assert_eq!(search(&names, "studio"), ["~/studio-notes.txt"]);
    }

    #[test]
    fn a_folder_can_be_emptied() {
        let mut names = mock();
        names.remove(&[], &[1]);
        assert_eq!(names.len(), 3);
        assert_eq!(search(&names, "proj"), ["~/Projects"]);
    }

    #[test]
    fn a_quarter_of_a_million_names_stay_small() {
        let mut names = Names::new();
        let mut folder = 0;
        for n in 0..250_000u32 {
            let is_folder = n % 12 == 0;
            let id = names
                .add(folder, &format!("some-name-{n}.txt"), is_folder)
                .unwrap();
            if is_folder {
                folder = if n % 36 == 0 { 0 } else { id };
            }
        }
        names.compact();
        assert!(names.bytes() < 8 << 20, "{} bytes", names.bytes());
        assert_eq!(search(&names, "some").len(), 9);
        assert_eq!(search(&names, "249999").len(), 1);
    }
}
