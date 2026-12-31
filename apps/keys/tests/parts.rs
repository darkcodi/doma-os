//! Import, Export, the generator and leaked passwords as a person sees them, with a made-up Doma Keys, real files and the real reader.
//!
//! `DOMA_PICTURES=folder cargo test -p doma-keys-app --test parts` writes pictures.

use doma_desktop::Node;
use doma_keys::fake::Fake;
use doma_keys::window::{Page, Place};
use doma_keys::{AddOn, Role, Secret, Travel};
use doma_keys_app::import::files::will_choose;
use doma_keys_app::part::{self, Msg, Part, Stays};
use doma_keys_app::{export, generator, import, leaks};
use doma_toolkit::{
    App, AppInfo, Cx, Event, Harness, Sender, Start, View, ViewCx, WindowSpec, text,
};
use serde_json::json;
use std::cell::RefCell;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// One part, in the hands of something that does what the main window does.
struct Alone {
    part: Option<Box<dyn Part>>,
    copied: Option<Arc<zeroize::Zeroizing<String>>>,
    made: Arc<Mutex<Option<Secret>>>,
    went: Arc<Mutex<Vec<Place>>>,
}

impl App for Alone {
    type Msg = Msg;

    fn windows(&self) -> Vec<WindowSpec> {
        let main = WindowSpec::new("keys", "Doma Keys", 300.0, 100.0);
        let part = self.part.as_ref().map(|part| part.window());
        [main].into_iter().chain(part).collect()
    }

    fn view(&self, window: &str, cx: &ViewCx) -> View {
        match &self.part {
            Some(part) if part.key() == window => part.view(cx),
            _ => text("The main window"),
        }
    }

    fn event(&mut self, event: Event, cx: &mut Cx<Msg>) {
        let Some(part) = &mut self.part else { return };
        if event.window == part.key() && part.event(event, cx) == Stays::Closes {
            self.part = None;
        }
    }

    fn message(&mut self, message: Msg, cx: &mut Cx<Msg>) {
        let message = match message {
            Msg::Made(new) => {
                *self.made.lock().unwrap() = Some(new);
                return;
            }
            // The main window holds it for a minute.
            Msg::Copied { secret, .. } => {
                let text = Arc::new(zeroize::Zeroizing::new(secret.reveal().to_owned()));
                cx.copy_private(&text);
                self.copied = Some(text);
                let over = Msg::Done {
                    to: "keys",
                    what: 0,
                    done: Box::new(()),
                };
                cx.after(std::time::Duration::from_secs(60), over);
                return;
            }
            Msg::Done { to: "keys", .. } => {
                self.copied = None;
                return;
            }
            Msg::GoTo(place) => {
                self.went.lock().unwrap().push(place);
                return;
            }
            Msg::Words => {
                self.went.lock().unwrap().push(Place::page(Page::Words));
                return;
            }
            message => message,
        };
        let Some(part) = &mut self.part else { return };
        if part.message(message, cx) == Stays::Closes {
            self.part = None;
        }
    }
}

type Make = fn() -> Option<Box<dyn Part>>;

struct Stage {
    keys: Fake,
    folder: tempfile::TempDir,
    app: Harness<Alone>,
    /// A new password that the generator has handed over.
    made: Arc<Mutex<Option<Secret>>>,
    /// Other windows that it has led to.
    went: Arc<Mutex<Vec<Place>>>,
    sender: Arc<Mutex<Option<Sender<Msg>>>>,
}

thread_local! {
    static LIST: RefCell<String> = const { RefCell::new(String::new()) };
}

fn stage(keys: Fake, make: Make) -> Stage {
    // The build server has its folders somewhere else than whoever runs this for the pictures.
    let reader = std::env::var_os("DOMA_KEY_READER");
    let reader = reader.unwrap_or_else(|| env!("CARGO_BIN_EXE_doma-key-reader").into());
    doma_key_import::reader::testing::read_with(reader.into());
    let folder = tempfile::tempdir().unwrap();
    let socket = folder.path().join("owner");
    keys.serve(&socket, Role::Window).unwrap();
    part::at(&socket);
    const APP: AppInfo = AppInfo {
        id: "keys",
        name: "Doma Keys",
    };
    let made: Arc<Mutex<Option<Secret>>> = Arc::default();
    let sender: Arc<Mutex<Option<Sender<Msg>>>> = Arc::default();
    let went: Arc<Mutex<Vec<Place>>> = Arc::default();
    let (its_made, its_sender, its_went) = (made.clone(), sender.clone(), went.clone());
    let mut app = Harness::new(APP, move |_: Start, cx: &mut Cx<Msg>| {
        *its_sender.lock().unwrap() = Some(cx.sender());
        let mut part = make().unwrap();
        part.opened(cx);
        Alone {
            part: Some(part),
            copied: None,
            made: its_made.clone(),
            went: its_went.clone(),
        }
    });
    app.wait();
    Stage {
        keys,
        folder,
        app,
        made,
        went,
        sender,
    }
}

impl Stage {
    fn file(&self, name: &str, content: &[u8]) -> PathBuf {
        let path = self.folder.path().join(name);
        std::fs::write(&path, content).unwrap();
        path
    }

    fn picks(&mut self, button: &str, file: &Path) {
        will_choose(vec![file.into()]);
        self.app.click(button);
        self.app.wait();
    }

    fn says(&self, id: &str) -> String {
        self.app.node(id).name.clone()
    }

    /// Everything that a window says.
    fn all_words(&self, window: &str) -> String {
        fn collect(node: &Node, words: &mut String) {
            words.push_str(&node.name);
            words.push('\n');
            node.children.iter().for_each(|node| collect(node, words));
        }
        let mut words = String::new();
        collect(&self.app.tree_of(window), &mut words);
        words
    }

    fn picture(&mut self, window: &str, name: &str) {
        let Some(folder) = std::env::var_os("DOMA_PICTURES") else {
            return;
        };
        for scale in [1.0, 1.5, 2.0] {
            self.app.set_scale(scale);
            self.app.settle();
            let path = Path::new(&folder).join(format!("{name}@{scale}.png"));
            doma_toolkit::write_png(&self.app.picture_of(window), path).unwrap();
        }
        self.app.set_scale(1.0);
        self.app.settle();
    }
}

fn of_1password(count: usize) -> Vec<u8> {
    let titles = [
        "GitHub",
        "npm",
        "Hetzner",
        "Library",
        "Bank",
        "Mozilla add-ons",
        "Forum",
        "Shop",
    ];
    let mut items: Vec<_> = (0..count)
        .map(|number| {
            let title = match titles.get(number) {
                Some(title) => (*title).to_owned(),
                None => format!("Site {number}"),
            };
            let site = title.to_lowercase().replace(' ', "-");
            json!({
                "uuid": format!("u{number}"), "createdAt": 1_600_000_000, "updatedAt": 1_700_000_000,
                "categoryUuid": "001", "overview": {"title": title, "url": format!("https://{site}.example")},
                "details": {"loginFields": [
                    {"value": "sam", "designation": "username"},
                    {"value": format!("hunter {number}"), "designation": "password"},
                ]},
            })
        })
        .collect();
    items.push(json!({
        "uuid": "t", "categoryUuid": "112", "overview": {"title": "crates.io"},
        "details": {"sections": [{"fields": [
            {"id": "credential", "title": "credential", "value": {"concealed": "hunter token"}},
            {"id": "hostname", "title": "hostname", "value": {"string": "crates.io"}},
        ]}]},
    }));
    items.push(json!({
        "uuid": "d", "categoryUuid": "006", "overview": {"title": "Rental contract"},
        "details": {"documentAttributes": {"fileName": "contract.pdf"}},
    }));
    let data = json!({"accounts": [{"vaults": [{"attrs": {"name": "Personal", "uuid": "v"}, "items": items}]}]});
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    zip.start_file("export.data", zip::write::SimpleFileOptions::default())
        .unwrap();
    zip.write_all(data.to_string().as_bytes()).unwrap();
    zip.finish().unwrap().into_inner()
}

#[test]
fn an_export_of_1password_comes_in_and_goes_away() {
    let mut stage = stage(Fake::new(), import::open);
    stage.keys.set_travel(Travel::Together {
        last: None,
        waits: false,
    });
    let file = stage.file("passwords.1pux", &of_1password(8));
    assert!(stage.app.node("import.next").disabled);
    stage.picture("import", "f-9-import-which");
    stage.picks("import.choose", &file);
    stage.app.click("import.next");
    stage.app.wait();

    // What comes and what doesn't, and not one of the values.
    let words = stage.all_words("import");
    assert!(words.contains("8 logins, 1 token and 1 note."), "{words}");
    assert!(words.contains("Rental contract: the file contract.pdf isn't taken over."));
    assert!(!words.contains("hunter"), "{words}");
    stage.picture("import", "f-9-import-what");
    assert!(stage.keys.logged().is_empty());

    stage.app.click("import.next");
    stage.app.wait();
    let words = stage.all_words("import");
    assert!(words.contains("10 entries came in"), "{words}");
    assert!(words.contains("Passkeys") && words.contains("1 entry has a file in 1Password"));
    stage.app.click("import.same");
    stage.app.wait();
    assert_eq!(
        stage.went.lock().unwrap().pop(),
        Some(Place::page(Page::OnePassword))
    );
    // Something is only in the file, so nobody deletes it without a click.
    assert!(!stage.app.node("import.delete").checked.unwrap_or(true));
    stage.picture("import", "f-9-import-done");
    stage.app.click("import.delete");
    stage.app.click("import.next");
    stage.app.wait();
    assert!(!file.exists());
    assert!(!stage.app.has("import.next"), "it has closed");
    assert!(stage.went.lock().unwrap().is_empty());
}

/// Before Firefox has started with Doma's add-on, the other one is all that fills in passwords.
#[test]
fn nobody_is_told_to_turn_off_the_only_add_on() {
    for (add_on, words, has_box) in [
        (AddOn::There, "turn off the add-on of 1Password there", true),
        (AddOn::NotYet, "Keep the add-on of 1Password there", false),
        (AddOn::Off, "", false),
    ] {
        let keys = Fake::new();
        keys.set_add_on(add_on);
        let mut stage = stage(keys, import::open);
        let file = stage.file("passwords.1pux", &of_1password(2));
        stage.picks("import.choose", &file);
        for _ in 0..2 {
            stage.app.click("import.next");
            stage.app.wait();
        }
        let said = stage.all_words("import");
        assert!(said.contains(words), "{add_on:?}: {said}");
        assert_eq!(said.contains("add-on"), add_on != AddOn::Off, "{said}");
        assert_eq!(stage.app.has("import.stay-out"), has_box);
        stage.picture("import", &format!("f-import-add-on-{add_on:?}"));
    }
}

/// It has said **Tools**, and there is nothing like that.
#[test]
fn a_command_that_is_named_is_in_that_menu() {
    let mut stage = stage(Fake::new(), import::open);
    let key = doma_key_programs::keys::Key::new("work").unwrap();
    let file = stage.file("id_work", key.file().unwrap().as_bytes());
    stage.picks("import.choose", &file);
    for _ in 0..2 {
        stage.app.click("import.next");
        stage.app.wait();
    }
    let said = stage.all_words("import");
    let [menu, command] = doma_keys_app::view::MOVE_IN;
    assert!(
        said.contains(&format!("use {command} in the menu {menu}")),
        "{said}"
    );
}

#[test]
fn nothing_goes_away_before_the_words_are_typed() {
    let mut stage = stage(Fake::new(), import::open);
    let table = "name,url,username,password\nx,https://x.example,sam,hunter2\n";
    let file = stage.file("passwords.csv", table.as_bytes());
    stage.picks("import.choose", &file);
    stage.app.click("import.next");
    stage.app.wait();
    stage.app.click("import.next");
    stage.app.wait();
    assert!(!stage.app.has("import.delete"));
    assert!(
        stage
            .all_words("import")
            .contains("until you have typed the 24 words")
    );
    let mut other = self::stage(stage.keys.clone(), import::open);
    let more = other.file(
        "more.csv",
        b"name,url,username,password\ny,https://y.example,sam,pw\n",
    );
    other.picks("import.choose", &more);
    for _ in 0..3 {
        other.app.click("import.next");
        other.app.wait();
    }
    assert_eq!(*other.went.lock().unwrap(), [Place::page(Page::Words)]);
    part::at(&stage.folder.path().join("owner"));

    // They are typed in another window meanwhile.
    stage.keys.set_travel(Travel::OnlyHere {
        why: doma_keys::Why::NoRepository,
    });
    let status = doma_keys::Client::at(&stage.folder.path().join("owner"))
        .unwrap()
        .status()
        .unwrap();
    assert!(status.files_may_go());
    let happened = Msg::Happened(doma_keys::Event::Status(status));
    stage
        .sender
        .lock()
        .unwrap()
        .as_ref()
        .unwrap()
        .send(happened);
    stage.app.wait();
    assert_eq!(stage.app.node("import.delete").checked, Some(true));
    // Another file has the name now.
    stage.file("passwords.csv", b"something else");
    stage.app.click("import.next");
    stage.app.wait();
    assert!(
        stage
            .says("import.says")
            .contains("Another file has this name now")
    );
    assert!(file.exists());
}

#[test]
fn a_wrong_file_and_a_locked_key_say_what_they_want() {
    let mut stage = stage(Fake::new(), import::open);
    let odd = stage.file("photo.jpg", b"\xff\xd8\xff\xe0 hunter2");
    stage.picks("import.choose", &odd);
    stage.app.click("import.next");
    stage.app.wait();
    assert_eq!(
        stage.says("import.says"),
        "Doma Keys can't read this kind of file."
    );

    let key = stage.folder.path().join("id_old");
    let made = std::process::Command::new("ssh-keygen")
        .args(["-q", "-t", "ed25519", "-N", "words", "-C", "sam@pc", "-f"])
        .arg(&key)
        .status()
        .unwrap();
    assert!(made.success());
    stage.picks("import.choose", &key);
    stage.app.click("import.next");
    stage.app.wait();
    assert!(
        stage.app.node("import.next").disabled,
        "it waits for the passphrase"
    );
    stage.app.click("import.secret");
    stage.app.type_text("wrong");
    stage.app.click("import.next");
    stage.app.wait();
    assert!(stage.says("import.says").contains("isn't the passphrase"));
    stage.picture("import", "f-9-import-passphrase");
    stage.app.click("import.secret");
    stage.app.type_text("words");
    stage.app.click("import.next");
    stage.app.wait();
    assert!(stage.all_words("import").contains("1 SSH key."));
    stage.app.click("import.next");
    stage.app.wait();
    assert!(
        !stage.app.has("import.delete"),
        "Move in SSH keys… does that"
    );
    assert!(key.exists());
}

#[test]
fn an_encrypted_copy_comes_back_with_the_words() {
    let mut stage = stage(Fake::with_content(), export::open);
    let copy = stage.folder.path().join("copy.doma-keys");
    stage.picture("export", "f-9-export");
    stage.picks("export.save", &copy);
    assert!(
        stage
            .says("export.says")
            .contains("Only the 24 words open it")
    );
    assert_eq!(
        stage.keys.asked().len(),
        1,
        "the guard has asked, and nobody else"
    );
    use std::os::unix::fs::PermissionsExt;
    let mode = std::fs::metadata(&copy).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);

    let mut back = self::stage(stage.keys.clone(), import::open);
    back.picks("import.choose", &copy);
    back.app.click("import.next");
    back.app.wait();
    back.app.click("import.secret");
    back.app.type_text("amber banana");
    back.app.click("import.next");
    back.app.wait();
    assert!(back.says("import.says").contains("24 words"));
    back.app.click("import.secret");
    back.app.type_text(&["amber"; 24].join(" "));
    back.app.click("import.next");
    back.app.wait();
    assert!(
        back.all_words("import")
            .contains("Everything was here already")
    );

    // The drive has damaged a part of it.
    let mut bad = std::fs::read(&copy).unwrap();
    bad.push(b'!');
    std::fs::write(&copy, bad).unwrap();
    let mut back = self::stage(stage.keys.clone(), import::open);
    back.picks("import.choose", &copy);
    back.app.click("import.next");
    back.app.wait();
    back.app.click("import.secret");
    back.app.type_text(&["amber"; 24].join(" "));
    back.app.click("import.next");
    back.app.wait();
    let words = back.all_words("import");
    assert!(
        words.contains("1 entry of this copy doesn't open."),
        "{words}"
    );
    assert!(words.contains("Nothing new came in"), "{words}");
}

#[test]
fn a_no_in_the_window_of_the_guard_writes_nothing() {
    let mut stage = stage(Fake::with_content(), export::open);
    stage.keys.will_say(doma_guard::Answer::No);
    stage.app.click("export.table");
    let table = stage.folder.path().join("p.csv");
    stage.picks("export.save", &table);
    assert_eq!(stage.says("export.says"), "You didn't allow it.");
    assert!(!table.exists());
    stage.picks("export.save", &table);
    assert!(
        stage
            .says("export.says")
            .contains("Delete it as soon as the other program has it")
    );
    assert!(
        std::fs::read_to_string(&table)
            .unwrap()
            .starts_with("title,url,")
    );
}

#[test]
fn ssh_keys_go_out_as_files_that_only_the_owner_can_read() {
    let mut stage = stage(Fake::with_content(), export::open);
    stage.app.click("export.keys");
    stage.picture("export", "f-9-export-keys");
    // Not the one in the middle.
    stage.app.click("export.key.1");
    let folder = stage.folder.path().join("out");
    std::fs::create_dir(&folder).unwrap();
    stage.picks("export.save", &folder);
    assert!(
        stage.says("export.says").starts_with("2 keys are in"),
        "{}",
        stage.says("export.says")
    );
    let mut names: Vec<String> = std::fs::read_dir(&folder)
        .unwrap()
        .map(|file| file.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    assert_eq!(names, ["Laptop", "Laptop.pub", "Server", "Server.pub"]);
    use std::os::unix::fs::PermissionsExt;
    let mode = std::fs::metadata(folder.join("Server"))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600);
    assert_eq!(stage.keys.revealed().len(), 2);
    // Never over a file that is there.
    std::fs::write(folder.join("Server"), "mine").unwrap();
    std::fs::remove_file(folder.join("Laptop")).unwrap();
    std::fs::remove_file(folder.join("Laptop.pub")).unwrap();
    stage.picks("export.save", &folder);
    assert!(
        stage
            .says("export.says")
            .starts_with("1 of 2 are written. There is a file")
    );
    assert_eq!(
        std::fs::read_to_string(folder.join("Server")).unwrap(),
        "mine"
    );
}

#[test]
fn a_new_password_is_made_copied_for_a_minute_and_used() {
    let mut stage = stage(Fake::new(), generator::open);
    let first = stage.says("generator.password");
    assert_eq!(first.len(), 20);
    stage.picture("generator", "f-9-generator");
    stage.app.click("generator.signs");
    let second = stage.says("generator.password");
    assert_ne!(first, second);
    assert!(second.chars().any(|c| !c.is_alphanumeric()));
    stage.app.click("generator.length");
    let length = stage.says("generator.password").len();
    assert_eq!(stage.says("generator.count"), length.to_string());
    stage.app.click("generator.copy");
    let shown = stage.says("generator.password");
    assert_eq!(*stage.app.clipboard(), shown);
    stage.app.pass(std::time::Duration::from_secs(61));
    assert_eq!(*stage.app.clipboard(), "");
    stage.app.click("generator.copy");
    assert!(stage.says("generator.says").contains("clipboard"));
    stage.app.click("generator.new");
    assert!(
        !stage.says("generator.says").contains("clipboard"),
        "not this one"
    );
    let shown = stage.says("generator.password");
    stage.app.click("generator.copy");
    stage.app.click("generator.use");
    stage.app.wait();
    assert!(!stage.app.has("generator.use"));
    // Somebody closes it to get at the page where it belongs.
    assert_eq!(*stage.app.clipboard(), shown);
    stage.app.pass(std::time::Duration::from_secs(61));
    assert_eq!(*stage.app.clipboard(), "");
    let made = stage.made.lock().unwrap().clone().unwrap();
    assert_eq!(made.reveal(), shown);
}

/// A list on this computer, which writes down what it was asked.
fn list(answer: &'static str, status: &'static str) -> (String, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}/range/", listener.local_addr().unwrap());
    let asked: Arc<Mutex<Vec<String>>> = Arc::default();
    let heard = asked.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let heard = heard.clone();
            std::thread::spawn(move || {
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut stream = stream;
                loop {
                    let mut request = String::new();
                    while reader
                        .read_line(&mut request)
                        .is_ok_and(|length| length > 2)
                    {}
                    if request.trim().is_empty() {
                        return;
                    }
                    heard.lock().unwrap().push(request);
                    let length = answer.len();
                    let head =
                        format!("HTTP/1.1 {status}\r\nContent-Length: {length}\r\n\r\n{answer}");
                    if stream.write_all(head.as_bytes()).is_err() {
                        return;
                    }
                }
            });
        }
    });
    (address, asked)
}

fn with_list() -> Option<Box<dyn Part>> {
    Some(leaks::at(&LIST.with_borrow(Clone::clone)))
}

#[test]
fn the_list_hears_five_letters_and_nothing_else() {
    let (address, asked) = list("003D68EB55068C33ACE09247EE4C639306B:3\r\n", "200 OK");
    LIST.set(address);
    let mut stage = stage(Fake::with_content(), with_list);
    stage.picture("leaks", "f-9-leaks-about");
    assert!(asked.lock().unwrap().is_empty(), "nobody has clicked yet");
    stage.app.click("leaks.check");
    stage.app.wait();
    let asked = asked.lock().unwrap().clone();
    assert_eq!(asked.len(), 1);
    let first = asked[0].lines().next().unwrap();
    assert_eq!(first, "GET /range/0A1B2 HTTP/1.1");
    let small = asked[0].to_lowercase();
    assert!(small.contains("add-padding: true"));
    for owner in ["sam", "library", "darkcodi", "cookie", "referer"] {
        assert!(!small.contains(owner), "{small}");
    }
    assert!(stage.all_words("leaks").contains("Library"));
    assert!(
        stage
            .says("leaks.result")
            .starts_with("One password is in these lists")
    );
    stage.picture("leaks", "f-9-leaks-done");
}

#[test]
fn a_list_that_doesnt_answer_is_a_sentence() {
    let (address, _) = list("slow down", "429 Too Many Requests");
    LIST.set(address);
    let mut busy = stage(Fake::with_content(), with_list);
    busy.app.click("leaks.check");
    busy.app.wait();
    assert!(busy.says("leaks.says").contains("said no (429)"));
    LIST.set("http://127.0.0.1:1/range/".into());
    let mut gone = stage(Fake::with_content(), with_list);
    gone.app.click("leaks.check");
    gone.app.wait();
    assert!(gone.says("leaks.says").contains("can't be reached"));
}

/// The service gives at most 20 values in a minute. The rest has to get out as well, and into the same folder.
#[test]
fn the_other_keys_go_out_a_minute_later() {
    let keys = Fake::new();
    for number in 0..5 {
        let title = format!("Key {number}");
        keys.add(doma_keys::NewEntry::ssh_key(&title, Secret::new("made-up")));
    }
    keys.gives_only(Some(3));
    let mut stage = stage(keys, export::open);
    stage.app.click("export.keys");
    let folder = stage.folder.path().join("out");
    std::fs::create_dir(&folder).unwrap();
    stage.picks("export.save", &folder);
    let says = stage.says("export.says");
    assert!(says.starts_with("3 of 5 are written."), "{says}");
    assert_eq!(stage.app.node("export.key.0").checked, Some(false));
    assert_eq!(stage.app.node("export.key.4").checked, Some(true));
    stage.keys.gives_only(None);
    stage.picks("export.save", &folder);
    let says = stage.says("export.says");
    assert!(says.starts_with("2 keys are in"), "{says}");
    assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 5);
}

/// *None of your passwords* would be wrong, and it is what somebody has clicked for.
#[test]
fn a_leak_that_was_ignored_is_still_a_leak() {
    let (address, _) = list("003D68EB55068C33ACE09247EE4C639306B:3\r\n", "200 OK");
    LIST.set(address);
    let keys = Fake::with_content();
    let mut first = stage(keys.clone(), with_list);
    first.app.click("leaks.check");
    first.app.wait();
    let socket = first.folder.path().join("owner");
    let mut client = doma_keys::Client::at(&socket).unwrap();
    let hints = client.hints().unwrap().into_iter();
    let leaks = hints.filter(|hint| matches!(hint.about, doma_keys::About::Leaked(_)));
    client
        .ask(&doma_keys::Request::Ignore {
            hints: leaks.collect(),
        })
        .unwrap();
    let mut second = stage(keys, with_list);
    second.app.click("leaks.check");
    second.app.wait();
    let says = second.says("leaks.result");
    assert!(says.starts_with("One password is in these lists"), "{says}");
}
