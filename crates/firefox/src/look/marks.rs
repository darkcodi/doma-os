//! `firefox-bookmarks.toml` and the bookmarks in Firefox. The same three steps as for the settings, with whole trees: each side is put together with the
//! other one, bookmark by bookmark.
//!
//! What is different: a file that Doma hasn't written is always asked about, a visit never touches bookmarks, and Firefox takes a new tree only at its
//! next start, by an [import](super::import) that can stop in the middle.

use super::{
    BookmarksNow, FileNow, FirefoxNow, Import, Memory, Plan, Progress, ROUNDS, Seen, Sight,
    progress,
};
use crate::bookmarks::{Item, Tree};
use crate::key::Part;
use crate::limits;
use crate::merge::{merge, with_dates};
use crate::opens::many_bookmarks_are_gone;
use crate::words::Sentence;

#[derive(Default)]
pub(super) struct Marked {
    /// For the file.
    pub tree: Option<Tree>,
    pub commits_itself: bool,
    pub is_agreed: bool,
    pub question: Option<Tree>,
    pub plan: Plan,
}

/// As the profile has it, and how many bookmarks stay only in Firefox. The ones that each new Firefox has don't count.
fn view(tree: &Tree) -> (Tree, usize) {
    let (tree, left_out) = tree.for_profile();
    (tree.without_usual(), left_out)
}

/// Whether a file with this can be read again.
fn fits(tree: &Tree) -> bool {
    fn depth(items: &[Item]) -> usize {
        let of = |item: &Item| match item {
            Item::Folder(folder) => 1 + depth(&folder.items),
            _ => 0,
        };
        items.iter().map(of).max().unwrap_or_default()
    }
    let roots = crate::Root::ALL.map(|root| depth(tree.root(root)));
    roots.iter().all(|depth| *depth < limits::DEPTH) && tree.marks().len() <= limits::BOOKMARKS
}

/// What Firefox has.
struct There {
    /// `F`, as the profile has it, and how many bookmarks aren't for it.
    has: Tree,
    left_out: usize,
    /// What somebody has done is between these two: usually `C` and `F`. No `C` is a first contact.
    was: Option<Tree>,
    now: Tree,
    /// Everything that an import has to bring back: `F` with what isn't for the profile, and with what an import before has erased. `known` is the
    /// same as the profile would have it.
    whole: Tree,
    known: Tree,
    /// Something that isn't for the profile is only in the file of the import now.
    is_missing: bool,
    progress: Progress,
}

fn compare(seen: &mut Seen, now: &BookmarksNow) -> There {
    if seen.bookmarks_made != 0 && seen.bookmarks_made != now.made {
        // Firefox has restored a backup.
        seen.bookmarks = None;
        seen.import = None;
    }
    seen.bookmarks_made = now.made;
    let (tree, left_out) = view(&now.tree);
    let mut there = There {
        left_out,
        was: seen.bookmarks.clone(),
        now: tree.clone(),
        whole: now.tree.clone(),
        known: tree.clone(),
        has: tree,
        is_missing: false,
        progress: Progress::Whole,
    };
    let Some(import) = &mut seen.import else {
        return there;
    };
    if !import.is_whole {
        there.progress = progress(now, import);
        if import.is_unsure && there.progress == Progress::Whole {
            // Firefox can have taken the file before this one, which can have had the same last piece.
            let both = merge(&Tree::default(), &import.tree, &now.tree);
            if both.marks().len() != now.tree.marks().len() {
                there.progress = Progress::Unfinished;
            }
        }
        if there.progress == Progress::Whole {
            import.is_whole = true;
            there.was = Some(view(&import.tree).0);
        } else {
            there.whole = merge(&Tree::default(), &import.tree, &now.tree);
            let (known, left_out) = view(&there.whole);
            there.is_missing = left_out > there.left_out;
            there.known = known;
            let half = Some(now.mobile_changed);
            if there.progress == Progress::Unfinished && import.half != half {
                // Nothing that is missing was deleted by a person. From now on, what is left of it is what Firefox has.
                import.half = half;
                there.was = Some(view(&import.tree).0);
                there.now = there.known.clone();
            }
        }
    }
    if import.is_whole && !now.import_waits {
        seen.import = None;
    }
    there
}

/// The switch is off. What was prepared before that goes, too. **But an import that has erased something has to get to its end first,** because
/// nobody else can bring the rest back.
pub(super) fn leave(
    seen: &mut Seen,
    firefox: &FirefoxNow,
    is_visit: bool,
    says: &mut Vec<Sentence>,
) -> Plan {
    let Some(now) = firefox.bookmarks.as_ref().filter(|_| !is_visit) else {
        return Plan::default();
    };
    let Some(half) = seen.import.as_ref().map(|import| import.half) else {
        return Plan::default();
    };
    let there = compare(seen, now);
    let is_half = seen.import.as_ref().is_some_and(Import::has_erased);
    if !is_half {
        if there.progress == Progress::Whole {
            seen.bookmarks = there.was;
        } else if !now.import_waits {
            seen.import = None;
        }
        return Plan {
            ends_import: now.import_waits,
            ..Plan::default()
        };
    }
    // What somebody has done since counts. It stays different from `C` until all of it is written.
    let nothing = Tree::default();
    let wanted = merge(
        there.was.as_ref().unwrap_or(&nothing),
        &there.known,
        &there.now,
    );
    if seen.import.as_ref().and_then(|import| import.half) != half {
        seen.bookmarks = Some(there.has.clone());
    }
    wish(seen, (firefox, now), &there, &wanted, says)
}

pub(super) fn settle(
    memory: &mut Memory,
    seen: &mut Seen,
    now: Option<&FirefoxNow>,
    sight: &Sight,
    back: Option<&Tree>,
    says: &mut Vec<Sentence>,
) -> Marked {
    if sight.is_visit {
        return Marked::default();
    }
    let nothing = Tree::default();
    let (file, is_in_a_version, is_whole) = match &sight.bookmarks {
        FileNow::Broken => return Marked::default(),
        FileNow::Silent => (&nothing, false, true),
        FileNow::Says {
            what,
            is_in_a_version,
            is_whole,
            ..
        } => (what, *is_in_a_version, *is_whole),
    };
    let mut agreed = memory.agreed_bookmarks.clone().unwrap_or_default();
    let mut pending = None;
    let mut is_wish = false;
    if let FileNow::Says { checksum, .. } = &sight.bookmarks {
        is_wish = !file.is_like(&agreed);
        if is_wish && memory.bookmark_texts.knows(checksum) {
            agreed = file.clone();
        } else if is_wish {
            pending = Some(file.clone());
        }
    }
    let had_nothing = pending.is_none();

    let mut marked = Marked::default();
    let mut is_first = false;
    let mut is_much = false;
    let bookmarks = now.and_then(|now| now.bookmarks.as_ref());
    let before = seen.clone();
    let there = bookmarks.map(|now| compare(seen, now));
    if let Some(there) = &there {
        let base = there.was.as_ref();
        if base.is_none_or(|was| !there.now.is_like(was)) {
            let base = base.unwrap_or(&nothing);
            let new = merge(base, &agreed, &there.now);
            let other = pending.as_ref().map(|file| merge(base, file, &there.now));
            if !fits(&new) || other.as_ref().is_some_and(|other| !fits(other)) {
                *seen = before;
                says.push(Sentence::Unreadable(Part::Bookmarks));
                return Marked::default();
            }
            is_first = there.was.is_none();
            is_much = many_bookmarks_are_gone(base, &there.now);
            agreed = new;
            if let Some(refused) = &mut memory.refused
                && let Some(tree) = &mut refused.bookmarks
                && pending.as_ref().is_some_and(|file| file.is_like(tree))
            {
                *tree = other.clone().unwrap_or_default();
            }
            pending = other;
        }
        seen.bookmarks = Some(there.has.clone());
    }
    let is_back = |file: &Tree| back.is_some_and(|back| back.is_like(file));
    pending = pending.filter(|file| !file.is_like(&agreed) && !is_back(file));
    let refused = memory.refused.as_ref();
    let refused = refused.and_then(|refused| refused.bookmarks.as_ref());
    let is_refused = |file: &&Tree| refused.is_some_and(|refused| refused.is_like(file));
    marked.question = pending.as_ref().filter(|file| !is_refused(file)).cloned();

    let new = pending.as_ref().unwrap_or(&agreed);
    marked.tree = (!new.is_like(file)).then(|| new.clone());
    marked.is_agreed = pending.is_none() && is_whole;
    if let FileNow::Says { checksum, .. } = &sight.bookmarks
        && is_whole
        && (had_nothing || pending.is_none() && marked.tree.is_none())
        && !memory.bookmark_texts.knows(checksum)
    {
        memory.bookmark_texts.learn(checksum.clone());
    }
    let is_quiet = is_first || is_much || back.is_some();
    marked.commits_itself = marked.tree.is_some() && is_in_a_version && !is_quiet;

    if is_wish
        && had_nothing
        && let Some(import) = &mut seen.import
    {
        import.rounds = 0;
    }
    if let (Some(now), Some(bookmarks), Some(there)) = (now, bookmarks, &there) {
        if there.left_out > 0 {
            says.push(Sentence::LeftOut(there.left_out));
        }
        marked.plan = wish(seen, (now, bookmarks), there, &agreed, says);
    } else if let Some(now) = now
        && now.is_running
        && !now.facts.sync.bookmarks
        && seen.import.is_none()
        && let Some(had) = &seen.bookmarks
        && !had.is_like(&agreed)
    {
        // Nobody reads them while somebody browses, and this is known without that.
        says.push(Sentence::Waits);
    }
    let was_there = memory.agreed_bookmarks.is_some() || !file.is_empty();
    if was_there || there.is_some() {
        memory.agreed_bookmarks = Some(agreed);
    }
    marked
}

/// Which tree Firefox has to import, if any.
fn wish(
    seen: &mut Seen,
    (firefox, now): (&FirefoxNow, &BookmarksNow),
    there: &There,
    agreed: &Tree,
    says: &mut Vec<Sentence>,
) -> Plan {
    if firefox.is_running && now.import_waits && there.progress == Progress::Unfinished {
        // It is putting them in right now, which can take some seconds.
        return Plan::default();
    }
    let is_wanted = there.is_missing || !agreed.is_like(&there.has);
    // Somebody else wants an import, or it is one of ours that isn't needed any more.
    let is_ours = seen.import.is_some();
    let ends = Plan {
        ends_import: now.import_waits && is_ours,
        ..Plan::default()
    };
    if !is_wanted {
        if !now.import_waits {
            seen.import = None;
        }
        return ends;
    }
    if firefox.facts.sync.bookmarks {
        says.push(Sentence::SyncHasBookmarks);
        return ends;
    }
    if now.has_mobile || now.cant_be_carried || now.exports {
        says.push(Sentence::CantCarryBookmarks);
        return ends;
    }
    if now.import_waits && !is_ours {
        return Plan::default();
    }
    if let Some(import) = seen.import.as_mut().filter(|import| !import.is_whole) {
        let (ready, kept) = view(&import.tree);
        if now.import_waits && ready.is_like(agreed) && kept == view(&there.whole).1 {
            // Firefox takes it at its next start.
            return Plan::default();
        }
        if there.progress == Progress::NotBegun && now.import_waits {
            // It hasn't tried this one yet.
            import.rounds = 0;
        }
        if import.rounds >= ROUNDS {
            says.push(Sentence::BookmarksNeverArrived);
            return ends;
        }
    }
    // With what the profile leaves out, at its place.
    let mut tree = merge(&there.known, agreed, &there.whole);
    with_dates(&mut tree, &there.whole);
    Plan {
        bookmarks: Some(tree),
        ..Plan::default()
    }
}

/// A tree that is about to be written.
pub(super) fn begin(seen: &mut Seen, now: Option<&BookmarksNow>, tree: &Tree) {
    let before = seen.import.take().filter(|import| !import.is_whole);
    let rounds = before.as_ref().map_or(0, |import| import.rounds);
    seen.import = Some(Import {
        tree: tree.clone(),
        // A new Firefox has no such date.
        before: now
            .filter(|now| now.made != 0)
            .map(|now| now.mobile_changed),
        rounds: rounds + 1,
        is_half: before.is_some_and(|import| import.has_erased()),
        ..Import::default()
    });
}
