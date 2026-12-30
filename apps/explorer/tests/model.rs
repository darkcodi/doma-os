//! The promises of docs/DESIGN.md ("Explorer") and docs/PROFILES.md, played through with real files and a profile service that
//! answers late, refuses or vanishes.

mod common;

use common::*;
use doma_bus::types::JobState;
use doma_explorer::model::{
    Ask, Device, Item, Moving, News, NotOpened, Place, Reading, Sent, Show, View,
};
use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};

const HOME: &[&str] = &[
    "Documents/plan.ods",
    "Projects/film/script.txt",
    "Projects/contract.pdf",
    "Projects/logo.png",
    "Scratch/walk-01.mp4",
    "Scratch/walk-02.mp4",
    "studio-notes.txt",
    "recovery-codes.txt",
    "shopping.txt",
    ".hidden",
];

/// The home folder of the mock.
fn home() -> Stage {
    Stage::with(HOME, |service| {
        service.keeps(&["~/Documents", "~/Projects"]);
        service.includes("~/studio-notes.txt", false);
        service.includes("~/recovery-codes.txt", true);
        service.includes("~/Projects", false);
        service.includes("~/Projects/contract.pdf", true);
        service.computers = vec!["desktop".into(), "thinkpad".into()];
    })
}

// The desktop.

#[test]
fn a_doma_that_runs_from_a_drive_has_the_installer_on_its_desktop() {
    let mut s = home();
    s.files.show_desk();
    s.settle();
    let names = |s: &Stage| -> Vec<String> {
        let fixed = s.files.fixed();
        fixed.into_iter().map(|fixed| fixed.name).collect()
    };
    assert!(!names(&s).contains(&"Install Doma".into()));
    s.hears(News::Desk {
        desktop: true,
        projects: false,
        installer: true,
    });
    assert_eq!(names(&s), ["My Computer", "Home", "Install Doma", "Trash"]);
    assert_eq!(
        s.files.fixed()[0].key(),
        "/Doma",
        "it stays where it was put"
    );
    s.hold(|ask| *ask == Ask::Installer);
    s.files.open("desktop", "/Install Doma".as_ref());
    assert_eq!(s.files.asks(), [Ask::Installer]);
}

// At a glance.

#[test]
fn home_is_one_list_that_says_what_stays_and_what_goes() {
    let mut s = home();
    let home = s.open("~");
    assert_eq!((home.as_str(), s.title("~").as_str()), ("~", "Home"));
    assert_eq!(s.line("~", "Documents"), "Documents | Kept |  | 1 item");
    assert_eq!(
        s.line("~", "Projects"),
        "Projects | Kept | Included | 3 items"
    );
    assert_eq!(s.line("~", "Scratch"), "Scratch | Erased |  | 2 items");
    assert_eq!(
        s.line("~", "studio-notes.txt"),
        "studio-notes.txt | Kept | Included | 1 KB"
    );
    assert_eq!(
        s.line("~", "recovery-codes.txt"),
        "recovery-codes.txt | Kept | Encrypted | 1 KB"
    );
    assert_eq!(s.folder("~").status(), "6 items (2 temporary)");
    let words = "6 items, 2 of them temporary.";
    assert_eq!(s.status("~"), (words.into(), ""));
    assert_eq!(
        s.names("~"),
        [
            "Documents",
            "Projects",
            "Scratch",
            "recovery-codes.txt",
            "shopping.txt",
            "studio-notes.txt"
        ]
    );
}

#[test]
fn the_pane_is_about_what_is_selected() {
    let mut s = home();
    s.open("~");
    s.select("~", &["Scratch"]);
    let gone = "Temporary. It will be erased at the next restart.";
    assert_eq!(s.status("~"), (gone.into(), "temporary"));
    s.select("~", &["Projects"]);
    let kept = "Kept after a restart.";
    assert_eq!(s.status("~"), (kept.into(), "persistent"));
    s.select("~", &["Scratch", "shopping.txt"]);
    let gone = "Temporary. They will be erased at the next restart.";
    assert_eq!(s.status("~"), (gone.into(), "temporary"));
    s.select("~", &["Scratch", "Projects"]);
    let one = "One of them is temporary, and will be erased at the next restart.";
    assert_eq!(s.status("~"), (one.into(), ""));
    let projects = s.open_in("~", "Projects");
    let words = "3 items, none of them temporary.";
    assert_eq!(s.status(&projects), (words.into(), "persistent"));
    s.select(&projects, &["film"]);
    let words = "Kept after a restart, with Projects.";
    assert_eq!(s.status(&projects), (words.into(), "inherited"));
    assert_eq!(
        s.line(&projects, "contract.pdf"),
        "contract.pdf | Kept | Encrypted | 1 KB"
    );
}

#[test]
fn a_temporary_folder_says_so_and_names_what_is_kept_in_it() {
    let mut s = home();
    let scratch = s.open("~/Scratch");
    let words = "2 items, all of them temporary.";
    assert_eq!(s.status(&scratch), (words.into(), "temporary"));

    let mut s = Stage::with(&["Sample/Projects/a", "Sample/b"], |service| {
        service.keeps(&["~/Sample/Projects"])
    });
    s.open("~");
    s.select("~", &["Sample"]);
    assert_eq!(
        s.status("~").0,
        "Temporary. It will be erased at the next restart, except Projects."
    );
    let sample = s.open_in("~", "Sample");
    assert_eq!(s.folder(&sample).status(), "2 items (1 temporary)");
}

#[test]
fn outside_the_home_folder_the_profile_has_no_say() {
    let mut s = home();
    let elsewhere = tempfile::tempdir().unwrap();
    fs::write(elsewhere.path().join("a.txt"), "a").unwrap();
    let key = s.open(elsewhere.path().to_str().unwrap());
    assert_eq!(s.line(&key, "a.txt"), "a.txt |  |  | 1 KB");
    assert_eq!(s.item(&key, "a.txt", "explorer.keep-after-restart"), None);
    assert_eq!(s.item(&key, "a.txt", "explorer.include-in-repo"), None);
    s.select(&key, &[]);
    assert_eq!(s.status(&key), ("1 item.".into(), ""));
}

// Windows.

#[test]
fn one_window_goes_from_folder_to_folder_and_back() {
    let mut s = home();
    s.open("~");
    s.open_in("~", "Projects");
    s.open_in("~", "film");
    assert_eq!(
        (s.title("~").as_str(), s.files.windows().len()),
        ("film", 1)
    );
    s.click("~", "explorer.back");
    s.click("~", "explorer.back");
    assert_eq!(s.title("~"), "Home");
    assert_eq!(s.folder("~").chosen()[0].name, "Projects", "as it was left");
    assert!(s.command("~", "explorer.go.back").unwrap().off);
    s.click("~", "explorer.forward");
    assert_eq!(s.title("~"), "Projects");
    s.click("~", "explorer.up");
    assert_eq!(
        s.folder("~").chosen()[0].name,
        "Projects",
        "where it came from"
    );
    let names = |s: &Stage| -> Vec<String> {
        s.files
            .way_back("~")
            .into_iter()
            .map(|item| item.text)
            .collect()
    };
    assert_eq!(names(&s), ["Projects", "Home"]);
    s.click("~", "explorer.back.2");
    assert_eq!((s.title("~").as_str(), names(&s).len()), ("Home", 0));
    // Above Home is the computer, with the disk in it, and above the disk it is again.
    s.click("~", "explorer.up");
    assert_eq!(s.title("~"), "My Computer");
    s.select("~", &["0"]);
    s.click("~", "explorer.open");
    assert_eq!(s.title("~"), "Local Disk");
    assert_eq!(s.folder("~").path, std::path::Path::new("/"));
    s.click("~", "explorer.up");
    assert_eq!(s.title("~"), "My Computer");
    s.click("~", "explorer.trash");
    assert_eq!(s.title("~"), "Trash");
    s.click("~", "explorer.back");
    // Somebody types where to go.
    s.files.typed("~", "explorer.address", "~/Projects/film");
    s.click("~", "explorer.address.go");
    assert_eq!(s.title("~"), "film");
    // By its name, and by the one that it had first.
    for name in ["my computer", "Doma"] {
        s.files.typed("~", "explorer.address", name);
        s.click("~", "explorer.address.go");
        assert_eq!(s.title("~"), "My Computer");
        s.click("~", "explorer.back");
    }
    s.files.typed("~", "explorer.address", "~/nowhere");
    s.click("~", "explorer.address.go");
    assert_eq!(s.message().unwrap().0, "nowhere can't be opened.");
}

#[test]
fn free_space_is_only_said_of_the_drive_that_shows() {
    let mut s = home();
    s.open("~");
    let free = |s: &Stage| s.files.frame("~").free.is_some();
    assert!(free(&s));
    for elsewhere in ["explorer.up", "explorer.trash", "explorer.cleared-away"] {
        s.click("~", elsewhere);
        assert!(!free(&s), "{elsewhere}");
        s.click("~", "explorer.home");
        assert!(free(&s));
    }
}

#[test]
fn a_folder_that_shows_comes_to_the_front_and_another_window_is_a_choice() {
    let mut s = home();
    s.open("~");
    s.open("~/Projects");
    s.open("~");
    assert_eq!(s.files.take_raise().as_deref(), Some("~"));
    assert_eq!(s.files.windows().len(), 2);
    // A link to a folder leads to that folder, in the same window.
    symlink("Projects", s.path("~/way")).unwrap();
    s.until("the link shows", |s| s.names("~").contains(&"way".into()));
    s.open_in("~", "way");
    assert_eq!(
        (s.title("~").as_str(), s.files.windows().len()),
        ("Projects", 2)
    );
    s.click("~", "explorer.back");
    s.choose("~", "Projects", "explorer.open-in-new-window");
    assert_eq!(s.files.windows().len(), 3);
}

#[test]
fn the_tree_opens_the_way_and_follows_changes() {
    let mut s = home();
    s.open("~");
    s.click("~", "explorer.folders");
    let inside = |s: &Stage, folder: &str| -> Option<Vec<String>> {
        let node = doma_explorer::model::Node::Place(Place::Folder(s.path(folder)));
        let nodes = s.files.in_node(&node)?;
        Some(
            nodes
                .iter()
                .map(|node| s.files.name_of_node(node))
                .collect(),
        )
    };
    assert_eq!(
        inside(&s, "~").unwrap(),
        ["Documents", "Projects", "Scratch"]
    );
    assert_eq!(inside(&s, "~/Scratch"), None, "there are no folders in it");
    let projects = Place::Folder(s.path("~/Projects"));
    s.files.go("~", projects.clone());
    s.settle();
    assert_eq!(inside(&s, "~/Projects").unwrap(), ["film"]);
    fs::create_dir(s.path("~/Projects/site")).unwrap();
    s.until("the new folder shows", |s| {
        inside(s, "~/Projects").unwrap().len() == 2
    });
}

#[test]
fn a_search_goes_through_all_folders_below() {
    let mut s = home();
    // Otherwise the first thing in the Trash makes a folder in the home folder, and that is noticed.
    std::fs::create_dir_all(s.path("~/.local/share/Trash/files")).unwrap();
    s.open("~");
    s.click("~", "explorer.search");
    s.files.typed("~", "explorer.search.words", "SCRIPT");
    s.click("~", "explorer.search.start");
    assert_eq!(s.names("~"), ["Projects/film/script.txt"]);
    assert_eq!(s.folder("~").status(), "1 item found");
    let line = s.line("~", "Projects/film/script.txt");
    assert_eq!(line, "script.txt | Kept | Included | 1 KB");
    s.choose("~", "Projects/film/script.txt", "explorer.move-to-trash");
    s.until("it is gone", |s| s.names("~").is_empty());
    s.click("~", "explorer.search.close");
    assert_eq!(s.names("~").len(), 6);
}

#[test]
fn a_search_says_if_there_is_more_than_it_shows() {
    let mut s = Stage::new(&["many/"]);
    let file = |s: &Stage, i: usize| {
        fs::File::create(s.path("~/many").join(format!("file {i}"))).unwrap();
    };
    (0..2000).for_each(|i| file(&s, i));
    s.open("~");
    let search = |s: &mut Stage| {
        s.click("~", "explorer.search");
        s.files.typed("~", "explorer.search.words", "file");
        s.click("~", "explorer.search.start");
        let status = s.folder("~").status();
        s.click("~", "explorer.search.close");
        status
    };
    assert_eq!(search(&mut s), "2,000 items found");
    file(&s, 2000);
    assert_eq!(
        search(&mut s),
        "The first 2,000 items found. There are more."
    );
}

#[test]
fn what_was_done_to_files_can_be_taken_back() {
    let mut s = home();
    s.open("~");
    assert!(s.command("~", "explorer.undo-last").unwrap().off);
    s.files.rename_for_test("~", "shopping.txt", "list.txt");
    s.settle();
    s.choose("~", "list.txt", "explorer.move-to-trash");
    s.select("~", &["Scratch"]);
    s.click("~", "explorer.duplicate");
    s.select("~", &["Scratch copy"]);
    s.click("~", "explorer.move-to");
    s.files.choose_node(
        "choose",
        &doma_explorer::model::Node::Place(Place::Folder(s.path("~/Documents"))),
    );
    s.click("choose", "choose.go");
    assert!(s.exists("~/Documents/Scratch copy/walk-01.mp4"));
    let undo = |s: &mut Stage, words: &str| {
        assert_eq!(s.files.undo_words(), (words, true));
        s.click("~", "explorer.undo");
    };
    undo(&mut s, "Undo move");
    assert!(s.exists("~/Scratch copy") && !s.exists("~/Documents/Scratch copy"));
    undo(&mut s, "Undo copy");
    assert!(!s.exists("~/Scratch copy"));
    undo(&mut s, "Undo delete");
    assert!(s.exists("~/list.txt"));
    undo(&mut s, "Undo rename");
    assert!(s.exists("~/shopping.txt") && !s.exists("~/list.txt"));
    assert_eq!(s.files.undo_words(), ("Undo", false));
}

/// A window of the home folder and one of Scratch, with `a.txt` and `b.txt` in both and `c.txt` only at home.
fn two_folders() -> Stage {
    let mut s = Stage::new(&["a.txt", "b.txt", "c.txt", "Scratch/a.txt", "Scratch/b.txt"]);
    s.open("~");
    s.open("~/Scratch");
    s
}

const THREE: [&str; 3] = ["a.txt", "b.txt", "c.txt"];

/// Takes three files to Scratch. The first is replaced, the second skipped, and the third has nothing in its way.
fn bring_three(s: &mut Stage, cut: bool) {
    s.select("~", &THREE);
    s.click("~", if cut { "explorer.cut" } else { "explorer.copy" });
    s.click("~/Scratch", "explorer.paste");
    for answer in ["question.replace", "question.skip"] {
        let key = s.last().key.clone();
        s.click(&key, answer);
    }
    assert_eq!(s.text("~/Scratch/a.txt"), "this is a.txt\n");
    assert_eq!(s.text("~/Scratch/b.txt"), "this is Scratch/b.txt\n");
    assert!(s.exists("~/Scratch/c.txt"));
}

fn is_as_before(s: &Stage) {
    for name in THREE {
        assert_eq!(s.text(&format!("~/{name}")), format!("this is {name}\n"));
    }
    for name in ["a.txt", "b.txt"] {
        let text = s.text(&format!("~/Scratch/{name}"));
        assert_eq!(text, format!("this is Scratch/{name}\n"));
    }
    assert!(!s.exists("~/Scratch/c.txt"));
}

#[test]
fn undo_brings_back_what_was_replaced() {
    for cut in [false, true] {
        let mut s = two_folders();
        bring_three(&mut s, cut);
        assert_eq!(s.exists("~/a.txt"), !cut);
        s.click("~/Scratch", "explorer.undo");
        is_as_before(&s);
        assert_eq!(s.message(), None);
        assert_eq!(s.files.undo_words(), ("Undo", false));
        assert_eq!(s.names("~/Scratch"), ["a.txt", "b.txt"]);
    }
}

#[test]
fn undo_says_what_it_cant_bring_back_and_what_has_changed() {
    let mut s = two_folders();
    bring_three(&mut s, false);
    s.write("~/Scratch/c.txt", "an hour of work");
    s.click("~/Scratch", "explorer.undo");
    is_as_before(&s);
    let (text, more) = s.message().unwrap();
    assert_eq!(text, "c.txt was changed after it was copied.");
    assert_eq!(more, "It is in the Trash, with the changes.");
    let key = s.last().key.clone();
    s.files.close(&key);

    // Another program has emptied the Trash.
    bring_three(&mut s, false);
    fs::remove_dir_all(s.path("~/.local/share/Trash")).unwrap();
    s.click("~/Scratch", "explorer.undo");
    assert_eq!(s.text("~/Scratch/a.txt"), "this is a.txt\n");
    assert!(!s.exists("~/Scratch/c.txt"));
    let (text, more) = s.message().unwrap();
    assert_eq!(text, "Not everything went as planned.");
    assert_eq!(
        more,
        "a.txt: what it replaced isn't in the Trash any more, so nothing changed."
    );
}

#[test]
fn a_step_that_cant_be_taken_back_is_not_the_one_before() {
    for cut in [false, true] {
        let mut s = Stage::new(&["film/new.txt", "Scratch/film/old.txt", "list.txt"]);
        s.open("~");
        s.open("~/Scratch");
        s.files.rename_for_test("~", "list.txt", "shopping.txt");
        s.settle();
        s.select("~", &["film"]);
        s.click("~", if cut { "explorer.cut" } else { "explorer.copy" });
        s.click("~/Scratch", "explorer.paste");
        let key = s.last().key.clone();
        s.click(&key, "question.merge");
        assert!(s.exists("~/Scratch/film/new.txt"));
        let item = s.command("~", "explorer.undo-last").unwrap();
        assert_eq!((&*item.text, item.off), ("Can't undo merging", true));
        s.click("~/Scratch", "explorer.undo");
        assert!(s.exists("~/shopping.txt") && s.exists("~/Scratch/film/new.txt"));
        assert!(s.exists("~/Scratch/film/old.txt"));
        // What comes after it can be taken back, and then it is the last one again.
        s.click("~", "explorer.new-folder");
        assert_eq!(s.files.undo_words(), ("Undo new folder", true));
        s.click("~", "explorer.undo");
        assert!(!s.exists("~/New folder"));
        assert_eq!(s.files.undo_words(), ("Can't undo merging", false));
    }
}

#[test]
fn a_new_folder_that_isnt_empty_any_more_goes_with_a_word() {
    let mut s = Stage::new(&["a.txt"]);
    s.open("~");
    s.click("~", "explorer.new-folder");
    s.write("~/New folder/b.txt", "x");
    s.click("~", "explorer.undo");
    assert!(!s.exists("~/New folder"));
    let (text, more) = s.message().unwrap();
    assert_eq!(text, "New folder wasn't empty any more.");
    assert_eq!(more, "It is in the Trash, with everything in it.");
}

#[test]
fn a_new_name_that_cant_be_taken_back_leaves_undo_as_it_was() {
    let mut s = Stage::new(&["a.txt"]);
    s.open("~");
    let rename = |s: &mut Stage, from: &str, to: &str| {
        s.files.rename_for_test("~", from, to);
        s.settle();
    };
    rename(&mut s, "a.txt", "b.txt");
    s.write("~/a.txt", "another one");
    s.click("~", "explorer.undo");
    assert_eq!(s.text("~/b.txt"), "this is a.txt\n");
    assert_eq!(s.message().unwrap().0, "b.txt keeps its name.");
    // The next one to that name is a step of its own.
    fs::remove_file(s.path("~/a.txt")).unwrap();
    rename(&mut s, "b.txt", "a.txt");
    assert_eq!(s.files.undo_words(), ("Undo rename", true));
}

#[test]
fn what_leaves_the_trash_is_a_step_too() {
    let mut s = Stage::new(&["a.txt", "b.txt"]);
    s.open("~");
    s.choose("~", "a.txt", "explorer.move-to-trash");
    s.open("doma:explorer/trash");
    s.select("trash", &["0"]);
    s.click("trash", "trash.put-back");
    assert_eq!(s.files.undo_words(), ("Undo put back", true));
    s.click("trash", "explorer.undo");
    assert!(!s.exists("~/a.txt"));
    // Somebody else has emptied it.
    fs::remove_dir_all(s.path("~/.local/share/Trash")).unwrap();
    s.click("trash", "explorer.undo");
    let (text, more) = s.message().unwrap();
    assert_eq!(text, "a.txt didn't come back.");
    assert_eq!(more, "It isn't in the Trash any more.");

    s.choose("~", "b.txt", "explorer.move-to-trash");
    s.until("it is in the list", |s| s.files.trash_count() == 1);
    s.click("trash", "trash.empty");
    let key = s.last().key.clone();
    s.click(&key, "alert.erase");
    assert_eq!(s.files.undo_words(), ("Can't undo erasing", false));
}

/// The older one was left out of a repository that others read. Back in its place, it still is.
#[test]
fn the_rules_of_a_replaced_file_come_back_with_it() {
    for cut in [false, true] {
        let paths = &["codes.txt", "Projects/codes.txt", "Projects/x"];
        let mut s = Stage::with(paths, |service| {
            service.includes("~/Projects", false);
            service.leaves_out("~/Projects/codes.txt");
            service.includes("~/codes.txt", true);
        });
        s.open("~");
        s.open("~/Projects");
        s.select("~", &["codes.txt"]);
        s.click("~", if cut { "explorer.cut" } else { "explorer.copy" });
        s.click("~/Projects", "explorer.paste");
        let key = s.last().key.clone();
        s.click(&key, "question.replace");
        s.click("~/Projects", "explorer.undo");
        let older = "~/Projects/codes.txt";
        assert_eq!(s.text(older), "this is Projects/codes.txt\n");
        assert_eq!(s.service.rule(older), Some((false, false)), "cut: {cut}");
        assert_eq!(s.service.rule("~/codes.txt"), Some((true, true)));
    }
}

#[test]
fn a_window_opens_at_once_and_says_when_a_folder_is_slow() {
    let mut s = home();
    s.hold(|ask| matches!(ask, Ask::Read { .. }));
    let key = s.open("~/Scratch");
    assert_eq!(s.folder(&key).reading, Reading::Early);
    s.time_passes();
    assert_eq!(s.folder(&key).reading, Reading::Slow);
    s.release();
    assert_eq!(s.folder(&key).reading, Reading::Ready);
    assert_eq!(s.names(&key).len(), 2);
}

#[test]
fn a_folder_that_cant_be_read_says_why_and_one_that_vanishes_is_left() {
    let mut s = home();
    let key = s.open("~/nowhere");
    assert!(!s.is_open(&key) || matches!(s.last().what, Show::Alert(_)));
    let (text, more) = s.message().unwrap();
    assert_eq!(text, "nowhere can't be opened.");
    assert_eq!(more, "There is no such folder or file.");
    let scratch = s.open("~/Scratch");
    fs::remove_dir_all(s.path("~/Scratch")).unwrap();
    s.until("the window goes up", |s| s.title(&scratch) == "Home");
}

#[test]
fn a_wrong_address_gets_the_right_answer() {
    let mut s = home();
    s.open("~");
    let mut says = |address: &str| {
        s.files.typed("~", "explorer.address", address);
        s.click("~", "explorer.address.go");
        let said = s.message().unwrap();
        let key = s.last().key.clone();
        s.files.close(&key);
        said
    };
    for nothing in [
        "Scrach",
        "~/Scratch/nothing",
        "/no/such/place",
        "file:///no/such",
    ] {
        let (text, more) = says(nothing);
        let name = nothing.rsplit('/').next().unwrap();
        assert_eq!(text, format!("{name} can't be opened."));
        assert_eq!(more, "There is no such folder or file.");
    }
    for (address, scheme) in [("smb://server/share", "smb"), ("ftp://server/file", "ftp")] {
        let (text, more) = says(address);
        assert_eq!(text, format!("{address} can't be opened."));
        let why = format!("Explorer doesn't open addresses that begin with {scheme}://.");
        assert_eq!(more, why);
    }
}

#[test]
fn changes_by_other_programs_show_by_themselves() {
    let mut s = home();
    s.open("~");
    s.select("~", &["shopping.txt"]);
    s.write("~/Scratch/walk-03.mp4", "x");
    s.until("the count goes up", |s| {
        s.line("~", "Scratch").ends_with("3 items")
    });
    s.write("~/new.txt", "x");
    s.until("the new file shows", |s| {
        s.names("~").contains(&"new.txt".into())
    });
    assert_eq!(s.folder("~").selected.len(), 1);
    fs::remove_file(s.path("~/shopping.txt")).unwrap();
    s.until("the selection forgets it", |s| {
        s.folder("~").selected.is_empty()
    });
}

#[test]
fn a_folder_remembers_how_it_looks() {
    let mut s = home();
    s.open("~/Scratch");
    s.click("~/Scratch", "explorer.view.details");
    s.files
        .place_icon("~/Scratch", "walk-01.mp4".as_ref(), (120, 40));
    s.files.resized("~/Scratch", (500.0, 292.0));
    s.files.close("~/Scratch");
    s.open("~/Scratch");
    let look = &s.folder("~/Scratch").look;
    assert_eq!(look.view, View::Details);
    assert_eq!(s.files.frame("~/Scratch").size, Some((500.0, 292.0)));
    assert_eq!(look.places["walk-01.mp4"], (120, 40));
    // Also after a restart, and under a new name.
    s.open("~");
    s.files.rename_for_test("~", "Scratch", "Walks");
    s.settle();
    assert_eq!(s.title("~/Scratch"), "Walks");
    let mut s = s.restart();
    let walks = s.open("~/Walks");
    assert_eq!(s.folder(&walks).look.view, View::Details);
    s.files.rename_for_test(&walks, "walk-01.mp4", "first.mp4");
    s.settle();
    assert_eq!(s.folder(&walks).look.places["first.mp4"], (120, 40));
    let mut s = s.restart();
    let walks = s.open("~/Walks");
    assert_eq!(s.folder(&walks).look.places["first.mp4"], (120, 40));
}

#[test]
fn the_same_windows_come_back_after_a_restart() {
    let mut s = home();
    s.open("~/Documents");
    s.click("~/Documents", "explorer.up");
    s.open("~/Projects");
    s.select("~/Documents", &["Scratch"]);
    s.click("~/Documents", "explorer.rename");
    s.files.typed("~/Documents", "explorer.rename.name", "Scra");
    let mut s = s.restart();
    s.settle();
    // It shows the folder above, and the compositor still knows it by the one it was opened with.
    assert!(s.is_open("~/Documents") && s.is_open("~/Projects"));
    assert_eq!(s.status("~/Documents").1, "temporary");
    assert_eq!(s.files.renaming("~/Documents").unwrap().name, "Scra");
    s.click("~/Documents", "explorer.back");
    assert_eq!(s.title("~/Documents"), "Documents");
    // A state from another version, with things that nobody knows here.
    let odd = r#"{"open":[{"key":"~","future":1},{"key":"../x"}],"works":7,"x":[]}"#;
    assert!(serde_json::from_str::<doma_explorer::model::Saved>(odd).is_err());
    let odd = r#"{"open":[{"key":"~","future":1},{"key":"../x"}],"folders":7,"x":[]}"#;
    assert_eq!(
        serde_json::from_str::<doma_explorer::model::Saved>(odd)
            .unwrap()
            .open
            .len(),
        2
    );
}

#[test]
fn a_column_sorts_and_turns_around() {
    let mut s = Stage::new(&["b.txt", "a10.txt", "a9.txt", "Z/", ".x"]);
    s.write("~/a9.txt", &"x".repeat(5000));
    s.open("~");
    assert_eq!(s.names("~"), ["Z", "a9.txt", "a10.txt", "b.txt"]);
    s.click("~", "explorer.sort.size");
    assert_eq!(s.names("~"), ["Z", "b.txt", "a10.txt", "a9.txt"]);
    s.click("~", "explorer.sort.size");
    assert_eq!(s.names("~")[1], "a9.txt");
    s.click("~", "explorer.sort.name");
    s.click("~", "explorer.hidden-files");
    assert_eq!(s.names("~"), ["Z", ".x", "a9.txt", "a10.txt", "b.txt"]);
}

#[test]
fn ten_thousand_files_are_no_reason_to_wait() {
    let s = &mut Stage::with(&["many/"], |service| {
        service.keeps(&["~/Documents", "~/.config", "~/.ssh", "~/Projects"]);
        service.includes("~/many/f77", false);
    });
    for i in 0..10_000 {
        fs::File::create(s.path("~/many").join(format!("f{i}"))).unwrap();
    }
    s.open("~/many");
    let start = std::time::Instant::now();
    s.click("~/many", "explorer.sort.changed");
    assert_eq!(s.names("~/many").len(), 10_000);
    // Generous, because the build isn't optimized and others use the computer, too.
    assert!(start.elapsed().as_millis() < 1500, "{:?}", start.elapsed());
}

// Keep after restart.

#[test]
fn keeping_a_folder_shows_progress_and_ends_with_one_rule() {
    let mut s = home();
    s.service.quick = false;
    s.open("~");
    s.choose("~", "Scratch", "explorer.keep-after-restart");
    assert_eq!(s.status("~"), ("Copying the files, 0%".into(), "temporary"));
    s.moving(Moving::Copying, 50, 100);
    assert_eq!(s.status("~").0, "Copying the files, 31%");
    s.moving(Moving::Checking, 100, 100);
    assert_eq!(s.status("~").0, "Checking the copy, 96%");
    // Files that changed are copied again. The bar doesn't go back.
    s.moving(Moving::Copying, 1, 100);
    assert_eq!(s.status("~").0, "Copying the files, 96%");
    s.moving(Moving::Switching, 0, 0);
    assert_eq!(s.status("~"), ("Switching over, 97%".into(), "temporary"));
    s.service.setup.keep.folders.push("~/Scratch".into());
    let done = s.service.job(1, JobState::Done);
    s.hears(News::Job(done));
    assert_eq!(
        s.status("~"),
        ("Kept after a restart.".into(), "persistent")
    );
    assert!(s.files.keeping().is_empty());
}

#[test]
fn a_job_that_ends_before_anybody_knows_its_name_counts() {
    let mut s = home();
    s.open("~");
    s.choose("~", "Scratch", "explorer.keep-after-restart");
    assert_eq!(s.status("~").1, "persistent");
    assert_eq!(s.service.kept(), ["~/Documents", "~/Projects", "~/Scratch"]);
}

#[test]
fn a_waiting_job_from_an_older_service_is_not_copying() {
    let mut s = home();
    s.service.quick = false;
    s.open("~");
    s.choose("~", "Scratch", "explorer.keep-after-restart");
    let waiting = s.service.job(1, JobState::Waiting);
    s.hears(News::Job(waiting));
    assert_eq!(s.status("~").0, "Waiting for a program to close its files");
    assert_eq!(s.files.keeping()["~/Scratch"].percent(), 99);
    s.hears(News::Job(s.service.job(1, JobState::Running)));
    assert!(s.waits("~").is_empty());
    assert_eq!(s.status("~").0, "Copying the files, 99%");
}

#[test]
fn a_folder_that_waits_lists_each_process_with_its_pid() {
    let mut s = home();
    s.service.quick = false;
    s.open("~");
    s.choose("~", "Scratch", "explorer.keep-after-restart");
    let wait = |s: &mut Stage, all: &[&str]| {
        let all = all.iter().map(|one| one.to_string()).collect();
        s.moving(Moving::Waiting(all), 0, 0);
    };
    wait(&mut s, &["Blender"]);
    // No message box. The bar stays, and the rows hold the names.
    assert_eq!(s.message(), None);
    assert_eq!(s.status("~").0, "Waiting for Blender to close its files");
    assert_eq!(s.waits("~"), ["\u{2022} Blender"]);
    // Names once, and the rows in the order they came.
    wait(
        &mut s,
        &[
            "rustc (43123)",
            "cargo (38219)",
            "rustc (43127)",
            "Odd (name) (7)",
        ],
    );
    assert_eq!(
        s.status("~").0,
        "Waiting for rustc, cargo and Odd (name) to close their files"
    );
    assert_eq!(
        s.waits("~"),
        [
            "\u{2022} rustc (43123)",
            "\u{2022} cargo (38219)",
            "\u{2022} rustc (43127)",
            "\u{2022} Odd (name) (7)"
        ]
    );
    wait(
        &mut s,
        &[
            "a (1)", "a (2)", "b (3)", "c (4)", "d (5)", "e (6)", "f (7)", "g (8)", "h (9)",
        ],
    );
    let rows = s.waits("~");
    assert_eq!(rows.len(), 7);
    assert_eq!(rows[5], "\u{2022} e (6)");
    assert_eq!(rows[6], "\u{2022} and 3 more");
    // None known.
    wait(&mut s, &[]);
    assert_eq!(s.status("~").0, "Waiting for a program to close its files");
    assert!(s.waits("~").is_empty());
    // It closes them, and the rows go.
    wait(&mut s, &["cargo (1)"]);
    s.moving(Moving::Switching, 0, 0);
    assert!(s.waits("~").is_empty());
    // Or the owner has enough of it.
    wait(&mut s, &["cargo (1)", "rustc (2)"]);
    s.choose("~", "Scratch", "explorer.stop-copying");
    assert_eq!(s.sent, [Ask::Cancel("job-1".into())]);
    let stopped = s.service.job(1, JobState::Cancelled);
    s.hears(News::Job(stopped));
    assert_eq!(
        s.status("~").0,
        "Temporary. It will be erased at the next restart."
    );
    assert!(s.waits("~").is_empty());
}

#[test]
fn a_refusal_and_a_vanished_service_are_sentences() {
    let mut s = home();
    s.open("~");
    s.service.refuses = Some("~/Scratch is a link. Keep the folder it leads to: ~/Real.".into());
    s.choose("~", "Scratch", "explorer.keep-after-restart");
    let (text, more) = s.message().unwrap();
    assert_eq!(text, "Scratch couldn't be kept.");
    assert_eq!(
        more,
        "~/Scratch is a link. Keep the folder it leads to: ~/Real."
    );
    let key = s.last().key.clone();
    s.click(&key, "alert.ok");
    s.service.refuses = None;
    s.service.quick = false;
    s.choose("~", "Scratch", "explorer.keep-after-restart");
    s.hears(News::Service(false));
    assert_eq!(
        s.message().unwrap().0,
        "Doma lost sight of Scratch on the way."
    );
    assert_eq!(s.status("~").1, "temporary");
    // What is known stays known.
    assert_eq!(
        s.line("~", "Projects"),
        "Projects | Kept | Included | 3 items"
    );
}

#[test]
fn without_a_profile_nothing_is_claimed() {
    let mut s = home();
    s.service.refuses = Some("there is no profile yet".into());
    let mut s = s.restart();
    s.open("~");
    assert_eq!(s.line("~", "Scratch"), "Scratch |  |  | 2 items");
    assert_eq!(
        s.status("~"),
        (
            "6 items. Doma can't say what is kept. There is no profile yet.".into(),
            ""
        )
    );
    assert!(
        s.item("~", "Scratch", "explorer.include-in-repo")
            .unwrap()
            .off
    );
    // Everyday work goes on.
    s.choose("~", "shopping.txt", "explorer.duplicate");
    assert!(s.exists("~/shopping copy.txt"));
    // And it is found out as soon as somebody knows.
    s.service.refuses = None;
    s.hears(News::Service(true));
    assert_eq!(s.line("~", "Scratch"), "Scratch | Erased |  | 2 items");
}

#[test]
fn a_profile_that_couldnt_be_read_is_read_again() {
    let mut s = home();
    let known = "Scratch | Erased |  | 2 items";
    for again in ["explorer.try-again", "explorer.open-in-new-window"] {
        s.service.refuses = Some("the part of Doma that looks after your profile is busy".into());
        s = s.restart();
        s.open("~");
        assert_eq!(s.line("~", "Scratch"), "Scratch |  |  | 2 items");
        // It is fine again, and nobody says so.
        s.service.refuses = None;
        s.select("~", &["Scratch"]);
        s.click("~", again);
        assert_eq!(s.line("~", "Scratch"), known, "{again}");
    }
    // The answer can also be late.
    s.hold(|ask| matches!(ask, Ask::Setup));
    let mut s = s.restart_held();
    s.open("~");
    s.hears(News::Setup(Err("it doesn't answer".into())));
    assert_eq!(s.line("~", "Scratch"), "Scratch |  |  | 2 items");
    s.release();
    assert_eq!(s.line("~", "Scratch"), known);
}

#[test]
fn what_is_kept_already_offers_no_second_rule() {
    let mut s = home();
    s.open("~/Projects");
    let keep = "explorer.keep-after-restart";
    let item = s.item("~/Projects", "film", keep).unwrap();
    assert!(item.off && item.ticked == Some(true));
    s.open("~");
    let item = s.item("~", "studio-notes.txt", keep).unwrap();
    assert!(item.off && item.ticked == Some(true));
    let item = s.item("~", "Documents", keep).unwrap();
    assert!(!item.off && item.ticked == Some(true));
}

#[test]
fn a_directory_or_link_replacing_a_kept_file_is_temporary() {
    let mut s = Stage::with(&["folder/child", "note"], |service| {
        service.setup.keep.files = vec!["~/folder".into(), "~/link".into()];
    });
    std::os::unix::fs::symlink("note", s.path("~/link")).unwrap();
    s.open("~");
    for name in ["folder", "link"] {
        assert!(
            s.line("~", name).contains("Erased"),
            "{}",
            s.line("~", name)
        );
        assert_eq!(
            s.item("~", name, "explorer.keep-after-restart")
                .unwrap()
                .ticked,
            Some(false)
        );
    }
}

#[test]
fn kept_file_stays_in_place_follows_a_rename_and_returns_with_undo() {
    let mut s = home();
    s.open("~");
    let keep = "explorer.keep-after-restart";
    s.choose("~", "shopping.txt", keep);
    assert_eq!(s.message(), None);
    assert!(s.exists("~/shopping.txt"));
    assert_eq!(s.service.rule("~/shopping.txt"), None);
    assert_eq!(s.service.setup.keep.files, ["~/shopping.txt"]);
    let item = s.item("~", "shopping.txt", keep).unwrap();
    assert!(!item.off && item.ticked == Some(true));
    s.choose("~", "shopping.txt", "explorer.rename");
    s.files.typed("~", "explorer.rename.name", "list.txt");
    s.files.end_rename("~", true);
    s.settle();
    assert_eq!(s.service.setup.keep.files, ["~/list.txt"]);
    s.choose("~", "list.txt", "explorer.move-to-trash");
    assert!(s.service.setup.keep.files.is_empty());
    s.click("~", "explorer.undo");
    assert!(s.exists("~/list.txt"));
    assert_eq!(s.service.setup.keep.files, ["~/list.txt"]);
    s.choose("~", "list.txt", keep);
    assert!(s.service.setup.keep.files.is_empty());
}

#[test]
fn stop_keeping_says_when_the_files_go() {
    let mut s = home();
    s.open("~");
    // What is in the repository stays anyway.
    let item = s.item("~", "Projects", "explorer.keep-after-restart");
    assert!(item.is_some_and(|item| item.off && item.ticked == Some(true)));
    s.choose("~", "Documents", "explorer.keep-after-restart");
    assert_eq!(s.line("~", "Documents"), "Documents | Erased |  | 1 item");
    let words = "No longer kept. It will be erased at the next restart.";
    assert_eq!(s.status("~"), (words.into(), "temporary"));
    // Explorer that starts later finds out by asking.
    let mut s = s.restart();
    s.open("~");
    s.select("~", &["Documents"]);
    assert_eq!(s.status("~"), (words.into(), "temporary"));
}

// Include in repository and Encrypted.

#[test]
fn with_one_computer_a_click_is_enough() {
    let mut s = Stage::new(&["test.txt", "b/c.txt"]);
    s.open("~");
    s.choose("~", "test.txt", "explorer.include-in-repo");
    assert!(!s.is_open("include"));
    assert_eq!(s.service.rule("~/test.txt"), Some((true, false)));
    assert_eq!(s.line("~", "test.txt"), "test.txt | Kept | Included | 1 KB");
    let ticked = |s: &mut Stage, id| s.item("~", "test.txt", id).unwrap().ticked;
    assert_eq!(ticked(&mut s, "explorer.include-in-repo"), Some(true));
    s.choose("~", "test.txt", "explorer.encrypted");
    assert_eq!(s.service.rule("~/test.txt"), Some((true, true)));
    assert_eq!(ticked(&mut s, "explorer.encrypted"), Some(true));
    s.choose("~", "test.txt", "explorer.encrypted");
    assert_eq!(s.service.rule("~/test.txt"), Some((true, false)));
    s.choose("~", "test.txt", "explorer.include-in-repo");
    assert_eq!(s.service.rule("~/test.txt"), None);
}

#[test]
fn files_that_look_secret_get_a_hint() {
    let mut s = Stage::new(&[".env", "deploy", "film/notes.txt", "film/id_ed25519"]);
    s.write("~/deploy", "-----BEGIN OPENSSH PRIVATE KEY-----\nabc\n");
    s.write("~/film/id_ed25519", "x");
    fs::File::create(s.path("~/film/trailer.mp4"))
        .unwrap()
        .set_len(48_000_000)
        .unwrap();
    s.open("~");
    s.click("~", "explorer.hidden-files");
    // By its name, before anybody has looked inside.
    s.hold(|ask| matches!(ask, Ask::Inspect { .. }));
    s.choose("~", ".env", "explorer.include-in-repo");
    let Show::Include(include) = &s.last().what else {
        panic!()
    };
    assert!(include.encrypted && !include.silent);
    assert_eq!(
        include.hints(),
        ["This file looks like it holds keys or passwords. Doma suggests encrypting it."]
    );
    s.click("include", "include.cancel");
    s.release();
    // By what is in it. The question opens although there is only one computer.
    s.choose("~", "deploy", "explorer.include-in-repo");
    let Show::Include(include) = &s.last().what else {
        panic!()
    };
    assert!(include.encrypted && !include.silent);
    // The owner has the last word.
    s.click("include", "include.encrypted");
    s.click("include", "include.confirm");
    assert_eq!(s.service.rule("~/deploy"), Some((true, false)));
    // Inside a folder, only the files that need it are encrypted.
    s.choose("~", "film", "explorer.include-in-repo");
    let Show::Include(include) = &s.last().what else {
        panic!()
    };
    assert_eq!(
        include.hints(),
        [
            "id_ed25519 looks like it holds keys or passwords.",
            "trailer.mp4 (48 MB) is large. Git keeps every version of it, and your Git host may refuse it.",
        ]
    );
    s.click("include", "include.confirm");
    assert_eq!(s.service.rule("~/film"), Some((true, false)));
    assert_eq!(s.service.rule("~/film/id_ed25519"), Some((true, true)));
}

#[test]
fn one_file_can_stay_out_of_an_included_folder() {
    let mut s = home();
    s.open("~/Projects");
    s.choose("~/Projects", "logo.png", "explorer.include-in-repo");
    assert_eq!(s.service.rule("~/Projects/logo.png"), Some((false, false)));
    assert_eq!(
        s.line("~/Projects", "logo.png"),
        "logo.png | Kept |  | 1 KB"
    );
}

// Everyday work.

#[test]
fn entries_follow_a_new_name() {
    let mut s = home();
    s.open("~");
    s.select("~", &["studio-notes.txt"]);
    s.click("~", "explorer.rename");
    let problem = |s: &mut Stage, name: &str| {
        s.files.typed("~", "explorer.rename.name", name);
        let rename = s.files.renaming("~").unwrap();
        (s.files.name_problem(rename), s.files.can_rename(rename))
    };
    assert_eq!(
        problem(&mut s, "shopping.txt"),
        ("There is one by that name already.", false)
    );
    assert_eq!(
        problem(&mut s, "a/b"),
        ("A name can't have a slash in it.", false)
    );
    assert_eq!(problem(&mut s, "  "), ("", false));
    assert_eq!(problem(&mut s, "notes.txt"), ("", true));
    s.files.end_rename("~", true);
    s.settle();
    assert!(s.exists("~/notes.txt") && !s.exists("~/studio-notes.txt"));
    assert_eq!(
        s.line("~", "notes.txt"),
        "notes.txt | Kept | Included | 1 KB"
    );
    assert_eq!(s.service.rule("~/studio-notes.txt"), None);
    assert_eq!(s.folder("~").chosen()[0].name, "notes.txt");
    assert_eq!(s.files.renaming("~"), None);
    // A name that is taken is said, and changes nothing.
    s.click("~", "explorer.rename");
    s.files.typed("~", "explorer.rename.name", "shopping.txt");
    s.files.end_rename("~", true);
    assert_eq!(s.message().unwrap().0, "There is one by that name already.");
    assert!(s.exists("~/notes.txt"));
}

#[test]
fn windows_and_rules_below_follow_a_folder() {
    let mut s = home();
    s.open("~");
    s.open("~/Projects");
    s.open("~/Projects/film");
    s.files.rename_for_test("~", "Projects", "Work");
    s.settle();
    assert_eq!(s.title("~/Projects"), "Work");
    assert_eq!(s.names("~/Projects/film"), ["script.txt"]);
    assert_eq!(s.service.rule("~/Work/contract.pdf"), Some((true, true)));
    assert_eq!(s.service.kept(), ["~/Documents", "~/Work"]);
    s.write("~/Work/film/new.txt", "x");
    s.until("the window follows", |s| {
        s.names("~/Projects/film").len() == 2
    });
}

#[test]
fn copy_and_paste_asks_before_it_replaces() {
    let mut s = home();
    s.open("~");
    s.open("~/Scratch");
    s.write("~/Scratch/shopping.txt", "the older one");
    s.select("~", &["shopping.txt"]);
    s.click("~", "explorer.copy");
    s.click("~/Scratch", "explorer.paste");
    let Show::Question(work) = s.last().what else {
        panic!("{:?}", s.last())
    };
    assert_eq!(s.title(&s.last().key), "Copy shopping.txt");
    assert!(!s.files.works()[&work].several);
    let key = s.last().key.clone();
    s.click(&key, "question.replace");
    assert_eq!(s.text("~/Scratch/shopping.txt"), "this is shopping.txt\n");
    assert!(s.exists("~/shopping.txt"));
    assert_eq!(s.folder("~/Scratch").chosen()[0].name, "shopping.txt");
    // The older one is in the Trash.
    s.open("doma:explorer/trash");
    let Show::Trash(list) = &s.files.window("trash").unwrap().what else {
        panic!()
    };
    assert_eq!(list.count(), 1);
    // Pasting where it came from makes a second one, without a question.
    s.click("~", "explorer.paste");
    assert_eq!(s.text("~/shopping 2.txt"), "this is shopping.txt\n");
}

#[test]
fn closing_a_question_skips_and_stop_stops() {
    let mut s = home();
    s.open("~");
    for name in ["Scratch/walk-01.mp4", "Scratch/walk-02.mp4"] {
        fs::copy(
            s.path(&format!("~/{name}")),
            s.path(&format!("~/{}", &name[8..])),
        )
        .unwrap();
    }
    s.open("~/Scratch");
    s.select("~/Scratch", &["walk-01.mp4", "walk-02.mp4"]);
    s.click("~/Scratch", "explorer.cut");
    let row = |s: &Stage| {
        let folder = s.folder("~/Scratch");
        s.files.row(folder, &folder.entries[0], &now()).cut
    };
    assert!(row(&s));
    s.click("~", "explorer.paste");
    let key = s.last().key.clone();
    s.files.close(&key);
    s.settle();
    let key = s.last().key.clone();
    assert!(
        matches!(s.last().what, Show::Question(_)),
        "the second file has a question of its own"
    );
    s.click(&key, "question.stop");
    assert!(s.files.works().is_empty());
    assert!(s.exists("~/Scratch/walk-01.mp4") && s.exists("~/Scratch/walk-02.mp4"));
}

#[test]
fn long_work_shows_how_far_it_is_and_short_work_doesnt() {
    let mut s = home();
    s.open("~");
    s.hold(|ask| matches!(ask, Ask::Transfer { .. }));
    s.choose("~", "Projects", "explorer.duplicate");
    assert_eq!(s.files.windows().len(), 1);
    s.time_passes();
    let key = s.last().key.clone();
    let Show::Progress(work) = s.last().what else {
        panic!()
    };
    assert_eq!(s.title(&key), "Copy Projects");
    // Closing the window doesn't end the work.
    s.files.close(&key);
    assert!(s.files.is_busy() && s.files.works()[&work].hidden);
    s.release();
    assert!(s.exists("~/Projects copy/film/script.txt") && !s.files.is_busy());
    // A copy is a new folder. It isn't in the repository, and nobody keeps it.
    assert_eq!(
        s.line("~", "Projects copy"),
        "Projects copy | Erased |  | 3 items"
    );
    s.time_passes();
    assert_eq!(s.files.windows().len(), 1);
}

#[test]
fn progress_never_covers_a_question() {
    let mut s = home();
    s.open("~");
    s.open("~/Scratch");
    s.write("~/Scratch/shopping.txt", "the older one");
    s.select("~", &["shopping.txt", "studio-notes.txt"]);
    s.click("~", "explorer.copy");
    s.click("~/Scratch", "explorer.paste");
    let question = s.last().key.clone();
    let shows = |s: &Stage| {
        let shows = |w: &&doma_explorer::model::Window| matches!(w.what, Show::Progress(_));
        s.files.windows().iter().filter(shows).count()
    };
    // Something else that takes long doesn't cover it either.
    s.hold(|ask| matches!(ask, Ask::Transfer { .. }));
    s.choose("~", "Projects", "explorer.duplicate");
    s.time_passes();
    assert_eq!((shows(&s), &s.last().key), (0, &question));
    s.click(&question, "question.skip");
    assert_eq!(shows(&s), 0, "it may be over in a moment");
    s.time_passes();
    assert_eq!(shows(&s), 1);
    s.release();
    assert_eq!(shows(&s), 0);
    assert!(s.exists("~/Projects copy") && s.exists("~/Scratch/studio-notes.txt"));
}

#[test]
fn work_that_was_cut_off_is_named_and_leaves_nothing_behind() {
    let mut s = home();
    s.open("~");
    s.open("~/Scratch");
    // It waits in the middle of the folder, because one file can't be read.
    let locked = s.path("~/Projects/film/script.txt");
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o0)).unwrap();
    s.select("~", &["Projects"]);
    s.click("~", "explorer.copy");
    s.click("~/Scratch", "explorer.paste");
    assert!(matches!(s.last().what, Show::Question(_)));
    let half = |s: &Stage| {
        let names = fs::read_dir(s.path("~/Scratch")).unwrap();
        let names = names.map(|entry| entry.unwrap().file_name().into_string().unwrap());
        names.filter(|n| n.starts_with(".doma-")).count()
    };
    assert_eq!(half(&s), 1);
    let saved = s.files.save("boot").works;
    assert_eq!((saved.len(), saved[0].into.as_str()), (1, "~/Scratch"));
    let unfinished = saved[0].unfinished.clone().unwrap();
    assert!(unfinished.starts_with("~/Scratch/.doma-unfinished-"));

    // As if the power had failed: nobody has stopped anything.
    let s = s.restart();
    assert_eq!(half(&s), 0);
    assert_eq!(s.names("~/Scratch"), ["walk-01.mp4", "walk-02.mp4"]);
    let (text, more) = s.message().unwrap();
    assert_eq!(text, "Projects wasn't copied to Scratch.");
    assert_eq!(
        more,
        "Explorer ended before that was done. No file is lost. The originals are as they were. Copy what is missing once \
         more."
    );
    assert_eq!(s.title(&s.last().key), "Copy Projects");
    // Once is enough.
    assert_eq!(s.files.save("boot").works, []);
    assert_eq!(s.restart().message(), None);
}

#[test]
fn at_the_end_of_files_a_copy_is_taken_back() {
    let mut s = home();
    s.open("~/Scratch");
    let locked = s.path("~/Projects/film/script.txt");
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o0)).unwrap();
    s.open("~");
    s.select("~", &["Projects"]);
    s.click("~", "explorer.copy");
    s.click("~/Scratch", "explorer.paste");
    assert!(matches!(s.last().what, Show::Question(_)));
    s.end();
    let left = fs::read_dir(s.path("~/Scratch")).unwrap().count();
    assert_eq!(left, 2, "only the two films are there");
}

#[test]
fn new_folder_is_selected_where_it_appears() {
    let mut s = home();
    s.open("~");
    s.click("~", "explorer.new-folder");
    s.click("~", "explorer.new-folder");
    assert!(s.exists("~/New folder 2"));
    assert_eq!(
        s.status("~").0,
        "Temporary. It will be erased at the next restart."
    );
    assert_eq!(s.folder("~").chosen()[0].name, "New folder 2");
    // Its name can be typed at once.
    assert_eq!(s.files.renaming("~").unwrap().name, "New folder 2");
}

#[test]
fn the_trash_gives_files_and_their_rules_back() {
    let mut s = home();
    s.open("~");
    s.choose("~", "recovery-codes.txt", "explorer.move-to-trash");
    assert!(!s.exists("~/recovery-codes.txt"));
    assert_eq!(s.service.rule("~/recovery-codes.txt"), None);
    s.open("doma:explorer/trash");
    s.write("~/recovery-codes.txt", "another one by now");
    s.select("trash", &["0"]);
    s.click("trash", "trash.put-back");
    assert_eq!(
        s.text("~/recovery-codes 2.txt"),
        "this is recovery-codes.txt\n"
    );
    assert_eq!(s.service.rule("~/recovery-codes 2.txt"), Some((true, true)));
    assert_eq!(s.text("~/recovery-codes.txt"), "another one by now");
    // A kept folder is kept again.
    s.choose("~", "Documents", "explorer.move-to-trash");
    assert_eq!(s.service.kept(), ["~/Projects"]);
    s.select("trash", &["0"]);
    s.click("trash", "trash.put-back");
    assert_eq!(s.service.kept(), ["~/Projects", "~/Documents"]);
}

/// Both at once, and the rule would go away right after it was written. The next restart would erase the folder.
#[test]
fn a_folder_that_comes_back_at_once_is_kept_again_only_after_that_has_stopped() {
    let mut s = home();
    s.open("~");
    s.open("doma:explorer/trash");
    s.hold(|ask| matches!(ask, Ask::StopKeeping(_)));
    s.choose("~", "Documents", "explorer.move-to-trash");
    s.select("trash", &["0"]);
    s.click("trash", "trash.put-back");
    assert!(s.exists("~/Documents"));
    s.release();
    s.settle();
    assert_eq!(s.service.kept(), ["~/Projects", "~/Documents"]);
}

#[test]
fn emptying_the_trash_asks_and_erases_only_what_was_there() {
    let mut s = home();
    s.open("~");
    s.choose("~", "shopping.txt", "explorer.move-to-trash");
    s.choose("~", "Scratch", "explorer.move-to-trash");
    s.open("doma:explorer/trash");
    s.click("trash", "trash.empty");
    assert_eq!(s.message().unwrap().0, "Erase these 2 items for good?");
    let key = s.last().key.clone();
    s.choose("~", "studio-notes.txt", "explorer.move-to-trash");
    // The list has three rows now, and the owner has seen the question about two of them.
    let Show::Trash(list) = &s.files.window("trash").unwrap().what else {
        panic!()
    };
    assert_eq!(list.count(), 3);
    s.click(&key, "alert.erase");
    let Show::Trash(list) = &s.files.window("trash").unwrap().what else {
        panic!()
    };
    assert_eq!(list.count(), 1, "what came in after the question stays");
}

#[test]
fn an_encrypted_file_that_becomes_readable_is_pointed_out() {
    let mut s = Stage::with(&["safe/pin.txt", "Projects/a"], |service| {
        service.includes("~/safe", true);
        service.includes("~/Projects", false);
    });
    s.open("~/safe");
    s.open("~/Projects");
    s.select("~/safe", &["pin.txt"]);
    s.click("~/safe", "explorer.cut");
    s.click("~/Projects", "explorer.paste");
    assert_eq!(
        s.message().unwrap().0,
        "pin.txt is in your repo without encryption."
    );
    let key = s.last().key.clone();
    s.click(&key, "alert.encrypt-it");
    assert_eq!(s.service.rule("~/Projects/pin.txt"), Some((true, true)));
}

#[test]
fn a_copy_is_no_more_open_than_what_it_was_made_from() {
    let mut s = Stage::with(HOME, |service| {
        service.keeps(&["~/Projects"]);
        service.includes("~/recovery-codes.txt", true);
        service.includes("~/Projects", false);
        service.includes("~/Projects/contract.pdf", true);
        service.leaves_out("~/Projects/film/raw");
        service.includes("~/Projects/film/raw/best.txt", false);
    });
    for name in ["raw/walk.txt", "raw/best.txt"] {
        fs::create_dir_all(s.path("~/Projects/film/raw")).unwrap();
        s.write(&format!("~/Projects/film/{name}"), "x");
    }
    s.open("~");
    s.open("~/Projects");
    // Beside the original, whose own entry says that it is encrypted.
    s.choose("~/Projects", "contract.pdf", "explorer.duplicate");
    assert_eq!(
        s.service.rule("~/Projects/contract copy.pdf"),
        Some((true, true))
    );
    // From a place that isn't in the repository otherwise.
    s.select("~", &["recovery-codes.txt", "shopping.txt"]);
    s.click("~", "explorer.copy");
    s.click("~/Projects", "explorer.paste");
    assert_eq!(
        s.service.rule("~/Projects/recovery-codes.txt"),
        Some((true, true))
    );
    assert_eq!(
        s.line("~/Projects", "shopping.txt"),
        "shopping.txt | Kept | Included | 1 KB"
    );
    // Everything in a folder, with what stays out of it.
    s.choose("~/Projects", "film", "explorer.duplicate");
    let rule = |s: &Stage, path: &str| s.service.rule(&format!("~/Projects/film copy{path}"));
    assert_eq!(rule(&s, ""), None);
    assert_eq!(rule(&s, "/raw"), Some((false, false)));
    assert_eq!(rule(&s, "/raw/best.txt"), Some((true, false)));
    // Where nothing is in the repository, a copy has nothing to hide.
    let entries = s.service.setup.files.len();
    s.select("~/Projects", &["contract.pdf", "film"]);
    s.click("~/Projects", "explorer.copy");
    s.click("~", "explorer.paste");
    assert!(s.exists("~/film/raw/best.txt"));
    assert_eq!(s.service.setup.files.len(), entries);
    assert_eq!(s.message(), None);
}

#[test]
fn a_copy_into_a_folder_that_is_there_leaves_the_files_of_that_folder_alone() {
    let paths = &["film/pin.txt", "film/new.txt", "Projects/film/pin.txt"];
    let mut s = Stage::with(paths, |service| {
        service.includes("~/film/pin.txt", true);
        service.includes("~/film/new.txt", true);
        service.includes("~/Projects", false);
    });
    s.open("~");
    s.open("~/Projects");
    s.select("~", &["film"]);
    s.click("~", "explorer.copy");
    s.click("~/Projects", "explorer.paste");
    let key = s.last().key.clone();
    s.click(&key, "question.merge");
    let key = s.last().key.clone();
    s.click(&key, "question.skip");
    assert_eq!(
        s.service.rule("~/Projects/film/new.txt"),
        Some((true, true))
    );
    assert_eq!(s.service.rule("~/Projects/film/pin.txt"), None);
}

#[test]
fn a_copy_that_couldnt_be_closed_to_others_is_pointed_out() {
    let mut s = home();
    s.open("~");
    s.open("~/Projects");
    s.select("~", &["recovery-codes.txt"]);
    s.click("~", "explorer.copy");
    s.service.refuses = Some("the disk is full".into());
    s.click("~/Projects", "explorer.paste");
    let (text, more) = s.message().unwrap();
    assert_eq!(
        text,
        "recovery-codes.txt is in your repo without encryption."
    );
    assert!(more.ends_with("The disk is full."), "{more}");
    s.service.refuses = None;
    let key = s.last().key.clone();
    s.click(&key, "alert.encrypt-it");
    let path = "~/Projects/recovery-codes.txt";
    assert_eq!(s.service.rule(path), Some((true, true)));

    // Copied before anybody knew what is in the repository.
    s.service.refuses = Some("the profile can't be read".into());
    let mut s = s.restart();
    s.open("~/Projects");
    s.choose("~/Projects", "contract.pdf", "explorer.duplicate");
    let path = "~/Projects/contract copy.pdf";
    assert!(s.exists(path) && s.service.rule(path).is_none());
    s.service.refuses = None;
    s.hears(News::Service(true));
    assert_eq!(s.service.rule(path), Some((true, true)));
}

/// The system can't rename a folder that is mounted, so Explorer copies it, has the copy kept, and only then removes the
/// original.
#[test]
fn a_kept_folder_that_is_mounted_gets_another_name_without_a_moment_of_risk() {
    let mut s = home();
    s.service.quick = false;
    s.open("~");
    s.hold(|ask| {
        matches!(
            ask,
            Ask::Rename { .. } | Ask::Transfer { .. } | Ask::Finish(_)
        )
    });
    s.files.rename_for_test("~", "Projects", "Work");
    s.settle();
    let (from, to) = (s.path("~/Projects"), s.path("~/Work"));
    s.held.clear();
    s.hears(News::RenameNeedsCopy {
        from: from.clone(),
        to: to.clone(),
    });
    let Some(Ask::Transfer { work, order }) = s.held.pop() else {
        panic!()
    };
    assert!(order.hold);
    let done = doma_explorer::model::Outcome {
        landed: vec![(from, to)],
        held: true,
        ..Default::default()
    };
    s.hears(News::Transferred { work, done });
    assert!(
        s.held.is_empty(),
        "the original stays until the copy is kept"
    );
    let words = "Can't undo renaming a kept folder";
    assert_eq!(s.files.undo_words(), (words, false));
    assert_eq!(s.files.keeping().len(), 1);
    s.service.setup.keep.folders.push("~/Work".into());
    let kept = s.service.job(1, JobState::Done);
    s.hears(News::Job(kept));
    assert_eq!(s.held, [Ask::Finish(work)]);
    assert_eq!(s.service.kept(), ["~/Documents", "~/Work"]);
    assert_eq!(s.service.rule("~/Work"), Some((true, false)));
    assert_eq!(s.service.rule("~/Projects"), None);
}

#[test]
fn if_the_copy_cant_be_kept_the_original_stays() {
    let mut s = home();
    s.service.quick = false;
    s.open("~");
    let (from, to) = (s.path("~/Projects"), s.path("~/Work"));
    s.hold(|ask| matches!(ask, Ask::Transfer { .. }));
    s.hears(News::RenameNeedsCopy {
        from: from.clone(),
        to: to.clone(),
    });
    let Some(Ask::Transfer { work, .. }) = s.held.pop() else {
        panic!()
    };
    let done = doma_explorer::model::Outcome {
        landed: vec![(from, to)],
        held: true,
        ..Default::default()
    };
    s.hears(News::Transferred { work, done });
    let mut failed = s.service.job(1, JobState::Failed);
    failed.error = Some("The disk is full.".into());
    s.hears(News::Job(failed));
    let (text, more) = s.message().unwrap();
    assert_eq!(text, "There are two of Projects now.");
    assert!(
        more.contains("the copy couldn't be kept: The disk is full. The original is as it was."),
        "{more}"
    );
    assert!(s.service.kept().contains(&"~/Projects") && s.exists("~/Projects/film/script.txt"));
}

/// The lines of a menu that are not lines between groups: `*` before what a double-click does.
fn lines(item: &doma_explorer::model::Item) -> Vec<String> {
    let inside = item.inside.iter().filter(|item| !item.is_line());
    let line = |item: &doma_explorer::model::Item| {
        format!("{}{}", if item.bold { "*" } else { "" }, item.text)
    };
    inside.map(line).collect()
}

#[test]
fn open_with_has_the_apps_for_what_is_selected() {
    let mut s = home();
    install(&s.path("~"), "pad", "Pad", "text/plain;");
    install(&s.path("~"), "office", "Office", "text/plain;");
    install(&s.path("~"), "draw", "Draw", "image/png;");
    s.write("~/Projects/a.txt", "a");
    s.write("~/Projects/b.txt", "b");
    s.write("~/Projects/c.png", "");
    s.open("~/Projects");
    let with = |s: &mut Stage, names: &[&str]| {
        s.select("~/Projects", names);
        s.settle();
        let folder = s.files.folder("~/Projects").unwrap();
        let menu = s.files.context_menu("~/Projects", folder);
        let item = menu.iter().find(|item| item.id == "explorer.open-with");
        item.map(lines)
    };
    let other = "Choose another app…";
    assert_eq!(with(&mut s, &["a.txt"]).unwrap(), ["*Office", "Pad", other]);
    assert_eq!(with(&mut s, &["a.txt", "b.txt"]).unwrap().len(), 3);
    assert_eq!(with(&mut s, &["a.txt", "c.png"]).unwrap(), [other]);
    assert_eq!(with(&mut s, &["film"]), None, "a folder opens in Explorer");
    assert_eq!(with(&mut s, &["film", "a.txt"]), None);

    // Once.
    with(&mut s, &["a.txt", "b.txt"]);
    s.click("~/Projects", "explorer.open-with.app.pad");
    let once = |s: &Stage, app: &str, name: &str| Ask::OpenWith {
        files: ["a.txt", "b.txt"]
            .map(|name| s.path("~/Projects").join(name))
            .into(),
        app: app.into(),
        name: name.into(),
    };
    assert_eq!(s.sent.pop(), Some(once(&s, "pad", "Pad")));
    assert!(s.service.setup.open_with.is_empty());

    // Always, with one that says nothing about texts.
    s.click("~/Projects", "explorer.open-with.other");
    let key = s.last().key.clone();
    let shown = |s: &Stage| match &s.last().what {
        Show::OpenWith(question) => question.clone(),
        other => panic!("{other:?}"),
    };
    let names: Vec<String> = shown(&s).apps.into_iter().map(|app| app.name).collect();
    assert_eq!(names, ["Office", "Pad", "Draw"]);
    assert_eq!((shown(&s).chosen, shown(&s).always), (Some(0), false));
    s.select(&key, &["2"]);
    s.click(&key, "open-with.always");
    s.click(&key, "open-with.ok");
    assert_eq!(s.sent.pop(), Some(once(&s, "draw", "Draw")));
    assert_eq!(s.service.setup.open_with["text/plain"], "draw");
    assert!(s.files.window(&key).is_none());
    // The menu follows at once, although the files are the same.
    assert_eq!(
        with(&mut s, &["a.txt", "b.txt"]).unwrap(),
        ["*Draw", "Office", "Pad", other]
    );

    // For files of several kinds, always would mean nothing.
    with(&mut s, &["a.txt", "c.png"]);
    s.click("~/Projects", "explorer.open-with.other");
    assert!(!shown(&s).can_be_always());
    s.click(&key, "open-with.always");
    assert!(!shown(&s).always);
}

#[test]
fn no_app_for_a_file_is_said_without_naming_one() {
    let mut s = home();
    s.write("~/Projects/robot.blend", "BLENDER");
    s.open("~/Projects");
    s.open_in("~/Projects", "robot.blend");
    let path = s.path("~/Projects/robot.blend");
    assert_eq!(s.sent.pop(), Some(Ask::Open(path.clone())));
    let result = Err(doma_explorer::model::NotOpened::NoApp);
    s.hears(News::Opened { path, result });
    let said = "No app on this computer opens robot.blend.";
    assert_eq!(s.message().unwrap(), (said.into(), String::new()));
    let key = s.last().key.clone();
    s.click(&key, "alert.open-software");
    assert_eq!(s.sent.pop(), Some(Ask::Software));
}

// Earlier versions and Cleared away.

#[test]
fn a_link_to_nowhere_says_so_and_can_be_deleted() {
    let mut s = Stage::new(&["old.txt", "Scratch/"]);
    let link = |s: &Stage, to: &str, name: &str| symlink(to, s.path(name)).unwrap();
    link(&s, "../old.txt", "~/Scratch/notes");
    link(&s, "nowhere", "~/Scratch/folder");
    fs::remove_file(s.path("~/old.txt")).unwrap();
    s.open("~/Scratch");
    s.open_in("~/Scratch", "notes");
    assert_eq!(s.sent, [], "no app is asked for");
    let (text, more) = s.message().unwrap();
    assert_eq!(text, "What notes leads to isn't there.");
    let old = s.path("~/old.txt");
    assert_eq!(
        more,
        format!(
            "It is a link to {}, and nothing is there now.",
            old.display()
        )
    );
    let key = s.last().key.clone();
    s.click(&key, "alert.delete-the-link");
    assert!(!s.exists("~/Scratch/notes") && s.exists("~/Scratch/folder"));
    s.click("~/Scratch", "explorer.undo");
    assert!(s.exists("~/Scratch/notes"));

    // By its address, and if it was fine a moment ago.
    s.open("~/Scratch/folder");
    assert_eq!(s.message().unwrap().0, "What folder leads to isn't there.");
    let key = s.last().key.clone();
    s.files.close(&key);
    let result = Err(NotOpened::Link("nowhere".into()));
    let path = s.path("~/Scratch/folder");
    s.hears(News::Opened { path, result });
    assert_eq!(s.message().unwrap().0, "What folder leads to isn't there.");
}

#[test]
fn cleared_files_can_come_back_or_go_for_good() {
    let mut s = home();
    s.service.cleared = vec![
        cleared("b", "~/Renders/night", "2026-12-30T09:00:00+01:00"),
        cleared("a", "~/meeting.txt", "2026-12-28T09:00:00+01:00"),
    ];
    s.open("~");
    s.open("doma:explorer/cleared-away");
    let ids = |s: &Stage| match &s.files.window("cleared").unwrap().what {
        Show::Cleared(list) => list
            .items
            .clone()
            .unwrap()
            .unwrap()
            .into_iter()
            .map(|item| item.id)
            .collect::<Vec<_>>(),
        _ => panic!(),
    };
    assert_eq!(ids(&s), ["a", "b"], "what goes first is at the top");
    s.click("cleared", "cleared.erase");
    assert_eq!(s.message(), None, "nothing is selected");
    s.select("cleared", &["1"]);
    s.click("cleared", "cleared.erase");
    assert_eq!(s.message().unwrap().0, "Erase night for good?");
    let key = s.last().key.clone();
    s.click(&key, "alert.erase");
    assert_eq!(ids(&s), ["a"]);
    s.select("cleared", &["0"]);
    s.click("cleared", "cleared.restore");
    assert_eq!(s.sent, [Ask::BringBackCleared(vec!["a".into()])]);
    s.write("~/meeting.txt", "back");
    s.hears(News::BroughtBackCleared(vec![Ok("~/meeting.txt".into())]));
    assert_eq!(s.folder("~").chosen()[0].name, "meeting.txt");
}

#[test]
fn a_window_leaves_a_drive_that_is_taken_out() {
    use doma_explorer::disk::drives::Drive;
    let mut s = home();
    let stick = tempfile::tempdir().unwrap();
    fs::create_dir(stick.path().join("photos")).unwrap();
    let place = fs::canonicalize(stick.path()).unwrap();
    let mut drive = Drive {
        id: "sda1".into(),
        label: "STICK".into(),
        size: 32_000_000_000,
        mounted: None,
        locked: false,
        icon: "usb",
        ..Drive::default()
    };
    s.hears(News::Drives(vec![drive.clone()]));
    s.open("~");
    s.files.open_place(Place::Computer);
    s.settle();
    s.select("doma", &["1"]);
    s.click("doma", "explorer.open");
    assert_eq!(s.sent, [Ask::Mount("sda1".into())]);
    s.hears(News::Mounted {
        drive: "sda1".into(),
        result: Ok(place.clone()),
    });
    drive.mounted = Some(place.clone());
    s.hears(News::Drives(vec![drive.clone()]));
    assert_eq!(s.title("doma"), "STICK");
    s.open_in("doma", "photos");
    assert_eq!(s.title("doma"), "photos");
    s.click("~", "explorer.eject.sda1");
    s.hears(News::Ejected {
        drive: "sda1".into(),
        result: Err("Blender has files open on it".into()),
    });
    assert_eq!(s.message().unwrap().0, "Don't take STICK out yet.");
    s.hears(News::Drives(Vec::new()));
    assert_eq!(s.title("doma"), "My Computer", "the drive is gone");
}

#[test]
fn my_computer_has_the_disks_and_says_how_full_they_are() {
    use doma_explorer::disk::drives::Drive;
    use doma_explorer::model::{Fullness, Node};
    let mut s = home();
    let stick = |mounted: Option<&str>| Drive {
        id: "sda1".into(),
        label: "STICK".into(),
        size: 32_000_000_000,
        mounted: mounted.map(Into::into),
        icon: "usb",
        ..Drive::default()
    };
    // The tests need no numbers of this computer.
    s.hold(|ask| matches!(ask, Ask::Full(_) | Ask::LocalDisk));
    s.hears(News::Drives(vec![stick(None)]));
    s.files.open_place(Place::Computer);
    let asked = |s: &mut Stage| -> Vec<Ask> {
        let mut asks = s.files.asks();
        asks.retain(|ask| matches!(ask, Ask::Full(_) | Ask::LocalDisk));
        asks
    };
    let root = || std::path::PathBuf::from("/");
    // Neither Home nor the Trash is in it, and nobody opens a drive only to see how full it is.
    let disk = Node::Place(Place::Folder(root()));
    assert_eq!(
        s.files.in_computer(),
        [disk.clone(), Node::Drive("sda1".into())]
    );
    assert_eq!(asked(&mut s), [Ask::LocalDisk, Ask::Full(root())]);
    // The disk hasn't answered. It isn't asked again, and the window doesn't wait.
    s.files.is_back("doma");
    assert_eq!(asked(&mut s), []);
    s.files.select("doma", ["0".into()]);
    assert_eq!(s.files.free_at("doma"), None);
    let full = |free| News::Full {
        place: "/".into(),
        full: Some(Fullness { all: 500, free }),
    };
    s.files.news(full(400));
    let local = Drive::local("Samsung MZNLN512".into(), "nvme0n1".into());
    s.files.news(News::LocalDisk(Some(local)));
    assert_eq!(s.files.free_at("doma"), Some(400));
    let local = s.files.chosen_disk("doma").unwrap();
    assert_eq!(
        (local.title(), local.maker.as_str()),
        ("Local Disk".into(), "Samsung MZNLN512")
    );
    // Somebody comes back to it.
    s.files.is_back("doma");
    assert_eq!(asked(&mut s), [Ask::Full(root())]);
    s.files.news(full(300));
    assert_eq!(s.files.free_at("doma"), Some(300));
    // A drive that opens says it, too.
    s.files
        .news(News::Drives(vec![stick(Some("/run/media/ana/STICK"))]));
    assert_eq!(
        asked(&mut s),
        [Ask::Full(root()), Ask::Full("/run/media/ana/STICK".into())]
    );
    // Home and the Trash are beside My Computer in the tree, and the disks are in it.
    let tops = s.files.tree_tops().map(|node| s.files.name_of_node(&node));
    assert_eq!(tops, ["Home", "My Computer", "Trash"]);
    // A disk that is built in has no place on the desktop, and nobody ejects it.
    let archive = Drive {
        id: "sdb1".into(),
        label: "Archive".into(),
        icon: "storage",
        ..stick(Some("/run/media/ana/Archive"))
    };
    s.files.news(News::Drives(vec![stick(None)]));
    s.files.select("doma", ["1".into()]);
    let drives = vec![archive, stick(Some("/run/media/ana/STICK"))];
    s.files.news(News::Drives(drives.clone()));
    let chosen = |s: &Stage| s.files.chosen_disk("doma").map(|disk| disk.title());
    assert_eq!(
        chosen(&s).as_deref(),
        Some("STICK"),
        "it is further down now"
    );
    // It doesn't answer, and somebody pulls it out and plugs it in again.
    let at_stick = Ask::Full("/run/media/ana/STICK".into());
    assert!(asked(&mut s).contains(&at_stick));
    s.files.is_back("doma");
    assert!(!asked(&mut s).contains(&at_stick));
    s.files.news(News::Drives(drives[..1].to_vec()));
    assert_eq!(chosen(&s), None);
    s.files.news(News::Drives(drives.clone()));
    assert!(asked(&mut s).contains(&at_stick));
    let closed = vec![drives[0].clone(), stick(None)];
    s.files.news(News::Drives(closed));
    let fixed = s.files.fixed().into_iter().map(|fixed| fixed.name);
    let fixed: Vec<String> = fixed.collect();
    assert!(fixed.contains(&"STICK".into()) && !fixed.contains(&"Archive".into()));
    let menus = format!("{:?}", s.files.menus("doma"));
    assert!(!menus.contains("Eject"), "{menus}");
    s.files
        .news(News::Drives(vec![stick(Some("/run/media/ana/STICK"))]));
    // In a Doma that runs from a drive, `/` is in memory and no disk.
    s.files.news(News::LocalDisk(None));
    assert_eq!(s.files.in_computer().len(), 1);
    assert_eq!(s.files.name_of_place(&Place::Folder(root())), "System");
}

#[test]
fn a_folder_of_the_system_says_that_files_dont_stay_there() {
    let s = home();
    let says = |path: &str| {
        let words = s.files.about_system(std::path::Path::new(path));
        words.map(|words| words.concat())
    };
    assert!(says("/").unwrap().contains("anew at each start"));
    assert!(says("/tmp").unwrap().contains("erased at the next restart"));
    assert!(!says("/nix/store").unwrap().contains("erased"));
    assert_eq!(says(s.path("~/Documents").to_str().unwrap()), None);
}

#[test]
fn late_answers_to_old_questions_are_thrown_away() {
    let mut s = home();
    s.open("~");
    s.hold(|ask| matches!(ask, Ask::Inspect { .. } | Ask::Versions { .. }));
    s.choose("~", "shopping.txt", "explorer.include-in-repo");
    s.choose("~", "Scratch", "explorer.include-in-repo");
    s.release();
    assert_eq!(
        (
            s.service.rule("~/shopping.txt"),
            s.service.rule("~/Scratch")
        ),
        (None, Some((true, false))),
        "the answer is about Scratch"
    );
    // Answers for windows that are closed do nothing.
    s.files.close("include");
    s.hears(News::Inspected {
        turn: 1,
        found: Default::default(),
    });
    s.hears(News::Progress {
        work: 99,
        progress: Default::default(),
    });
    s.hears(News::Transferred {
        work: 99,
        done: Default::default(),
    });
    assert_eq!(s.files.windows().len(), 1);
}

#[test]
fn an_encrypted_drive_asks_for_its_password() {
    use doma_explorer::disk::drives::Drive;
    let mut s = home();
    s.hears(News::Drives(vec![Drive {
        id: "sdb1".into(),
        label: "BACKUP".into(),
        size: 1_000_000_000_000,
        mounted: None,
        locked: true,
        icon: "usb",
        ..Drive::default()
    }]));
    s.files.open_drive("sdb1");
    s.settle();
    assert_eq!(s.title("unlock"), "Open BACKUP");
    s.click("unlock", "unlock.open");
    assert!(
        s.sent.is_empty(),
        "without a password there is nothing to try"
    );
    s.files.typed("unlock", "unlock.password", "wrong");
    s.click("unlock", "unlock.open");
    let ask = s.sent.pop().unwrap();
    assert!(matches!(&ask, Ask::Unlock { password, .. } if password.reveal() == "wrong"));
    assert!(
        !format!("{ask:?} {:?}", s.files).contains("wrong"),
        "passwords don't get into logs"
    );
    s.hears(News::Unlocked {
        drive: "sdb1".into(),
        result: Err("The password for BACKUP is wrong.".into()),
    });
    let Show::Unlock(unlock) = &s.files.window("unlock").unwrap().what else {
        panic!()
    };
    assert_eq!(
        unlock.problem.as_deref(),
        Some("The password for BACKUP is wrong.")
    );
    assert!(unlock.password.is_empty() && !unlock.busy);
    s.files.typed("unlock", "unlock.password", "right");
    s.click("unlock", "unlock.open");
    s.sent.clear();
    s.hears(News::Unlocked {
        drive: "sdb1".into(),
        result: Ok(()),
    });
    assert!(!s.is_open("unlock"));
    assert_eq!(s.sent, [Ask::Mount("sdb1".into())]);
}

#[test]
fn other_parts_of_doma_open_lists_and_show_files() {
    let mut s = Stage::new(&["shopping 100%25.txt"]);
    s.files.open_named("doma:explorer/cleared-away");
    s.files
        .open_named("doma:explorer/show/~/shopping 100%25.txt");
    s.settle();
    let keys: Vec<&str> = s.files.windows().iter().map(|w| w.key.as_str()).collect();
    assert_eq!(keys, ["cleared", "~"]);
    assert_eq!(s.folder("~").chosen().len(), 1);
}

fn device(name: &str) -> Device {
    Device {
        id: format!("n-{name}"),
        name: name.into(),
        icon: "computer",
    }
}

#[test]
fn files_are_sent_to_another_device() {
    let mut s = Stage::new(&["a.txt", "b.txt", "Stuff/"]);
    let home = s.open("~");
    // Without Tailscale, nothing of it shows.
    assert_eq!(s.item(&home, "a.txt", "explorer.send-to"), None);
    s.hears(News::Devices(Some(Vec::new())));
    let inside = |item: Option<Item>| -> Vec<(String, bool)> {
        let inside = item.unwrap().inside.into_iter();
        inside.map(|item| (item.text, item.off)).collect()
    };
    let nobody = ("None of your other devices is online".to_owned(), true);
    assert_eq!(inside(s.item(&home, "a.txt", "explorer.send-to")), [nobody]);
    s.hears(News::Devices(Some(vec![
        device("desktop"),
        device("macbook"),
    ])));
    let both = [("desktop".to_owned(), false), ("macbook".to_owned(), false)];
    assert_eq!(inside(s.item(&home, "a.txt", "explorer.send-to")), both);
    assert_eq!(inside(s.command(&home, "explorer.send-to")), both);
    let folder = ("Folders can't be sent, only files".to_owned(), true);
    assert_eq!(inside(s.item(&home, "Stuff", "explorer.send-to")), [folder]);

    s.select(&home, &["a.txt", "b.txt"]);
    s.click(&home, "explorer.send-to.n-macbook");
    let Some(Ask::Send {
        work,
        device,
        files,
    }) = s.sent.pop()
    else {
        panic!("nothing was sent");
    };
    assert_eq!(device, "n-macbook");
    assert_eq!(files, [s.path("~/a.txt"), s.path("~/b.txt")]);

    // A window shows once it takes a while, and stops it.
    s.time_passes();
    let window = s.last().key.clone();
    assert_eq!(s.title(&window), "Send 2 items to macbook");
    s.click(&window, "work.stop");
    s.click(&window, "work.stop");
    assert_eq!(s.sent, [Ask::StopSending(work)]);
    let done = Sent {
        stopped: true,
        ..Sent::default()
    };
    s.hears(News::Sent { work, done });
    assert!(!s.is_open(&window) && !s.files.is_busy());
    assert_eq!(s.message(), None);
}

#[test]
fn a_file_that_was_not_sent_is_said() {
    let mut s = Stage::new(&["a.txt", "b.txt"]);
    let home = s.open("~");
    s.hears(News::Devices(Some(vec![device("macbook")])));
    s.select(&home, &["a.txt", "b.txt"]);
    s.click(&home, "explorer.send-to.n-macbook");
    let Some(Ask::Send { work, files, .. }) = s.sent.pop() else {
        panic!("nothing was sent");
    };
    let why = || "macbook is offline.".to_owned();
    let done = Sent {
        left: files.into_iter().map(|file| (file, why())).collect(),
        stopped: false,
    };
    s.hears(News::Sent { work, done });
    let text = "a.txt and b.txt weren't sent to macbook.".to_owned();
    assert_eq!(s.message(), Some((text, why())));

    // The end of Explorer cuts it off, and the next one says so.
    s.select(&home, &["b.txt"]);
    s.click(&home, "explorer.send-to.n-macbook");
    let s = s.restart();
    let (text, more) = s.message().unwrap();
    assert_eq!(text, "b.txt wasn't sent to macbook.");
    assert!(more.contains("Send what is missing once more"), "{more}");
}

#[test]
fn the_properties_of_this_computer_are_system_properties() {
    let mut s = home();
    s.files.show_desk();
    s.settle();
    s.hold(|ask| *ask == Ask::About);
    s.files.select("desktop", ["/Doma".into()]);
    s.files.click("desktop", "explorer.properties");
    assert_eq!(s.files.asks(), [Ask::About]);
    // In its own window, too, where nothing is selected.
    s.files.open_place(Place::Computer);
    s.settle();
    let key = s.files.windows().last().unwrap().key.clone();
    s.files.click(&key, "explorer.properties");
    assert_eq!(s.files.asks(), [Ask::About]);
}

#[test]
fn pictures_open_as_thumbnails_until_somebody_chooses_another_view() {
    let mut s = home();
    fs::create_dir_all(s.path("~/Pictures/Summer")).unwrap();
    s.open("~");
    let view = |s: &Stage| s.folder("~").look.view;
    assert_eq!(view(&s), View::LargeIcons);
    s.open_in("~", "Pictures");
    assert_eq!(view(&s), View::Thumbnails);
    s.open_in("~", "Summer");
    assert_eq!(view(&s), View::Thumbnails);
    // It doesn't come along to other folders.
    s.files.typed("~", "explorer.address", "~/Projects");
    s.click("~", "explorer.address.go");
    assert_eq!(view(&s), View::LargeIcons);
    s.files.typed("~", "explorer.address", "~/Pictures");
    s.click("~", "explorer.address.go");
    s.click("~", "explorer.view.details");
    s.open_in("~", "Summer");
    assert_eq!(view(&s), View::Details, "as the one before");
    let mut s = s.restart();
    let pictures = s.open("~/Pictures");
    assert_eq!(s.folder(&pictures).look.view, View::Details);
}

#[test]
fn always_open_3mf_leaves_zip_archives_alone() {
    use doma_explorer::kinds::{Kind, is_archive, kind_of, mime_of};

    let header = b"PK\x03\x04";
    assert_eq!(kind_of("part.3MF", false), Kind::Model);
    assert!(!is_archive("part.3mf"));
    assert!(is_archive("files.zip"));
    assert_eq!(mime_of("unknown", header), "application/zip");

    let mut s = Stage::new(&["Models/part.3mf", "Models/other.3MF", "Models/files.zip"]);
    let home = s.path("~");
    install(&home, "BambuStudio", "Bambu Studio", "model/3mf;");
    install(&home, "unpack", "Unpack", "application/zip;");
    for name in ["part.3mf", "other.3MF", "files.zip"] {
        fs::write(home.join("Models").join(name), header).unwrap();
    }
    let key = s.open("~/Models");
    let select = |s: &mut Stage, names: &[&str]| {
        s.select(&key, names);
        s.settle();
        s.files.openers(&key).unwrap().clone()
    };
    let models = select(&mut s, &["part.3mf", "other.3MF"]);
    assert_eq!(models.kind.as_deref(), Some("model/3mf"));
    assert_eq!(models.usual.as_deref(), Some("BambuStudio"));
    s.click(&key, "explorer.open-with.other");
    s.click("open-with", "open-with.always");
    s.click("open-with", "open-with.ok");
    assert_eq!(s.service.setup.open_with["model/3mf"], "BambuStudio");
    assert!(!s.service.setup.open_with.contains_key("application/zip"));
    let zip = select(&mut s, &["files.zip"]);
    assert_eq!(zip.usual.as_deref(), Some("unpack"));
    assert!(select(&mut s, &["part.3mf", "files.zip"]).kind.is_none());
}

#[test]
fn a_shortcut_opens_the_original_file_and_undo_leaves_it_alone() {
    let mut s = Stage::new(&["Work/plan.txt"]);
    s.open("~/Work");
    s.choose("~/Work", "plan.txt", "explorer.create-shortcut");
    let target = s.path("~/Work/plan.txt");
    s.open_in("~/Work", "plan - Shortcut.txt");
    assert_eq!(s.sent.pop(), Some(Ask::Open(target.clone())));
    s.click("~/Work", "explorer.undo");
    assert!(!s.exists("~/Work/plan - Shortcut.txt"));
    assert!(target.is_file());
}

#[test]
fn shortcuts_are_disabled_in_search_results() {
    let mut s = Stage::new(&["Work/plan.txt", "Other/plan.txt"]);
    s.open("~");
    s.click("~", "explorer.search");
    s.files.typed("~", "explorer.search.words", "plan.txt");
    s.click("~", "explorer.search.start");
    s.select("~", &["Work/plan.txt", "Other/plan.txt"]);
    assert_eq!(s.folder("~").chosen().len(), 2);
    let menu = s.files.context_menu("~", s.folder("~"));
    assert!(
        menu.iter()
            .any(|item| item.id == "explorer.create-shortcut" && item.off)
    );
    s.click("~", "explorer.create-shortcut");
    assert!(!s.exists("~/plan - Shortcut.txt"));
    assert!(!s.exists("~/Work/plan - Shortcut.txt"));
}

#[test]
fn a_renamed_shortcut_uses_the_originals_app_and_path_for_open_with() {
    let mut s = Stage::new(&["Work/plan.txt"]);
    install(&s.path("~"), "pad", "Pad", "text/plain;");
    install(&s.path("~"), "draw", "Draw", "image/png;");
    let target = s.path("~/Work/plan.txt");
    symlink(&target, s.path("~/Work/picture.png")).unwrap();
    s.open("~/Work");
    s.select("~/Work", &["picture.png"]);
    s.settle();
    let apps = s.files.openers("~/Work").unwrap();
    assert_eq!(apps.usual.as_deref(), Some("pad"));
    assert_eq!(apps.kind.as_deref(), Some("text/plain"));
    s.click("~/Work", "explorer.open-with.app.pad");
    assert_eq!(
        s.sent.pop(),
        Some(Ask::OpenWith {
            files: vec![target.clone()],
            app: "pad".into(),
            name: "Pad".into()
        })
    );
    s.open_in("~/Work", "picture.png");
    assert_eq!(s.sent.pop(), Some(Ask::Open(target)));
}
