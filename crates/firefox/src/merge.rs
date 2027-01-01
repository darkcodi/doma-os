//! Puts together what two sides have made of the same bookmarks: Firefox and the profile, or two computers.
//!
//! - What one side has added is there. What one side has removed is gone, unless the other one has changed it.
//! - What one side has renamed or moved is renamed or moved.
//! - If both have given a bookmark another title or address, both are there. **Nothing is lost,** and a person can remove one of them.
//! - A folder stays as long as something is in it.
//! - Without a common base, everything of both sides is there, and what both have is there once.
//!
//! Bookmarks have no names of their own in the profile, so the first thing is to find out which is which: by the address, the title and the folder.

use crate::bookmarks::{Folder, Item, Keyword, Mark, Root, Tree};
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, VecDeque};

/// `ours` and `theirs` come from `base`. All of them have to be [tidy](Tree::tidy). If both have done something else to the same folder, or to the
/// order of the same items, `theirs` counts.
pub fn merge(base: &Tree, ours: &Tree, theirs: &Tree) -> Tree {
    if theirs.is_like(base) || ours.is_like(theirs) {
        return ours.clone();
    }
    if ours.is_like(base) {
        return theirs.clone();
    }
    let flat = [Flat::of(base), Flat::of(ours), Flat::of(theirs)];
    let [base, ours, theirs] = &flat;
    let mut all = Merged::new(base, ours, theirs);
    all.decide();
    all.break_circles();
    let mut tree = all.tree();
    tree.tidy();
    tree
}

/// Gives each bookmark and each folder without a date the one that it has in the other tree. The profile has no dates, and an import would make all of
/// them new.
pub fn with_dates(tree: &mut Tree, from: &Tree) {
    let (new, old) = (Flat::of(tree), Flat::of(from));
    let of = matches(&old, &new, None);
    let dates: Vec<i64> = of
        .iter()
        .map(|at| at.map_or(0, |at| old.nodes[at].added()))
        .collect();
    fn give(items: &mut [Item], dates: &mut impl Iterator<Item = i64>) {
        for item in items {
            let date = dates.next().unwrap_or_default();
            match item {
                Item::Mark(mark) if mark.added == 0 => mark.added = date,
                Item::Folder(folder) => {
                    if folder.added == 0 {
                        folder.added = date;
                    }
                    give(&mut folder.items, dates);
                }
                _ => {}
            }
        }
    }
    let mut dates = dates.into_iter().skip(Root::ALL.len());
    for root in Root::ALL {
        give(tree.root_mut(root), &mut dates);
    }
}

#[derive(Debug, Clone, Copy)]
enum What<'t> {
    Root,
    Folder(&'t Folder),
    Mark(&'t Mark),
    Line,
}

struct Node<'t> {
    what: What<'t>,
    parent: usize,
}

impl Node<'_> {
    fn added(&self) -> i64 {
        match self.what {
            What::Folder(folder) => folder.added,
            What::Mark(mark) => mark.added,
            What::Root | What::Line => 0,
        }
    }
}

/// A tree as a list. The three roots come first, then everything in the order in which it is read, so a folder is always before what is in it.
struct Flat<'t> {
    nodes: Vec<Node<'t>>,
    inside: Vec<Vec<usize>>,
}

impl<'t> Flat<'t> {
    fn of(tree: &'t Tree) -> Flat<'t> {
        fn walk<'t>(flat: &mut Flat<'t>, parent: usize, items: &'t [Item]) {
            for item in items {
                let what = match item {
                    Item::Mark(mark) => What::Mark(mark),
                    Item::Folder(folder) => What::Folder(folder),
                    Item::Line => What::Line,
                };
                let at = flat.push(what, parent);
                if let Item::Folder(folder) = item {
                    walk(flat, at, &folder.items);
                }
            }
        }
        let mut flat = Flat {
            nodes: Vec::new(),
            inside: Vec::new(),
        };
        for at in 0..Root::ALL.len() {
            flat.nodes.push(Node {
                what: What::Root,
                parent: at,
            });
            flat.inside.push(Vec::new());
        }
        for (at, root) in Root::ALL.into_iter().enumerate() {
            walk(&mut flat, at, tree.root(root));
        }
        flat
    }

    fn push(&mut self, what: What<'t>, parent: usize) -> usize {
        let at = self.nodes.len();
        self.nodes.push(Node { what, parent });
        self.inside.push(Vec::new());
        self.inside[parent].push(at);
        at
    }

    fn mark(&self, at: usize) -> Option<&'t Mark> {
        match self.nodes[at].what {
            What::Mark(mark) => Some(mark),
            _ => None,
        }
    }

    fn title(&self, at: usize) -> Option<&'t str> {
        match self.nodes[at].what {
            What::Folder(folder) => Some(&folder.title),
            _ => None,
        }
    }

    /// The bookmark or folder before each line, because a line itself looks like all others.
    fn before_lines(&self) -> BTreeMap<usize, Option<usize>> {
        let mut found = BTreeMap::new();
        for items in &self.inside {
            let mut last = None;
            for at in items {
                match self.nodes[*at].what {
                    What::Line => _ = found.insert(*at, last),
                    _ => last = Some(*at),
                }
            }
        }
        found
    }
}

/// What a person knows a bookmark by.
fn name(mark: &Mark) -> (&str, &str) {
    (&mark.url, &mark.title)
}

/// Pairs that are found one after the other: for each new node, which old one it was.
struct Pairs {
    of: Vec<Option<usize>>,
    is_taken: Vec<bool>,
    /// It was none, so nobody has to look for one.
    is_new: Vec<bool>,
}

impl Pairs {
    fn new(old: usize, new: usize) -> Pairs {
        Pairs {
            of: vec![None; new],
            is_taken: vec![false; old],
            is_new: vec![false; new],
        }
    }

    fn pair(&mut self, new: usize, old: usize) {
        self.of[new] = Some(old);
        self.is_taken[old] = true;
    }

    /// Pairs all nodes with the same key, the first one with the first one. `None`: this node takes no part.
    fn pass<K: Ord>(
        &mut self,
        old: impl Fn(usize) -> Option<K>,
        new: impl Fn(&Pairs, usize) -> Option<K>,
    ) {
        let mut there: BTreeMap<K, VecDeque<usize>> = BTreeMap::new();
        for at in (0..self.is_taken.len()).filter(|at| !self.is_taken[*at]) {
            if let Some(key) = old(at) {
                there.entry(key).or_default().push_back(at);
            }
        }
        // From the top, so the folder of each node has been looked at before.
        for at in 0..self.of.len() {
            if self.of[at].is_none()
                && !self.is_new[at]
                && let Some(key) = new(self, at)
                && let Some(found) = there.get_mut(&key).and_then(VecDeque::pop_front)
            {
                self.pair(at, found);
            }
        }
    }
}

/// The other side, and which node of the old tree each of its nodes was.
type Guide<'a, 't> = (&'a Flat<'t>, &'a [Option<usize>]);

/// What stands in the same folder on both sides now is the same one on both, whatever it was before. Without this, two bookmarks with the same
/// address get mixed up if both sides are put together once more.
fn follow(pairs: &mut Pairs, new: &Flat, (guide, was): Guide) {
    // A folder that wasn't there before has only its path.
    fn paths(flat: &Flat, of: &[Option<usize>]) -> Vec<(Option<usize>, String)> {
        let mut paths: Vec<(Option<usize>, String)> = Vec::new();
        for (at, node) in flat.nodes.iter().enumerate() {
            let path = match (of[at], flat.title(at)) {
                (None, Some(title)) => {
                    let (above, path) = &paths[node.parent];
                    format!("{above:?}{path}/{title}")
                }
                _ => String::new(),
            };
            paths.push((of[at], path));
        }
        paths
    }
    let (here, theirs) = (paths(new, &pairs.of), paths(guide, was));
    let mut there: BTreeMap<_, VecDeque<Option<usize>>> = BTreeMap::new();
    for (at, node) in guide.nodes.iter().enumerate() {
        let is_open = was[at].is_none_or(|old| !pairs.is_taken[old]);
        if let Some(mark) = guide.mark(at).filter(|_| is_open) {
            let key = (&theirs[node.parent], name(mark));
            there.entry(key).or_default().push_back(was[at]);
        }
    }
    for (at, node) in new.nodes.iter().enumerate() {
        if pairs.of[at].is_none()
            && let Some(mark) = new.mark(at)
            && let Some(found) = there.get_mut(&(&here[node.parent], name(mark)))
            && let Some(was) = found.pop_front()
        {
            match was {
                Some(old) => pairs.pair(at, old),
                None => pairs.is_new[at] = true,
            }
        }
    }
}

/// Which node of the old tree each node of the new one was. The surest pairs come first.
fn matches(old: &Flat, new: &Flat, guide: Option<Guide>) -> Vec<Option<usize>> {
    let mut pairs = Pairs::new(old.nodes.len(), new.nodes.len());
    for root in 0..Root::ALL.len() {
        pairs.pair(root, root);
    }
    let parent = |at: usize| old.nodes[at].parent;
    let was_in = |pairs: &Pairs, at: usize| pairs.of[new.nodes[at].parent];
    let same_name = |pairs: &mut Pairs| {
        pairs.pass(
            |at| Some((parent(at), old.title(at)?)),
            |pairs, at| Some((was_in(pairs, at)?, new.title(at)?)),
        );
    };
    same_name(&mut pairs);
    renamed_folders(old, new, &mut pairs);
    same_name(&mut pairs);

    fn content(mark: &Mark) -> (&str, &str, &[String], &[Keyword]) {
        (&mark.url, &mark.title, &mark.tags, &mark.keywords)
    }
    let (one, other) = (|at| old.mark(at), |at| new.mark(at));
    pairs.pass(
        |at| Some((parent(at), content(one(at)?))),
        |pairs, at| Some((was_in(pairs, at)?, content(other(at)?))),
    );
    pairs.pass(
        |at| Some((parent(at), name(one(at)?))),
        |pairs, at| Some((was_in(pairs, at)?, name(other(at)?))),
    );
    if let Some(guide) = guide {
        follow(&mut pairs, new, guide);
    }
    pairs.pass(
        |at| Some((parent(at), &one(at)?.url)),
        |pairs, at| Some((was_in(pairs, at)?, &other(at)?.url)),
    );
    pairs.pass(|at| Some(name(one(at)?)), |_, at| Some(name(other(at)?)));
    pairs.pass(|at| Some(&one(at)?.url), |_, at| Some(&other(at)?.url));
    // Many can have no title.
    fn title(mark: &Mark) -> Option<&str> {
        Some(mark.title.as_str()).filter(|title| !title.is_empty())
    }
    pairs.pass(
        |at| Some((parent(at), title(one(at)?)?)),
        |pairs, at| Some((was_in(pairs, at)?, title(other(at)?)?)),
    );

    let (old_lines, new_lines) = (old.before_lines(), new.before_lines());
    pairs.pass(
        |at| Some((parent(at), *old_lines.get(&at)?)),
        |pairs, at| {
            let before = match new_lines.get(&at)? {
                Some(before) => Some(pairs.of[*before]?),
                None => None,
            };
            Some((was_in(pairs, at)?, before))
        },
    );
    pairs.pass(
        |at| old_lines.get(&at).map(|_| parent(at)),
        |pairs, at| new_lines.get(&at).and_then(|_| was_in(pairs, at)),
    );
    pairs.of
}

/// A folder with another name or in another place is still the same one if at least half of the bookmarks that were in it are in it now.
fn renamed_folders(old: &Flat, new: &Flat, pairs: &mut Pairs) {
    let mut there: BTreeMap<(&str, &str), VecDeque<usize>> = BTreeMap::new();
    let mut were: BTreeMap<usize, usize> = BTreeMap::new();
    for (at, node) in old.nodes.iter().enumerate() {
        if let What::Mark(mark) = node.what
            && !pairs.is_taken[node.parent]
        {
            there.entry(name(mark)).or_default().push_back(at);
            *were.entry(node.parent).or_default() += 1;
        }
    }
    // By the new folder and the old one.
    let mut votes: BTreeMap<(usize, usize), usize> = BTreeMap::new();
    for node in &new.nodes {
        if let What::Mark(mark) = node.what
            && pairs.of[node.parent].is_none()
            && let Some(at) = there.get_mut(&name(mark)).and_then(VecDeque::pop_front)
        {
            *votes
                .entry((node.parent, old.nodes[at].parent))
                .or_default() += 1;
        }
    }
    let mut votes: Vec<_> = votes.into_iter().collect();
    votes.sort_by_key(|(_, count)| Reverse(*count));
    for ((folder, was), count) in votes {
        let is_enough = count * 2 >= were[&was] || new.title(folder) == old.title(was);
        if is_enough && pairs.of[folder].is_none() && !pairs.is_taken[was] {
            pairs.pair(folder, was);
        }
    }
}

/// One node of the result.
#[derive(Debug, Clone)]
struct Made {
    item: Item,
    parent: usize,
    is_there: bool,
}

struct Merged<'t> {
    base: &'t Flat<'t>,
    /// Ours and theirs.
    sides: [&'t Flat<'t>; 2],
    /// For each node of a side, its number in `made`. The first numbers are those of `base`.
    number: [Vec<usize>; 2],
    made: Vec<Made>,
    /// A bookmark that both have changed, and the second one that comes of it.
    twins: BTreeMap<usize, usize>,
}

impl<'t> Merged<'t> {
    fn new(base: &'t Flat<'t>, ours: &'t Flat<'t>, theirs: &'t Flat<'t>) -> Merged<'t> {
        let was = matches(base, theirs, None);
        let of = [matches(base, ours, Some((theirs, &was))), was];
        let mut count = base.nodes.len();
        let mut fresh = || {
            count += 1;
            count - 1
        };
        let own: Vec<usize> = of[0]
            .iter()
            .map(|at| at.unwrap_or_else(&mut fresh))
            .collect();
        // What both have added is one thing.
        let is_new = |side: usize, at: usize| of[side][at].is_none();
        let mut pairs = Pairs::new(ours.nodes.len(), theirs.nodes.len());
        pairs.is_taken = (0..ours.nodes.len()).map(|at| !is_new(0, at)).collect();
        let number = |pairs: &Pairs, at: usize| {
            let same = pairs.of[at].map(|at| own[at]);
            same.or(of[1][at])
        };
        let folder = |pairs: &Pairs, at: usize| number(pairs, theirs.nodes[at].parent);
        let mine = |at: usize| own[ours.nodes[at].parent];
        let new = |at: usize| is_new(1, at).then_some(());
        pairs.pass(
            |at| Some((mine(at), ours.title(at)?)),
            |pairs, at| {
                new(at)?;
                Some((folder(pairs, at)?, theirs.title(at)?))
            },
        );
        pairs.pass(
            |at| Some((mine(at), name(ours.mark(at)?))),
            |pairs, at| {
                new(at)?;
                Some((folder(pairs, at)?, name(theirs.mark(at)?)))
            },
        );
        pairs.pass(
            |at| Some(name(ours.mark(at)?)),
            |_, at| {
                new(at)?;
                Some(name(theirs.mark(at)?))
            },
        );
        let (lines, their_lines) = (ours.before_lines(), theirs.before_lines());
        pairs.pass(
            |at| Some((mine(at), lines.get(&at)?.map(|before| own[before]))),
            |pairs, at| {
                new(at)?;
                let before = match their_lines.get(&at)? {
                    Some(before) => Some(number(pairs, *before)?),
                    None => None,
                };
                Some((folder(pairs, at)?, before))
            },
        );
        pairs.pass(
            |at| lines.get(&at).map(|_| mine(at)),
            |pairs, at| {
                new(at)?;
                their_lines.get(&at).and_then(|_| folder(pairs, at))
            },
        );
        let other: Vec<usize> = (0..theirs.nodes.len())
            .map(|at| number(&pairs, at).unwrap_or_else(&mut fresh))
            .collect();
        let nothing = Made {
            item: Item::Line,
            parent: 0,
            is_there: false,
        };
        Merged {
            base,
            sides: [ours, theirs],
            number: [own, other],
            made: vec![nothing; count],
            twins: BTreeMap::new(),
        }
    }

    /// What each node is, where it is, and whether it is there at all.
    fn decide(&mut self) {
        let mut at: [Vec<Option<usize>>; 2] = [0, 1].map(|_| vec![None; self.made.len()]);
        for (side, at) in at.iter_mut().enumerate() {
            for (node, number) in self.number[side].iter().enumerate() {
                at[*number] = Some(node);
            }
        }
        // If we have a second one already, both sides have been put together before.
        let is_new = |node: &usize| self.number[0][*node] >= self.base.nodes.len();
        let nodes = (0..self.sides[0].nodes.len()).filter(is_new);
        let ours_new: BTreeSet<(&str, &str)> = nodes
            .filter_map(|node| self.sides[0].mark(node).map(name))
            .collect();
        let mut renamed = [0, 1].map(|side| self.renamed(&at, side));
        for number in Root::ALL.len()..self.made.len() {
            let was = (number < self.base.nodes.len()).then_some(number);
            let [ours, theirs] = [0, 1].map(|side| at[side][number]);
            if was.is_none()
                && let Some((side, node)) =
                    ours.map(|node| (0, node)).xor(theirs.map(|node| (1, node)))
                && let Some(mark) = self.sides[side].mark(node)
                && let Some(count @ 1..) = renamed[1 - side].get_mut(&name(mark))
            {
                // The other side has made the same of another one.
                *count -= 1;
                continue;
            }
            let parent =
                |side: usize, node: usize| self.number[side][self.sides[side].nodes[node].parent];
            let made = match (ours, theirs) {
                (None, None) => continue,
                (Some(node), None) => self.alone(was, 0, node),
                (None, Some(node)) => self.alone(was, 1, node),
                (Some(ours), Some(theirs)) => {
                    let (item, twin) = self.both(was, ours, theirs);
                    let (mine, their) = (parent(0, ours), parent(1, theirs));
                    // Something that both have added stays where we have it.
                    let has_moved = was.is_some_and(|was| self.base.nodes[was].parent != their);
                    let parent = if has_moved { their } else { mine };
                    if let Some(twin) = twin.filter(|twin| !ours_new.contains(&name(twin))) {
                        self.twin(number, their, twin);
                    }
                    Made {
                        item,
                        parent,
                        is_there: true,
                    }
                }
            };
            self.made[number] = made;
        }
        for (root, made) in self.made.iter_mut().take(Root::ALL.len()).enumerate() {
            made.is_there = true;
            made.parent = root;
        }
        // A folder stays as long as something is in it.
        for number in 0..self.made.len() {
            let mut above = self.made[number].parent;
            while self.made[number].is_there && !self.made[above].is_there {
                self.made[above].is_there = true;
                above = self.made[above].parent;
            }
        }
    }

    /// What this side has given another title or address: how often each of the new ones is there.
    fn renamed(
        &self,
        at: &[Vec<Option<usize>>; 2],
        side: usize,
    ) -> BTreeMap<(&'t str, &'t str), usize> {
        let of = |side: usize, number: usize| {
            let mark = self.sides[side].mark(at[side][number]?);
            mark.map(name)
        };
        let mut found = BTreeMap::new();
        for number in 0..self.base.nodes.len() {
            let was = self.base.mark(number).map(name);
            let (here, there) = (of(side, number), of(1 - side, number));
            // If both have renamed it, theirs becomes a second one.
            let is_twin = there.is_some() && there != was && there != here;
            if let Some(here) = here.filter(|here| Some(*here) != was && !is_twin) {
                *found.entry(here).or_default() += 1;
            }
        }
        found
    }

    /// What only one side has: it is new, or the other one has removed it.
    fn alone(&self, was: Option<usize>, side: usize, node: usize) -> Made {
        let flat = self.sides[side];
        let parent = self.number[side][flat.nodes[node].parent];
        let is_changed = |was: usize| {
            let is_other = match (flat.nodes[node].what, self.base.nodes[was].what) {
                (What::Mark(new), What::Mark(old)) => !new.is_like(old),
                // An empty one that somebody has removed is no loss, whatever it is called.
                _ => return false,
            };
            is_other || self.base.nodes[was].parent != parent
        };
        Made {
            item: shell(flat.nodes[node].what),
            parent,
            is_there: was.is_none_or(is_changed),
        }
    }

    /// What both have. The second one comes back if both have made something else of it.
    fn both(&self, was: Option<usize>, ours: usize, theirs: usize) -> (Item, Option<Mark>) {
        let was = was.map(|was| self.base.nodes[was].what);
        match (
            self.sides[0].nodes[ours].what,
            self.sides[1].nodes[theirs].what,
        ) {
            (What::Mark(ours), What::Mark(theirs)) => {
                let was = match was {
                    Some(What::Mark(was)) => Some(was),
                    _ => None,
                };
                let is_old = |mark: &'t Mark| was.is_some_and(|was| name(was) == name(mark));
                let mut mark = match is_old(ours) {
                    true => theirs.clone(),
                    false => ours.clone(),
                };
                let twin = !is_old(ours) && !is_old(theirs) && name(ours) != name(theirs);
                let twin = twin.then(|| theirs.clone());
                if twin.is_none() {
                    let nothing = Mark::default();
                    let was = was.unwrap_or(&nothing);
                    let tags = |mark: &Mark| -> BTreeMap<String, String> {
                        let tags = mark.tags.iter();
                        tags.map(|tag| (tag.to_lowercase(), tag.clone())).collect()
                    };
                    let (all, mut spelling) = (tags(ours), tags(theirs));
                    let kept = three(tags(was).keys(), all.keys(), spelling.keys());
                    spelling.extend(all);
                    let tags = kept.iter().filter_map(|tag| spelling.get(tag).cloned());
                    mark.tags = tags.collect();
                    let keywords = three(&was.keywords, &ours.keywords, &theirs.keywords);
                    mark.keywords = keywords.into_iter().collect();
                }
                mark.added = [theirs.added, ours.added]
                    .into_iter()
                    .find(|added| *added != 0)
                    .unwrap_or_default();
                (Item::Mark(mark), twin)
            }
            (What::Folder(ours), What::Folder(theirs)) => {
                let is_old = matches!(was, Some(What::Folder(was)) if was.title == theirs.title);
                let folder = if is_old { ours } else { theirs };
                let mut item = shell(What::Folder(folder));
                if let Item::Folder(folder) = &mut item {
                    folder.added = if theirs.added == 0 {
                        ours.added
                    } else {
                        theirs.added
                    };
                }
                (item, None)
            }
            (what, _) => (shell(what), None),
        }
    }

    fn twin(&mut self, number: usize, parent: usize, mark: Mark) {
        self.twins.insert(number, self.made.len());
        self.made.push(Made {
            item: Item::Mark(mark),
            parent,
            is_there: true,
        });
    }

    /// We have put one folder into another, and they the other one into the first. Nothing in there may get lost.
    fn break_circles(&mut self) {
        let mut is_fine = vec![false; self.made.len()];
        is_fine[..Root::ALL.len()].fill(true);
        for number in 0..self.made.len() {
            let mut way = BTreeSet::new();
            let mut at = number;
            while self.made[at].is_there && !is_fine[at] {
                if !way.insert(at) {
                    self.made[at].parent = Root::Other as usize;
                    break;
                }
                at = self.made[at].parent;
            }
            for at in way {
                is_fine[at] = true;
            }
        }
    }

    fn tree(&self) -> Tree {
        let mut inside: Vec<Vec<usize>> = vec![Vec::new(); self.made.len()];
        for (number, made) in self.made.iter().enumerate().skip(Root::ALL.len()) {
            if made.is_there {
                inside[made.parent].push(number);
            }
        }
        let mut order = [0, 1].map(|_| BTreeMap::new());
        for (side, order) in order.iter_mut().enumerate() {
            for (node, items) in self.sides[side].inside.iter().enumerate() {
                let mut numbers = Vec::new();
                for item in items {
                    let number = self.number[side][*item];
                    numbers.push(number);
                    let twin = self.twins.get(&number).filter(|_| side == 1);
                    numbers.extend(twin);
                }
                order.insert(self.number[side][node], numbers);
            }
        }
        for (folder, items) in inside.iter_mut().enumerate() {
            let there: BTreeSet<usize> = items.iter().copied().collect();
            let of = |numbers: Option<&Vec<usize>>| -> Vec<usize> {
                let numbers = numbers.into_iter().flatten().copied();
                numbers.filter(|number| there.contains(number)).collect()
            };
            let base = self.base.inside.get(folder);
            let [ours, theirs] = [0, 1].map(|side| of(order[side].get(&folder)));
            let mut all = in_order(&of(base), &ours, &theirs);
            // Whatever has no place on either side.
            let placed: BTreeSet<usize> = all.iter().copied().collect();
            all.extend(there.difference(&placed));
            *items = all;
        }
        let root = |at: usize| self.items(&inside, at);
        Tree {
            toolbar: root(Root::Toolbar as usize),
            menu: root(Root::Menu as usize),
            other: root(Root::Other as usize),
        }
    }

    fn items(&self, inside: &[Vec<usize>], at: usize) -> Vec<Item> {
        let item = |number: &usize| match &self.made[*number].item {
            Item::Folder(folder) => Item::Folder(Folder {
                items: self.items(inside, *number),
                ..folder.clone()
            }),
            item => item.clone(),
        };
        inside[at].iter().map(item).collect()
    }
}

/// A folder without what is in it.
fn shell(what: What) -> Item {
    match what {
        What::Mark(mark) => Item::Mark(mark.clone()),
        What::Folder(folder) => Item::Folder(Folder {
            title: folder.title.clone(),
            items: Vec::new(),
            added: folder.added,
        }),
        What::Root | What::Line => Item::Line,
    }
}

/// What is in both sets, and what is new in one of them.
fn three<'a, T: Ord + Clone + 'a>(
    was: impl IntoIterator<Item = &'a T>,
    ours: impl IntoIterator<Item = &'a T>,
    theirs: impl IntoIterator<Item = &'a T>,
) -> BTreeSet<T> {
    let was: BTreeSet<&T> = was.into_iter().collect();
    let ours: BTreeSet<&T> = ours.into_iter().collect();
    let theirs: BTreeSet<&T> = theirs.into_iter().collect();
    let is_kept =
        |one: &&&T| !was.contains(**one) || ours.contains(**one) && theirs.contains(**one);
    let all: BTreeSet<&T> = ours.union(&theirs).copied().collect();
    all.iter()
        .filter(is_kept)
        .map(|one| (*one).clone())
        .collect()
}

/// The order of the side that has changed it, with what only the other side has at its place there.
fn in_order(was: &[usize], ours: &[usize], theirs: &[usize]) -> Vec<usize> {
    let common = |of: &[usize], other: &[usize]| -> Vec<usize> {
        let other: BTreeSet<usize> = other.iter().copied().collect();
        of.iter()
            .copied()
            .filter(|one| other.contains(one))
            .collect()
    };
    let (main, more) = match common(was, theirs) == common(theirs, was) {
        true => (ours, theirs),
        false => (theirs, ours),
    };
    let there: BTreeSet<usize> = main.iter().copied().collect();
    let first = more.iter().find(|one| there.contains(one));
    // What stands there before the first one that both have, and what stands behind each of the others.
    let mut before = Vec::new();
    let mut behind: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    let mut last = None;
    for one in more {
        match (there.contains(one), last) {
            (true, _) => last = Some(*one),
            (false, None) => before.push(*one),
            (false, Some(last)) => behind.entry(last).or_default().push(*one),
        }
    }
    let mut all = Vec::with_capacity(main.len() + more.len());
    for one in main {
        if first == Some(one) {
            all.append(&mut before);
        }
        all.push(*one);
        all.extend(behind.remove(one).into_iter().flatten());
    }
    // Nothing in this folder is in both.
    all.extend(before);
    all
}

#[cfg(test)]
mod tests;
