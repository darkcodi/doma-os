//! Gives several files new names at once. Nothing is ever replaced, and names can go round among the files themselves.

use super::{Trouble, exists, fitting, free_name, rename_new};
use rustix::fs::{CWD, RenameFlags};
use rustix::io::Errno;
use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

/// From where, to where.
pub type Pair = (PathBuf, PathBuf);

/// `Harbor (1).jpg`, `Harbor (2).jpg` and so on, each with its own ending. Names that another file has are left out.
pub fn numbered(paths: &[PathBuf], name: &str) -> Vec<Pair> {
    let own: HashSet<&PathBuf> = paths.iter().collect();
    let ending = |path: &Path| {
        let name = path.file_name().map(OsStr::to_string_lossy);
        // What stands behind the dot of a folder is a part of its name.
        let name = name.filter(|_| !path.is_dir() || path.is_symlink());
        name.map_or_else(String::new, |name| crate::kinds::stem(&name).1.to_owned())
    };
    // The name that was typed is that of the first one, which may have its ending.
    let first = paths.first().map(|path| ending(path)).unwrap_or_default();
    let base = name.strip_suffix(first.as_str());
    let base = base.filter(|base| !base.is_empty()).unwrap_or(name);
    let mut number = 0;
    let named = paths.iter().map(|path| {
        let ending = ending(path);
        loop {
            number += 1;
            let after = format!(" ({number}){ending}");
            let beginning = fitting(base, 255 - after.len().min(200));
            let to = path.with_file_name(format!("{beginning}{after}"));
            if own.contains(&to) || !exists(&to) {
                return (path.clone(), to);
            }
        }
    });
    named.collect()
}

struct One {
    from: PathBuf,
    /// Where it is right now.
    now: PathBuf,
    to: PathBuf,
    over: bool,
}

/// Gives each of them its new name, and says which ones have it now, and why others don't.
pub fn rename_all(pairs: Vec<Pair>) -> (Vec<Pair>, Vec<(PathBuf, String)>) {
    let pairs = pairs.into_iter().filter(|(from, to)| from != to);
    let mut ones: Vec<One> = pairs
        .map(|(from, to)| One {
            now: from.clone(),
            from,
            to,
            over: false,
        })
        .collect();
    let mut places: HashMap<PathBuf, usize> = HashMap::new();
    let mut wants: HashMap<PathBuf, usize> = HashMap::new();
    for (at, one) in ones.iter().enumerate() {
        places.insert(one.now.clone(), at);
        wants.insert(one.to.clone(), at);
    }
    let is_free = |one: &One, places: &HashMap<PathBuf, usize>| !places.contains_key(&one.to);
    let mut ready: Vec<usize> = (0..ones.len())
        .rev()
        .filter(|at| is_free(&ones[*at], &places))
        .collect();
    let (mut done, mut left) = (Vec::new(), Vec::new());
    loop {
        // Whoever leaves a name makes room for the one that waits for it.
        while let Some(at) = ready.pop() {
            let one = &mut ones[at];
            one.over = true;
            match rename_new(&one.now, &one.to) {
                Ok(()) => {
                    places.remove(&one.now);
                    ready.extend(wants.get(&one.now).filter(|next| **next != at));
                    done.push((one.from.clone(), one.to.clone()));
                }
                Err(why) => left.push((one.from.clone(), Trouble::from(why).0)),
            }
        }
        let Some(at) = ones.iter().position(|one| !one.over) else {
            return (done, left);
        };
        // The rest go round in circles, or wait for one that has kept its name.
        let (now, to) = (ones[at].now.clone(), ones[at].to.clone());
        let other = places.get(&to).copied().filter(|other| !ones[*other].over);
        let swapped = match other {
            None => Err(Errno::EXIST),
            Some(_) => rustix::fs::renameat_with(CWD, &now, CWD, &to, RenameFlags::EXCHANGE),
        };
        match (swapped, other) {
            (Ok(()), Some(other)) => {
                ones[at].over = true;
                done.push((ones[at].from.clone(), to.clone()));
                places.remove(&to);
                places.insert(now.clone(), other);
                ones[other].now = now;
                if ones[other].now == ones[other].to {
                    ones[other].over = true;
                    done.push((ones[other].from.clone(), ones[other].to.clone()));
                }
            }
            // This drive can't swap two names, so one of them steps aside for a moment.
            (Err(Errno::INVAL | Errno::NOSYS | Errno::OPNOTSUPP), _)
                if let Some(aside) = step_aside(&now) =>
            {
                places.remove(&now);
                ready.extend(wants.get(&now));
                places.insert(aside.clone(), at);
                ones[at].now = aside;
            }
            (Err(why), _) => {
                ones[at].over = true;
                left.push((ones[at].from.clone(), Trouble::from(why).0));
            }
            (Ok(()), None) => unreachable!("nothing was swapped"),
        }
    }
}

fn step_aside(path: &Path) -> Option<PathBuf> {
    let aside = path.with_file_name(free_name(path.parent()?, path.file_name()?));
    rename_new(path, &aside).ok().map(|()| aside)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    /// A folder in which each file says what it was called at first.
    fn folder(names: &[&str]) -> (tempfile::TempDir, impl Fn(&str) -> PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        for name in names {
            fs::write(dir.path().join(name), name).unwrap();
        }
        let path = dir.path().to_owned();
        (dir, move |name: &str| path.join(name))
    }

    fn all(dir: &Path) -> Vec<String> {
        let files = fs::read_dir(dir).unwrap().flatten();
        let mut all: Vec<String> = files
            .map(|file| {
                let name = file.file_name().into_string().unwrap();
                format!("{name}: {}", fs::read_to_string(file.path()).unwrap())
            })
            .collect();
        all.sort();
        all
    }

    #[test]
    fn each_keeps_its_ending_and_names_that_are_taken_are_left_out() {
        let (dir, at) = folder(&["b.jpg", "a.png", "c", "Harbor (2).jpg", "Harbor (1).png"]);
        let paths = [at("b.jpg"), at("a.png"), at("c")];
        let (done, left) = rename_all(numbered(&paths, "Harbor.jpg"));
        assert_eq!((done.len(), left.len()), (3, 0));
        let names = [
            "Harbor (1).jpg: b.jpg",
            "Harbor (1).png: Harbor (1).png",
            "Harbor (2).jpg: Harbor (2).jpg",
            "Harbor (2).png: a.png",
            "Harbor (3): c",
        ];
        assert_eq!(all(dir.path()), names);
        // And back again.
        let back = done.into_iter().map(|(from, to)| (to, from)).collect();
        assert_eq!(rename_all(back).1, []);
        assert!(all(dir.path()).contains(&"a.png: a.png".to_owned()));
    }

    #[test]
    fn names_go_round_among_the_files_themselves() {
        let names = ["x (1).a", "x (2).a", "x (3).a", "other"];
        let (dir, at) = folder(&names);
        // The last one becomes the first, so every one of them wants the name of another.
        let paths = [at(names[2]), at(names[0]), at(names[1])];
        let (done, left) = rename_all(numbered(&paths, "x"));
        assert_eq!((done.len(), left.len()), (3, 0));
        let now = [
            "other: other",
            "x (1).a: x (3).a",
            "x (2).a: x (1).a",
            "x (3).a: x (2).a",
        ];
        assert_eq!(all(dir.path()), now);
        // A row in which each makes room for the next.
        let moved = [
            ("x (1).a", "x (2).a"),
            ("x (2).a", "x (3).a"),
            ("x (3).a", "x (4).a"),
        ];
        let moved = moved.map(|(from, to)| (at(from), at(to)));
        assert_eq!(rename_all(moved.to_vec()).0.len(), 3);
        assert!(all(dir.path()).contains(&"x (2).a: x (3).a".to_owned()));
    }

    #[test]
    fn what_came_meanwhile_is_never_replaced() {
        let (dir, at) = folder(&["a", "b", "new"]);
        let pairs = vec![(at("a"), at("new")), (at("b"), at("a"))];
        let (done, left) = rename_all(pairs);
        assert_eq!((done.len(), left.len()), (0, 2));
        assert_eq!(all(dir.path()), ["a: a", "b: b", "new: new"]);
    }
}
