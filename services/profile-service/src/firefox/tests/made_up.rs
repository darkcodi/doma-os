//! A made-up Firefox: files as the real one had them after its first two starts, a hand that changes them as the real one does, and a process that has
//! the lock. `tests/firefox.rs` of this package has it, too.

use super::LOCK;
use doma_firefox::{Item, Root, Tree};
use doma_firefox_files::sqlite::{self, Cell, Form, Object, Tables};
use serde_json::Value as Json;
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Write};
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};

/// The name of its folder.
pub const NAME: &str = "7u5t2la1.default";
pub const LIST: &str = "[Profile0]\nName=default\nIsRelative=1\nPath=7u5t2la1.default\nDefault=1\n\n\
                        [General]\nStartWithLastProfile=1\nVersion=2\n";
/// Since long ago, so that a new number is another one.
const MADE: i64 = 1_600_000_000_000_000;

macro_rules! real {
    ($name:literal) => {
        include_bytes!(concat!(
            "../../../../../crates/firefox-files/tests/firefox-162/",
            $name
        ))
    };
}

/// The folder of its profile. Nobody has it open.
pub struct Files(pub PathBuf);

impl Files {
    /// One that somebody has used, and that has ended in order.
    pub fn make(place: &Path) -> Files {
        let files = Files(place.join(NAME));
        fs::create_dir_all(&files.0).unwrap();
        fs::write(place.join("profiles.ini"), LIST).unwrap();
        for (name, bytes) in [
            ("prefs.js", &real!("prefs.txt")[..]),
            ("extensions.json", real!("extensions.json")),
            (
                "extension-preferences.json",
                real!("extension-preferences.json"),
            ),
            ("search.json.mozlz4", real!("search.json.mozlz4")),
            ("containers.json", real!("containers.json")),
            ("handlers.json", real!("handlers.json")),
            ("xulstore.json", real!("xulstore.json")),
            (
                "compatibility.ini",
                b"[Compatibility]\nLastVersion=162.0.2_1/1\n",
            ),
        ] {
            files.put(name, bytes);
        }
        files.has_bookmarks(&Tree::default(), MADE);
        files.starts();
        files.quits();
        files
    }

    pub fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }

    pub fn has(&self, name: &str) -> bool {
        self.path(name).exists()
    }

    pub fn text(&self, name: &str) -> String {
        fs::read_to_string(self.path(name)).unwrap()
    }

    /// Replaces a file, as Firefox does with nearly all of them.
    pub fn put(&self, name: &str, bytes: &[u8]) {
        let new = self.path(&format!("{name}.tmp"));
        fs::write(&new, bytes).unwrap();
        fs::rename(new, self.path(name)).unwrap();
    }

    /// A click on the Settings page. `None` takes the line out.
    pub fn sets(&self, preference: &str, value: Option<&str>) {
        let start = format!("user_pref(\"{preference}\",");
        let old = self.text("prefs.js");
        let lines = old.lines().filter(|line| !line.starts_with(&start));
        let mut new: String = lines.map(|line| format!("{line}\n")).collect();
        if let Some(value) = value {
            new += &format!("{start} {value});\n");
        }
        self.put("prefs.js", new.as_bytes());
    }

    pub fn has_line(&self, line: &str) -> bool {
        self.text("prefs.js").contains(line)
    }

    fn edit(&self, name: &str, change: impl FnOnce(&mut Json)) {
        let mut json = serde_json::from_str(&self.text(name)).unwrap();
        change(&mut json);
        self.put(name, json.to_string().as_bytes());
    }

    /// Somebody makes a container.
    pub fn makes_container(&self, number: u32, name: &str) {
        self.edit("containers.json", |json| {
            json["lastUserContextId"] = number.into();
            let all = json["identities"].as_array_mut().unwrap();
            all.push(serde_json::json!({
                "userContextId": number, "public": true, "icon": "briefcase", "color": "purple", "name": name,
            }));
        });
    }

    /// Firefox takes in what Doma has put there.
    pub fn takes_extensions(&self) {
        self.edit("extensions.json", |json| {
            for one in json["addons"].as_array_mut().unwrap() {
                if one["version"] == "0" {
                    (one["version"], one["visible"]) = ("1.60".into(), true.into());
                }
            }
        });
    }

    /// Opens it: another number for the start, whatever the clock of the drive can tell apart.
    pub fn starts(&self) {
        let lock = self.path(LOCK);
        let changed = |path: &Path| path.metadata().and_then(|about| about.modified()).ok();
        let before = changed(&lock);
        while changed(&lock) == before {
            drop(File::create(&lock).unwrap());
        }
        self.put(
            "sessionCheckpoints.json",
            b"{\"profile-after-change\":true}",
        );
    }

    /// Ends in order.
    pub fn quits(&self) {
        let said = b"{\"profile-after-change\":true,\"profile-before-change\":true}";
        self.put("sessionCheckpoints.json", said);
    }

    /// All bookmarks. `mobile`: when "Mobile Bookmarks" has changed.
    pub fn has_bookmarks(&self, tree: &Tree, mobile: i64) {
        self.put("places.sqlite", &database(tree, mobile));
    }
}

/// Only the fields that somebody reads.
const FORM: Form = Form {
    user_version: 89,
    cookie: 1,
    has_log: true,
    has_map: false,
    objects: &[
        table(
            "moz_places",
            "CREATE TABLE moz_places (id INTEGER PRIMARY KEY, url LONGVARCHAR)",
        ),
        table(
            "moz_bookmarks",
            "CREATE TABLE moz_bookmarks (id INTEGER PRIMARY KEY, type INTEGER, fk INTEGER, parent INTEGER, position INTEGER, \
             title LONGVARCHAR, dateAdded INTEGER, lastModified INTEGER, guid TEXT)",
        ),
        table(
            "moz_keywords",
            "CREATE TABLE moz_keywords (id INTEGER PRIMARY KEY, keyword TEXT, place_id INTEGER, post_data TEXT)",
        ),
    ],
};

const fn table(name: &'static str, made_by: &'static str) -> Object {
    Object {
        kind: "table",
        name,
        table: name,
        fields: &[],
        made_by: Some(made_by),
    }
}

fn text(text: &str) -> Cell {
    Cell::Text(text.into())
}

fn database(tree: &Tree, mobile: i64) -> Vec<u8> {
    let mut tables = FORM.empty();
    let mut folders = Vec::new();
    for guid in [
        "root________",
        "menu________",
        "toolbar_____",
        "tags________",
        "unfiled_____",
        "mobile______",
    ] {
        let above = i64::from(!folders.is_empty());
        let changed = if guid.starts_with("mobile") {
            mobile
        } else {
            MADE
        };
        let row = vec![
            Cell::Null,
            Cell::Number(2),
            Cell::Null,
            Cell::Number(above),
            Cell::Number(0),
            Cell::Null,
            Cell::Number(MADE),
            Cell::Number(changed),
            text(guid),
        ];
        folders.push(tables.add("moz_bookmarks", row).unwrap());
    }
    for (root, folder) in [
        (Root::Menu, folders[1]),
        (Root::Toolbar, folders[2]),
        (Root::Other, folders[4]),
    ] {
        put_items(&mut tables, tree.root(root), folder);
    }
    sqlite::write(&tables, &FORM).unwrap()
}

fn put_items(tables: &mut Tables, items: &[Item], folder: i64) {
    for (at, item) in items.iter().enumerate() {
        let (kind, place, title, added) = match item {
            Item::Line => (3, Cell::Null, Cell::Null, 0),
            Item::Folder(one) => (2, Cell::Null, text(&one.title), one.added),
            Item::Mark(mark) => {
                let row = vec![Cell::Null, text(&mark.url)];
                let place = tables.add("moz_places", row).unwrap();
                (1, Cell::Number(place), text(&mark.title), mark.added)
            }
        };
        let time = Cell::Number(added * 1_000_000);
        let row = vec![
            Cell::Null,
            Cell::Number(kind),
            place,
            Cell::Number(folder),
            Cell::Number(at as i64),
            title,
            time.clone(),
            time,
            text("x"),
        ];
        let number = tables.add("moz_bookmarks", row).unwrap();
        if let Item::Folder(one) = item {
            put_items(tables, &one.items, number);
        }
    }
}

const FOLDER: &str = "DOMA_MADE_UP_FIREFOX";

/// What `process` below is called in this test program.
fn itself() -> String {
    let module = module_path!().split_once("::");
    format!("{}::process", module.unwrap_or_default().1)
}

/// A process of its own that has the lock. It ends with this, also if somebody kills the tests, because it reads until its input is over.
pub struct Process {
    child: Child,
    input: Option<ChildStdin>,
    output: BufReader<std::process::ChildStdout>,
}

impl Process {
    pub fn start(files: &Files) -> Process {
        files.starts();
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", &itself(), "--nocapture"])
            .env(FOLDER, &files.0)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let output = BufReader::new(child.stdout.take().unwrap());
        let mut process = Process {
            input: child.stdin.take(),
            child,
            output,
        };
        process.waits_for("it runs");
        process
    }

    fn waits_for(&mut self, what: &str) {
        let mut line = String::new();
        // The test program says something itself.
        while !line.ends_with(&format!("{what}\n")) {
            line.clear();
            assert_ne!(self.output.read_line(&mut line).unwrap(), 0, "it has ended");
        }
    }

    /// Its signal handler lets go of the lock after a crash, and its other threads go on.
    pub fn lets_go(&mut self) {
        writeln!(self.input.as_mut().unwrap(), "let go").unwrap();
        self.waits_for("it is free");
    }

    /// Returns once the process is gone.
    pub fn ends(mut self) {
        self.input = None;
        self.child.wait().unwrap();
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        self.input = None;
        let _ = self.child.wait();
    }
}

/// That process. In an ordinary test run it does nothing.
#[test]
fn process() {
    let Some(folder) = std::env::var_os(FOLDER) else {
        return;
    };
    let lock = File::options()
        .write(true)
        .open(Path::new(&folder).join(LOCK))
        .unwrap();
    // As Firefox takes it: for the process, and not for what is open. It waits while Doma has it.
    let mut wanted: libc::flock = unsafe { std::mem::zeroed() };
    wanted.l_type = libc::F_WRLCK as libc::c_short;
    let done = unsafe { libc::fcntl(lock.as_raw_fd(), libc::F_SETLKW, &raw const wanted) };
    assert_eq!(done, 0, "somebody else has it");
    println!("it runs");
    let mut lock = Some(lock);
    for line in std::io::stdin().lines() {
        assert_eq!(line.unwrap(), "let go");
        lock = None;
        println!("it is free");
    }
    drop(lock);
}
