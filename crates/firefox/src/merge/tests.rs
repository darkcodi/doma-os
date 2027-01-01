use super::*;
use crate::bookmarks::tests::{folder, mark};
use proptest::prelude::*;

fn bar(items: Vec<Item>) -> Tree {
    let mut tree = Tree {
        toolbar: items,
        ..Tree::default()
    };
    tree.tidy();
    tree
}

fn named(title: &str) -> Item {
    mark(title, &format!("https://{}.example/", title.to_lowercase()))
}

/// All bookmarks and folders, with a `|` between the roots.
fn print(tree: &Tree) -> String {
    fn of(items: &[Item]) -> String {
        let one = |item: &Item| match item {
            Item::Mark(mark) => mark.title.clone(),
            Item::Folder(folder) => format!("{}({})", folder.title, of(&folder.items)),
            Item::Line => "-".into(),
        };
        items.iter().map(one).collect::<Vec<_>>().join(" ")
    }
    let roots = Root::ALL.map(|root| of(tree.root(root)));
    roots.join("|").trim_end_matches('|').into()
}

#[test]
fn what_one_side_has_done_counts() {
    let base = bar(vec![
        named("A"),
        named("B"),
        named("C"),
        folder("Work", vec![named("D")]),
    ]);
    let ours = bar(vec![
        named("A"),
        named("New"),
        named("C"),
        folder("Work", vec![named("D")]),
    ]);
    let mut theirs = base.clone();
    theirs.toolbar[0] = mark("Renamed", "https://a.example/");
    let last = theirs.toolbar.pop();
    theirs.menu.extend(last);
    assert_eq!(
        print(&merge(&base, &ours, &theirs)),
        "Renamed New C|Work(D)"
    );
    assert_eq!(
        print(&merge(&base, &theirs, &ours)),
        "Renamed New C|Work(D)"
    );
}

/// Firefox was open for three weeks. In that time, 30 were deleted there and 10 renamed, and the profile has let 4 others go.
#[test]
fn deleted_ones_do_not_come_back_and_renamed_ones_are_not_there_twice() {
    let base = bar((0..60).map(|at| named(&format!("N{at}"))).collect());
    let mut profile = base.clone();
    profile.toolbar.drain(50..54);
    let mut firefox = base.clone();
    firefox.toolbar.drain(0..30);
    for item in &mut firefox.toolbar[..10] {
        if let Item::Mark(mark) = item {
            mark.title += " again";
        }
    }
    let both = merge(&base, &profile, &firefox);
    assert_eq!(both.marks().len(), 26);
    let again = both.marks();
    let again = again
        .iter()
        .filter(|(_, mark)| mark.title.ends_with("again"));
    assert_eq!(again.count(), 10);
}

#[test]
fn if_both_have_renamed_it_both_are_there() {
    let base = bar(vec![mark("X", "https://a.example/"), named("Z")]);
    let ours = bar(vec![mark("Ours", "https://a.example/"), named("Z")]);
    let theirs = bar(vec![mark("Theirs", "https://a.example/"), named("Z")]);
    let both = merge(&base, &ours, &theirs);
    assert_eq!(print(&both), "Ours Theirs Z");
    let again = merge(&base, &both, &theirs);
    assert_eq!(again, both, "after a crash, it is done once more");
    // One the title and the other one the address: nobody knows whether that is still one bookmark.
    let theirs = bar(vec![mark("X", "https://b.example/"), named("Z")]);
    let both = merge(&base, &ours, &theirs);
    assert_eq!(both.marks().len(), 3);
    assert_eq!(merge(&base, &both, &theirs), both);
}

/// Two with the same address: which is which depends on what the other side has.
#[test]
fn once_more_does_not_mix_up_two_with_one_address() {
    let two = |title: &str| mark(title, "https://two.example/");
    let base = bar(vec![two("X"), two("Y")]);
    let ours = bar(vec![two("Y")]);
    let theirs = bar(vec![
        mark("Y", "https://new.example/"),
        two("X"),
        two("Renamed"),
    ]);
    let both = merge(&base, &ours, &theirs);
    assert_eq!(print(&both), "Y Renamed");
    assert_eq!(merge(&base, &both, &theirs), both);
}

#[test]
fn what_one_has_removed_and_the_other_one_changed_stays() {
    let base = bar(vec![
        named("A"),
        named("B"),
        folder("Work", vec![named("D")]),
    ]);
    let ours = bar(vec![named("B")]);
    let mut theirs = base.clone();
    theirs.toolbar[0] = mark("Changed", "https://a.example/");
    theirs.toolbar[2] = folder("Work", vec![named("D"), named("E")]);
    assert_eq!(print(&merge(&base, &ours, &theirs)), "Changed B Work(E)");
    assert_eq!(print(&merge(&base, &theirs, &ours)), "Changed B Work(E)");
}

/// A bookmark can't end up in a folder that isn't there any more.
#[test]
fn a_new_one_goes_along_into_a_renamed_folder() {
    let of = |title: &str, middle: &str| {
        bar(vec![folder(
            title,
            vec![named("A"), named(middle), named("C")],
        )])
    };
    let base = of("Work", "B");
    let (ours, theirs) = (of("Job", "B"), of("Work", "New"));
    assert_eq!(print(&merge(&base, &ours, &theirs)), "Job(A New C)");
    assert_eq!(print(&merge(&base, &theirs, &ours)), "Job(A New C)");
}

#[test]
fn without_a_base_each_is_there_once() {
    let profile = bar(vec![
        named("A"),
        folder("Work", vec![named("B")]),
        Item::Line,
    ]);
    let mut firefox = bar(vec![
        folder("Work", vec![named("C"), named("B")]),
        named("D"),
        Item::Line,
    ]);
    // The profile has it in another folder.
    firefox.other = vec![named("A")];
    let both = merge(&Tree::default(), &profile, &firefox);
    assert_eq!(print(&both), "A Work(C B) D -");
}

#[test]
fn a_tag_belongs_to_the_address() {
    let tagged = |tags: &[&str]| {
        let mut item = named("A");
        if let Item::Mark(mark) = &mut item {
            mark.tags = tags.iter().map(|tag| tag.to_string()).collect();
        }
        bar(vec![item])
    };
    let both = merge(
        &tagged(&["a", "b"]),
        &tagged(&["a", "c"]),
        &tagged(&["a", "b", "D"]),
    );
    assert_eq!(both.marks()[0].1.tags, ["a", "c", "D"]);
}

#[test]
fn two_folders_in_each_other_are_not_lost() {
    let (a, b) = (named("A"), named("B"));
    let base = bar(vec![
        folder("One", vec![a.clone()]),
        folder("Two", vec![b.clone()]),
    ]);
    let inner = folder("One", vec![a.clone()]);
    let ours = bar(vec![folder("Two", vec![b.clone(), inner])]);
    let theirs = bar(vec![folder("One", vec![a, folder("Two", vec![b])])]);
    let both = merge(&base, &ours, &theirs);
    assert_eq!(both.marks().len(), 2, "{}", print(&both));
}

#[test]
fn an_import_keeps_the_dates() {
    let dated = |title: &str, added: i64| {
        let mut item = named(title);
        if let Item::Mark(mark) = &mut item {
            mark.added = added;
        }
        item
    };
    let mut firefox = bar(vec![folder("Work", vec![dated("A", 5)]), dated("B", 6)]);
    if let Item::Folder(folder) = &mut firefox.toolbar[0] {
        folder.added = 7;
    }
    let mut profile = bar(vec![
        named("B"),
        named("New"),
        folder("Work", vec![mark("Other", "https://a.example/")]),
    ]);
    with_dates(&mut profile, &firefox);
    let dates: Vec<i64> = profile.marks().iter().map(|(_, mark)| mark.added).collect();
    assert_eq!(dates, [6, 0, 5]);
    assert!(matches!(&profile.toolbar[2], Item::Folder(work) if work.added == 7));
}

/// Each one is renamed on both sides, so nothing here is quick because it is easy.
#[test]
fn many_bookmarks_take_no_long_time() {
    let of = |from: usize, title: &str| {
        let folders = (0..100).map(|at| {
            let marks = (0..100).map(|one| {
                let url = format!("https://a{at}.example/{one}");
                mark(&format!("{title} {one}"), &url)
            });
            folder(&format!("F{at}"), marks.collect())
        });
        let mut items: Vec<Item> = folders.collect();
        items.rotate_left(from);
        bar(items)
    };
    let start = std::time::Instant::now();
    let both = merge(&of(0, "x"), &of(3, "ours"), &of(7, "theirs"));
    assert_eq!(both.marks().len(), 20_000);
    let took = start.elapsed();
    assert!(took.as_secs() < 20, "{took:?}");
}

/// What somebody does to a tree: what, where, another place, and with what.
type Edit = (u8, usize, usize, u8);

fn count_folders(items: &[Item]) -> usize {
    let of = |item: &Item| match item {
        Item::Folder(folder) => 1 + count_folders(&folder.items),
        _ => 0,
    };
    items.iter().map(of).sum()
}

/// The folder with this number, counted through all of them.
fn place(tree: &mut Tree, at: usize) -> &mut Vec<Item> {
    fn walk<'t>(items: &'t mut Vec<Item>, at: &mut usize) -> Option<&'t mut Vec<Item>> {
        if *at == 0 {
            return Some(items);
        }
        *at -= 1;
        items.iter_mut().find_map(|item| match item {
            Item::Folder(folder) => walk(&mut folder.items, at),
            _ => None,
        })
    }
    let folders = Root::ALL.map(|root| 1 + count_folders(tree.root(root)));
    let mut at = at % folders.iter().sum::<usize>();
    for (root, folders) in Root::ALL.into_iter().zip(folders) {
        if at < folders {
            return walk(tree.root_mut(root), &mut at).expect("it is in this root");
        }
        at -= folders;
    }
    unreachable!("there are as many as counted")
}

/// With the addresses, for whoever has to find out what went wrong.
fn show(tree: &Tree) -> String {
    let mut named = tree.clone();
    for root in Root::ALL {
        fn walk(items: &mut [Item]) {
            for item in items {
                match item {
                    Item::Mark(mark) => mark.title += &mark.url.replace("https://", "@"),
                    Item::Folder(folder) => walk(&mut folder.items),
                    Item::Line => {}
                }
            }
        }
        walk(named.root_mut(root));
    }
    print(&named)
}

/// With few titles and addresses, so that much of it meets.
fn edited(tree: &Tree, edits: &[Edit], side: &str) -> Tree {
    let mut tree = tree.clone();
    for (what, at, to, which) in edits {
        let items = place(&mut tree, *at);
        let one = (!items.is_empty()).then(|| to % items.len());
        let end = to % (items.len() + 1);
        match (what % 8, one) {
            (0, Some(one)) => _ = items.remove(one),
            (1, Some(one)) => match &mut items[one] {
                Item::Mark(mark) => mark.title = format!("{side}{}", which % 4),
                Item::Folder(folder) => folder.title = format!("{side}{}", which % 4),
                Item::Line => {}
            },
            (2, Some(one)) => {
                let item = items.remove(one);
                let items = place(&mut tree, *to);
                let end = at % (items.len() + 1);
                items.insert(end, item);
            }
            (3, Some(one)) => {
                if let Item::Mark(mark) = &mut items[one] {
                    mark.tags = vec![format!("{side}{}", which % 2)];
                }
            }
            (4, _) => items.insert(end, folder(&format!("F{}", which % 3), vec![])),
            (5, _) => items.insert(end, Item::Line),
            _ => {
                let (title, url) = (which % 5, which % 11);
                let url = format!("https://u{url}.example/");
                items.insert(end, mark(&format!("T{title}"), &url));
            }
        }
    }
    tree.tidy();
    tree
}

fn edits(most: usize) -> impl Strategy<Value = Vec<Edit>> {
    let one = (any::<u8>(), 0..40_usize, 0..40_usize, any::<u8>());
    prop::collection::vec(one, 0..most)
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 500,
        failure_persistence: None,
        ..ProptestConfig::default()
    })]
    #[test]
    fn nothing_is_lost(all in edits(40), ours in edits(8), theirs in edits(8)) {
        let base = edited(&Tree::default(), &all, "");
        let (ours, theirs) = (edited(&base, &ours, "o"), edited(&base, &theirs, "t"));
        let both = merge(&base, &ours, &theirs);
        let mut tidy = both.clone();
        tidy.tidy();
        prop_assert_eq!(&tidy, &both, "it isn't tidy");

        let count = |tree: &Tree, one: &Mark| {
            let marks = tree.marks();
            marks.iter().filter(|(_, mark)| name(mark) == name(one)).count()
        };
        for (_, mark) in ours.marks().into_iter().chain(theirs.marks()) {
            let [was, us, them] = [&base, &ours, &theirs].map(|tree| count(tree, mark));
            let is_there = count(&both, mark);
            // New on one side, or as many as before on both.
            let is_kept = was == 0 || us >= was && them >= was;
            prop_assert!(is_there > 0 || !is_kept, "{:?} is gone", name(mark));
            prop_assert!(is_there <= us + them, "too many {:?}", name(mark));
        }
        // After a crash, it is done once more. Nothing vanishes then but what they have deleted. An old version of one can come back where folders beside
        // each other have the same name, because then nobody can say which is which.
        let again = merge(&base, &both, &theirs);
        let of = |tree: &Tree, url: &str| {
            let marks = tree.marks();
            marks.iter().filter(|(_, mark)| mark.url == url).count()
        };
        for (_, mark) in both.marks() {
            let twice = of(&again, &mark.url);
            let is_alone = [&base, &ours, &theirs].iter().all(|tree| of(tree, &mark.url) < 2);
            let is_deleted = of(&base, &mark.url) > 0 && of(&theirs, &mark.url) == 0;
            prop_assert!(twice > 0 || !is_alone || is_deleted, "{:?} is gone\n{}\n{}\n{}\n{}\n{}", name(mark), show(&base), show(&ours), show(&theirs), show(&both), show(&again));
        }
        prop_assert!(again.marks().len() <= both.marks().len() + theirs.marks().len());
        prop_assert!(merge(&base, &base, &theirs).is_like(&theirs));
        prop_assert!(merge(&base, &ours, &base).is_like(&ours));
    }
}
