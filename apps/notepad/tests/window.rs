//! The windows without a display, with real files.

use std::{
    fs,
    os::unix::fs::{MetadataExt, PermissionsExt, symlink},
    path::{Path, PathBuf},
    pin::Pin,
    sync::{Arc, Mutex},
    time::Duration,
};

use doma_notepad::{APP, Answer, Ask, Notepad, Outside, TEXT, format::Format};
use doma_printing::window;
use doma_toolkit::*;
use serde_json::{Value as Json, json};

/// The rest of the desktop.
#[derive(Default)]
struct World {
    folder: PathBuf,
    /// What the dialog says next.
    picks: Mutex<Vec<Answer>>,
    asked: Mutex<Vec<Ask>>,
    held: Mutex<Option<String>>,
    recent: Mutex<Vec<PathBuf>>,
    /// What went to the print window, and whether it opens.
    printed: Mutex<Vec<(window::Ask, String)>>,
    is_broken: std::sync::atomic::AtomicBool,
}

impl Outside for World {
    fn pick(&self, ask: Ask) -> Pin<Box<dyn Future<Output = Result<Answer, String>> + Send>> {
        self.asked.lock().unwrap().push(ask);
        let answer = self.picks.lock().unwrap().pop();
        Box::pin(async move { answer.ok_or("nobody answers".into()) })
    }

    fn hold(&self, why: Option<String>) -> Pin<Box<dyn Future<Output = ()> + Send>> {
        *self.held.lock().unwrap() = why;
        Box::pin(async {})
    }

    fn recent(&self) -> Vec<PathBuf> {
        self.recent.lock().unwrap().clone()
    }

    fn remember(&self, file: &Path) {
        self.recent.lock().unwrap().insert(0, file.into());
    }

    fn drafts(&self) -> PathBuf {
        self.folder.join("drafts")
    }

    fn print(&self, ask: &window::Ask, text: &[Arc<str>]) -> Result<(), String> {
        let all = (ask.clone(), text.concat());
        self.printed.lock().unwrap().push(all);
        match self.is_broken.load(std::sync::atomic::Ordering::Relaxed) {
            true => Err("no program".into()),
            false => Ok(()),
        }
    }
}

struct Desk {
    folder: tempfile::TempDir,
    world: Arc<World>,
}

impl Desk {
    fn new() -> Desk {
        let folder = tempfile::tempdir().unwrap();
        let world = Arc::new(World {
            folder: folder.path().into(),
            ..World::default()
        });
        Desk { folder, world }
    }

    fn file(&self, name: &str, bytes: impl AsRef<[u8]>) -> PathBuf {
        let file = self.folder.path().join(name);
        fs::write(&file, bytes).unwrap();
        file
    }

    fn start(&self, files: &[&Path]) -> Harness<Notepad> {
        self.start_with(files, Json::Null, json!({}))
    }

    fn start_with(&self, files: &[&Path], saved: Json, preferences: Json) -> Harness<Notepad> {
        let files = files
            .iter()
            .map(|file| file.to_string_lossy().into_owned())
            .collect();
        let world = self.world.clone();
        let mut app =
            Harness::with_preferences(APP, 1.0, saved, files, preferences, move |start, cx| {
                Notepad::new(world.clone(), start, cx)
            });
        app.wait();
        app
    }

    fn picks(&self, file: &Path, format: Option<Format>) {
        let files = vec![file.to_path_buf()];
        self.world
            .picks
            .lock()
            .unwrap()
            .push(Answer { files, format });
    }

    /// Everything in the folder but the drafts.
    fn names(&self) -> Vec<String> {
        let all = fs::read_dir(self.folder.path()).unwrap();
        let mut names: Vec<String> = all
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.retain(|name| name != "drafts");
        names.sort();
        names
    }
}

fn text(app: &Harness<Notepad>) -> String {
    app.node(TEXT).value.unwrap_or_default()
}

fn titles(app: &Harness<Notepad>) -> Vec<String> {
    app.windows()
        .iter()
        .map(|window| window.title.clone())
        .collect()
}

fn says(app: &Harness<Notepad>, id: &str) -> String {
    app.node(id).name
}

#[test]
fn a_text_is_changed_and_saved_as_it_was_written() {
    let desk = Desk::new();
    let file = desk.file("notes.txt", "eggs\r\nmilk");
    fs::set_permissions(&file, fs::Permissions::from_mode(0o640)).unwrap();
    let link = desk.folder.path().join("link.txt");
    symlink("notes.txt", &link).unwrap();
    let mut app = desk.start(&[&link]);
    assert_eq!(titles(&app), ["link.txt - Notepad"]);
    assert_eq!(
        (says(&app, "notepad.ends"), says(&app, "notepad.encoding")),
        ("Windows".into(), "UTF-8".into())
    );
    app.type_text("bread");
    app.press("Return");
    assert_eq!(
        (says(&app, "notepad.status"), says(&app, "notepad.place")),
        ("Not saved".into(), "Line 2, column 1".into())
    );
    assert_eq!(
        desk.world.held.lock().unwrap().as_deref(),
        Some("“link.txt” isn’t saved")
    );
    app.press("Alt+S");
    app.wait();
    assert_eq!(fs::read(&file).unwrap(), b"bread\r\neggs\r\nmilk");
    assert_eq!(fs::metadata(&file).unwrap().mode() & 0o777, 0o640);
    assert!(fs::symlink_metadata(&link).unwrap().is_symlink());
    assert_eq!(says(&app, "notepad.status"), "");
    assert_eq!(*desk.world.held.lock().unwrap(), None);
    // Back to what the file has is nothing to save.
    app.type_text("x");
    app.press("Alt+Z");
    assert_eq!(says(&app, "notepad.status"), "");
    app.press("Ctrl+S");
    app.wait();
    assert_eq!(desk.names(), ["link.txt", "notes.txt"]);
}

#[test]
fn a_file_with_two_names_keeps_both() {
    let desk = Desk::new();
    let file = desk.file("one.txt", "a longer text than the new one");
    let other = desk.folder.path().join("two.txt");
    fs::hard_link(&file, &other).unwrap();
    let mut app = desk.start(&[&file]);
    app.press("Alt+A");
    app.type_text("short");
    app.press("Alt+S");
    app.wait();
    assert_eq!(fs::read(&other).unwrap(), b"short");
    assert_eq!(desk.names(), ["one.txt", "two.txt"]);
}

#[test]
fn a_file_that_may_not_be_changed_stays() {
    let desk = Desk::new();
    let file = desk.file("notes.txt", "eggs");
    fs::set_permissions(&file, fs::Permissions::from_mode(0o444)).unwrap();
    if rustix::process::geteuid().is_root() {
        return;
    }
    let mut app = desk.start(&[&file]);
    assert_eq!(says(&app, "notepad.status"), "Write-protected");
    app.type_text("6 ");
    app.press("Alt+S");
    app.wait();
    assert_eq!(
        says(&app, "notepad.asks.question"),
        "“notes.txt” can’t be saved."
    );
    assert!(says(&app, "notepad.asks.more").starts_with("You aren’t allowed to do that."));
    app.press("Escape");
    assert_eq!(fs::read(&file).unwrap(), b"eggs");
    assert_eq!(text(&app), "6 eggs");
    assert_eq!(desk.names(), ["notes.txt"]);
}

#[test]
fn it_asks_before_words_are_lost() {
    let desk = Desk::new();
    let file = desk.file("notes.txt", "eggs");
    let mut app = desk.start(&[&file]);
    app.type_text("6 ");
    app.press("Alt+W");
    assert_eq!(
        says(&app, "notepad.asks.question"),
        "Save the changes to “notes.txt”?"
    );
    app.press("Escape");
    assert!(!app.has("notepad.asks.save"));
    app.close("text.1");
    app.click("notepad.asks.save");
    app.wait();
    assert!(app.windows().is_empty());
    assert_eq!(fs::read(&file).unwrap(), b"6 eggs");

    let mut app = desk.start(&[&file]);
    app.press("Delete");
    app.press("Alt+W");
    app.click("notepad.asks.lose");
    assert!(app.windows().is_empty());
    assert_eq!(fs::read(&file).unwrap(), b"6 eggs");
    // Nobody is asked about nothing.
    let mut app = desk.start(&[]);
    assert_eq!(titles(&app), ["Untitled - Notepad"]);
    app.type_text("a");
    app.press("Backspace");
    app.press("Alt+W");
    assert!(app.windows().is_empty());
}

#[test]
fn unsaved_words_outlive_a_crash() {
    let desk = Desk::new();
    let file = desk.file("notes.txt", "eggs");
    let mut app = desk.start(&[&file]);
    app.type_text("6 ");
    app.pass(Duration::from_secs(2));
    app.wait();
    app.press("Alt+N");
    app.type_text("a new one");
    // This one is only in the memory. The end of the program writes it down.
    drop(app);
    let mut app = desk.start(&[]);
    assert_eq!(titles(&app), ["notes.txt - Notepad", "Untitled - Notepad"]);
    app.activate_window("text.1");
    assert_eq!(
        (text(&app), says(&app, "notepad.status")),
        ("6 eggs".into(), "Not saved".into())
    );
    app.press("Alt+S");
    app.wait();
    assert_eq!(fs::read(&file).unwrap(), b"6 eggs");
    app.press("Alt+W");
    app.press("Alt+W");
    app.click("notepad.asks.lose");
    assert_eq!(fs::read_dir(desk.world.drafts()).unwrap().count(), 0);
    drop(app);
    assert_eq!(titles(&desk.start(&[])), ["Untitled - Notepad"]);
}

/// As after an update of Doma, which starts every app again.
#[test]
fn typing_goes_on_where_it_was() {
    let desk = Desk::new();
    let mut app = desk.start(&[]);
    app.type_text("bread");
    app.pass(Duration::from_secs(2));
    app.wait();
    // The draft is written already.
    app.press("Left");
    app.press("Left");
    drop(app);
    let mut app = desk.start(&[]);
    app.type_text("-");
    assert_eq!(text(&app), "bre-ad");
    drop(app);
    // Doma 0.2.1 doesn't say where. Then it is most likely the end.
    for file in fs::read_dir(desk.world.drafts()).unwrap() {
        let file = file.unwrap().path();
        if file.extension().is_some_and(|kind| kind == "json") {
            fs::write(file, "{}").unwrap();
        }
    }
    let mut app = desk.start(&[]);
    app.type_text("!");
    assert_eq!(text(&app), "bre-ad!");
}

#[test]
fn a_file_that_somebody_else_changes_is_never_overwritten_unseen() {
    let desk = Desk::new();
    let file = desk.file("notes.txt", "eggs");
    let mut app = desk.start(&[&file]);
    app.leave_window("text.1");
    fs::write(&file, "eggs and milk").unwrap();
    app.activate_window("text.1");
    app.wait();
    assert_eq!(
        text(&app),
        "eggs and milk",
        "nothing was lost, so nobody was asked"
    );
    app.type_text("6 ");
    fs::write(&file, "soap").unwrap();
    app.press("Alt+S");
    app.wait();
    assert!(says(&app, "notepad.asks.question").starts_with("Another program has changed"));
    app.press("Escape");
    assert_eq!(fs::read(&file).unwrap(), b"soap");
    assert!(app.windows().len() == 1, "it isn't asked twice");
    app.leave_window("text.1");
    fs::write(&file, "soap!").unwrap();
    app.activate_window("text.1");
    app.activate_window("asks.1");
    app.click("notepad.asks.read-again");
    app.wait();
    assert_eq!(text(&app), "soap!");
    // Deleted meanwhile: what is in the window is all that is left.
    app.leave_window("text.1");
    fs::remove_file(&file).unwrap();
    app.activate_window("text.1");
    assert_eq!(says(&app, "notepad.status"), "Not saved");
    app.press("Alt+S");
    app.wait();
    assert_eq!(fs::read(&file).unwrap(), b"soap!");
}

#[test]
fn a_text_goes_to_the_print_window_with_what_is_selected() {
    let desk = Desk::new();
    let file = desk.file("list.txt", "bread\r\neggs\r\n");
    let mut app = desk.start(&[&file]);
    app.press("Alt+P");
    app.wait();
    for _ in 0..5 {
        app.press("Shift+Right");
    }
    app.click("notepad.menu.file");
    app.click("notepad.print");
    app.wait();
    let printed = std::mem::take(&mut *desk.world.printed.lock().unwrap());
    let whole = window::Content::Text {
        bytes: 11,
        selected: None,
        even: false,
    };
    assert_eq!(
        (&printed[0].0.what, printed[0].1.as_str()),
        (&whole, "bread\neggs\n")
    );
    assert_eq!(
        (printed[0].0.app.as_str(), printed[0].0.title.as_str()),
        ("notepad", "list.txt")
    );
    let window::Content::Text { selected, .. } = &printed[1].0.what else {
        panic!("no text")
    };
    assert_eq!(*selected, Some(0..5));
    // It doesn’t open, and the text says so instead of nothing.
    let broken = &desk.world.is_broken;
    broken.store(true, std::sync::atomic::Ordering::Relaxed);
    app.press("Ctrl+P");
    app.wait();
    assert_eq!(app.windows().len(), 2);
}

#[test]
fn a_new_text_gets_a_name_and_an_encoding() {
    let desk = Desk::new();
    let mut app = desk.start(&[]);
    app.type_text("Привет");
    let file = desk.folder.path().join("hello.txt");
    let format = |encoding: &str| Format {
        encoding: encoding.into(),
        ..Format::default()
    };
    desk.picks(&file, Some(format("windows-1252")));
    app.press("Alt+S");
    app.wait();
    assert_eq!(
        says(&app, "notepad.asks.question"),
        "“П” can’t be written in this encoding."
    );
    assert!(!file.exists());
    app.press("Escape");
    desk.picks(&file, Some(format("KOI8-R")));
    app.press("Alt+Shift+S");
    app.wait();
    assert_eq!(fs::read(&file).unwrap(), b"\xf0\xd2\xc9\xd7\xc5\xd4");
    assert_eq!(titles(&app), ["hello.txt - Notepad"]);
    assert_eq!(says(&app, "notepad.encoding"), "Cyrillic (KOI8-R)");
    assert_eq!(desk.world.recent()[0], file);
    app.invoke("text.1", "notepad.read-as.windows-1251", "click", None)
        .unwrap();
    app.wait();
    assert_eq!(text(&app), "рТЙЧЕФ");
}

#[test]
fn a_picture_says_so_and_stays_whole() {
    let desk = Desk::new();
    let picture = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\x01\0";
    let file = desk.file("photo.png", picture);
    let mut app = desk.start(&[&file]);
    assert_eq!(titles(&app), ["Notepad"], "the question comes first");
    app.click("notepad.asks.show");
    app.type_text("x");
    app.press("Alt+S");
    app.wait();
    assert_eq!(says(&app, "notepad.status"), "Can only be read");
    assert_eq!(fs::read(&file).unwrap(), picture);
    app.press("Alt+W");
    assert!(app.windows().is_empty());
}

#[test]
fn every_file_has_one_window() {
    let desk = Desk::new();
    let (one, two) = (desk.file("one.txt", "1"), desk.file("two.txt", "2"));
    let mut app = desk.start(&[]);
    desk.picks(&one, None);
    app.press("Alt+O");
    app.wait();
    assert_eq!(
        titles(&app),
        ["one.txt - Notepad"],
        "in the window that was empty"
    );
    app.drag_in(&[(
        "text/uri-list",
        format!("file://{}\r\n", two.display()).as_bytes(),
    )]);
    app.hover(TEXT);
    app.release_button(MouseButton::Left);
    app.wait();
    assert_eq!(titles(&app), ["one.txt - Notepad", "two.txt - Notepad"]);
    let mut other = desk.start(&[
        &one,
        &one,
        Path::new("/nowhere/at/all.txt"),
        desk.folder.path(),
    ]);
    assert_eq!(
        titles(&other),
        ["one.txt - Notepad", "Notepad", "Notepad"],
        "two of them say what is wrong"
    );
    other.press("Return");
    other.press("Return");
    assert_eq!(other.windows().len(), 1);
}

#[test]
fn words_are_found_and_replaced() {
    let desk = Desk::new();
    let file = desk.file("fence.txt", "red fence, Red door");
    let mut app = desk.start(&[&file]);
    app.press("Alt+H");
    app.type_text("red");
    app.press("Return");
    app.press("Return");
    assert_eq!(says(&app, "notepad.place"), "Line 1, column 15");
    app.click("notepad.find.with");
    app.type_text("green");
    app.click("notepad.find.all");
    assert_eq!(
        (
            text(&app).as_str(),
            says(&app, "notepad.find.said").as_str()
        ),
        ("green fence, green door", "Replaced 2:")
    );
    app.click("notepad.find.next");
    assert_eq!(says(&app, "notepad.find.said"), "Not found:");
    app.press("Escape");
    app.press("Alt+Z");
    assert_eq!(text(&app), "red fence, Red door");
    app.press("Alt+G");
    app.press("Return");
    app.press("F5");
    assert_ne!(text(&app), "red fence, Red door");
}

#[test]
fn profile_controls_letters_and_lines_without_changing_the_draft() {
    let desk = Desk::new();
    let mut app = desk.start(&[]);
    let defaults = app.preferences();
    app.type_text("words that go on and on until they reach the end of the window, and then a little further than that");
    for id in ["wrap", "even", "status-bar", "larger", "larger"] {
        app.invoke("text.1", &format!("notepad.{id}"), "click", None)
            .unwrap();
    }
    assert!(!app.has("notepad.status"));
    let words = text(&app);
    let choices = app.preferences();
    assert_eq!(
        choices,
        json!({ "wrap": false, "even": true, "size": 14, "status": false })
    );
    let mut saved = app.saved();
    assert!(saved["app"].get("settings").is_none());
    saved["app"]["settings"] = defaults.clone();
    drop(app);
    let mut app = desk.start_with(&[], saved, choices.clone());
    assert_eq!(app.preferences(), choices);
    assert!(!app.has("notepad.status"));
    assert_eq!(text(&app), words);
    app.set_preferences(json!({"size": 16}));
    assert!(app.has("notepad.status"));
    assert_eq!(app.preferences()["size"], 16);
    app.set_preferences(json!({}));
    assert_eq!(app.preferences(), defaults);
    assert_eq!(text(&app), words);
}

/// `DOMA_PICTURES=folder cargo test -p doma-notepad --test window` writes one.
#[test]
fn pictures() {
    let Some(folder) = std::env::var_os("DOMA_PICTURES").map(PathBuf::from) else {
        return;
    };
    let desk = Desk::new();
    let mut app = desk.start(&[&desk.file("notes.txt", "eggs\nmilk\n")]);
    app.press("Alt+H");
    app.save_picture(folder.join("notepad-replace.png"))
        .unwrap();
}

/// Runs the test below on a disk of its own that has room for one text and not for two. Only root can make one, so it happens in
/// a namespace where everybody is.
#[test]
fn a_full_disk_leaves_the_old_text() {
    let folder = tempfile::tempdir().unwrap();
    let own = std::env::current_exe().unwrap();
    let mut command = std::process::Command::new("unshare");
    command.args(["--user", "--map-root-user", "--mount", "sh", "-c"]);
    command.arg(r#"mount -t tmpfs -o size=200k none "$0" || exit 9; exec "$1" --exact on_a_small_disk --ignored"#);
    let done = command
        .arg(folder.path())
        .arg(own)
        .env("TMPDIR", folder.path())
        .output();
    match done {
        // 1 is from `unshare` itself, where nobody may have a namespace. A test that fails ends with 101.
        Ok(done) if matches!(done.status.code(), Some(1 | 9)) => {
            eprintln!("nobody may mount here")
        }
        Ok(done) => assert!(
            done.status.success(),
            "{}",
            String::from_utf8_lossy(&done.stdout)
        ),
        Err(error) => eprintln!("there is no unshare: {error}"),
    }
}

#[test]
#[ignore = "started by the test above"]
fn on_a_small_disk() {
    let desk = Desk::new();
    let old = "a line that is there\n".repeat(6000);
    let file = desk.file("notes.txt", &old);
    let mut app = desk.start(&[&file]);
    app.type_text("6 ");
    app.press("Alt+S");
    app.wait();
    assert_eq!(
        says(&app, "notepad.asks.question"),
        "“notes.txt” can’t be saved."
    );
    assert!(says(&app, "notepad.asks.more").starts_with("There is no room left on the disk."));
    app.press("Escape");
    assert_eq!(fs::read_to_string(&file).unwrap(), old);
    assert_eq!(says(&app, "notepad.status"), "Not saved");
    // With another name for it, too, where the text can't go beside the old one.
    fs::hard_link(&file, desk.folder.path().join("two.txt")).unwrap();
    app.press("Alt+S");
    app.wait();
    app.press("Escape");
    assert_eq!(fs::read_to_string(&file).unwrap(), old);
    assert_eq!(desk.names(), ["notes.txt", "two.txt"]);
}

/// Whoever starts Notepad can say what somebody should look at.
#[test]
fn it_opens_a_file_at_a_line() {
    let desk = Desk::new();
    let file = desk.file("a.txt", "one\ntwo\nthree\nfour\n");
    let mut app = desk.start(&[Path::new("--line=3"), &file]);
    app.type_text("a");
    assert!(text(&app).contains("two\nathree"), "{}", text(&app));
    // It is open already.
    app.call(&["--line=1", file.to_str().unwrap()]);
    app.wait();
    app.type_text("b");
    assert!(text(&app).starts_with("bone\n"), "{}", text(&app));
    // Without a file it means nothing, and nonsense is the beginning.
    let app = Desk::new().start(&[Path::new("--line=9")]);
    assert_eq!(titles(&app), ["Untitled - Notepad"]);
    let desk = Desk::new();
    let file = desk.file("a.txt", "one\n");
    let mut app = desk.start(&[Path::new("--line=x"), &file]);
    app.type_text("c");
    assert!(text(&app).starts_with("cone"), "{}", text(&app));
}
