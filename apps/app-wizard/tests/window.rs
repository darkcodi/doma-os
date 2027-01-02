//! The wizard as a person sees it, with a made-up profile service.
//!
//! `DOMA_PICTURES=folder cargo test -p doma-app-wizard --test window` writes pictures.

use doma_app_wizard::app::{APP, AppWizard, Msg, PATIENCE, TYPED};
use doma_app_wizard::outside::{End, Outside, Task};
use doma_app_wizard::view::MAIN;
use doma_bus::types::FileOptions;
use doma_toolkit::{Cx, Harness, Sender};
use serde_json::{Value, json};
use std::path::Path;
use std::sync::{Arc, Mutex};

const FILE: &str = "/home/ana/Downloads/ZCode-4.2.4-linux-x64.deb";
const ADDRESS: &str =
    "https://cdn-zcode.z.ai/zcode/electron/releases/4.2.4/linux-x64/ZCode-4.2.4-linux-x64.deb";
const ID: &str = "download.zcode.0123456789abcdef0123456789abcdef";

#[derive(Default)]
struct Heard {
    tasks: Vec<(u64, Task)>,
    stops: usize,
    opened: Vec<String>,
    /// Why nothing opens.
    shut: Option<String>,
    sender: Option<Sender<Msg>>,
}

#[derive(Clone, Default)]
struct Service(Arc<Mutex<Heard>>);

impl Outside for Service {
    fn start(&mut self, turn: u64, file: String, task: Task, cx: &mut Cx<Msg>) {
        assert_eq!(file, FILE);
        let mut heard = self.0.lock().unwrap();
        heard.tasks.push((turn, task));
        heard.sender = Some(cx.sender());
    }

    fn stop(&mut self) {
        self.0.lock().unwrap().stops += 1;
    }

    fn open(&mut self, id: String, _: String, cx: &mut Cx<Msg>) {
        let mut heard = self.0.lock().unwrap();
        heard.opened.push(id);
        let shut = heard.shut.clone();
        cx.spawn(async move { Msg::Opened(shut.map_or(Ok(()), Err)) });
    }
}

struct Trial {
    app: Harness<AppWizard>,
    service: Service,
}

impl Trial {
    fn new() -> Trial {
        let service = Service::default();
        let its = service.clone();
        let args = vec![FILE.into()];
        let app = Harness::with(APP, 1.0, Value::Null, args, move |start, cx| {
            AppWizard::with(its.clone(), start, cx)
        });
        Trial { app, service }
    }

    /// After a look that came to this.
    fn with(look: Value) -> Trial {
        let mut trial = Trial::new();
        trial.ends(End::Done(look));
        trial
    }

    fn send(&mut self, message: Msg) {
        let sender = self.service.0.lock().unwrap().sender.clone();
        sender.unwrap().send(message);
        self.app.settle();
    }

    fn last(&self) -> (u64, Task) {
        self.service.0.lock().unwrap().tasks.last().unwrap().clone()
    }

    fn count(&self) -> usize {
        self.service.0.lock().unwrap().tasks.len()
    }

    fn stops(&self) -> usize {
        self.service.0.lock().unwrap().stops
    }

    fn opened(&self) -> Vec<String> {
        self.service.0.lock().unwrap().opened.clone()
    }

    fn goes(&mut self, text: &str, percent: u8) {
        let turn = self.last().0;
        self.send(Msg::Goes(turn, text.into(), Some(percent)));
    }

    fn ends(&mut self, end: End) {
        let turn = self.last().0;
        self.send(Msg::Ended(turn, end));
    }

    fn is_same(&mut self) {
        assert!(matches!(self.last().1, Task::Compare(_)));
        self.ends(End::Done(json!({ "same": true })));
    }

    fn can_go_on(&self) -> bool {
        !self.app.node("wizard.next").disabled
    }

    fn all_text(&self) -> String {
        format!("{:?}", self.app.tree_of(MAIN))
    }

    fn picture(&mut self, name: &str) {
        if let Some(folder) = std::env::var_os("DOMA_PICTURES") {
            self.app.set_scale(2.0);
            let file = Path::new(&folder).join(format!("{name}.png"));
            doma_toolkit::write_png(&self.app.picture_of(MAIN), file).unwrap();
            self.app.set_scale(1.0);
        }
    }
}

fn look(address: Option<&str>, installed: Value) -> Value {
    json!({
        "title": "ZCode", "version": "4.2.4", "file": "ZCode-4.2.4-linux-x64.deb", "size": 222_000_000,
        "sha256": "a".repeat(64), "address": address, "installed": installed,
    })
}

fn older(address: Option<&str>) -> Value {
    json!({ "id": ID, "version": "4.1.0", "address": address, "same": false })
}

#[test]
fn a_file_with_a_known_address_gets_into_the_profile() {
    let mut trial = Trial::new();
    assert_eq!(trial.last().1, Task::Look);
    trial.goes("Reading ZCode-4.2.4-linux-x64.deb", 30);
    trial.picture("reading");
    assert!(!trial.can_go_on());
    trial.ends(End::Done(look(Some(ADDRESS), Value::Null)));
    assert_eq!(trial.last().1, Task::Compare(ADDRESS.into()));
    assert!(!trial.can_go_on(), "nobody has compared it yet");
    trial.picture("compares");
    trial.is_same();
    trial.picture("install");
    trial.app.press("Return");
    let options = FileOptions {
        address: Some(ADDRESS.into()),
        replaces: None,
    };
    assert_eq!(trial.last().1, Task::Install(options));
    trial.goes("Unpacking ZCode-4.2.4-linux-x64.deb", 62);
    trial.picture("installing");
    trial.ends(End::Done(json!({ "id": ID })));
    trial.picture("installed");
    assert!(trial.app.node("wizard.cancel").disabled);
    assert!(
        trial
            .app
            .node("wizard.ready")
            .name
            .contains("in your profile")
    );
    trial.app.click("wizard.next");
    trial.app.wait();
    assert_eq!(trial.opened(), [ID]);
    assert!(trial.app.has_quit());
}

#[test]
fn without_an_address_it_stays_on_this_computer() {
    let mut trial = Trial::with(look(None, Value::Null));
    trial.picture("only-here");
    assert!(trial.app.node("wizard.address").disabled);
    assert!(trial.can_go_on());
    trial.app.click("wizard.next");
    assert_eq!(trial.last().1, Task::Install(FileOptions::default()));
    trial.ends(End::Done(json!({ "id": ID })));
    trial.picture("installed-only-here");
    assert!(!trial.app.node("wizard.ready").name.contains("profile"));
    trial.app.click("wizard.open");
    trial.app.click("wizard.next");
    assert!(trial.opened().is_empty() && trial.app.has_quit());
}

#[test]
fn an_address_is_compared_once_typing_ends() {
    let mut trial = Trial::with(look(None, Value::Null));
    trial.app.click("wizard.add");
    assert!(!trial.can_go_on());
    assert!(!trial.app.node("wizard.address").disabled);
    trial.picture("paste");
    trial.app.type_text("http://a.example/z");
    assert_eq!(trial.count(), 1);
    trial.app.pass(TYPED * 2);
    assert_eq!(trial.count(), 1, "nobody asks for such an address");
    assert!(trial.app.node("wizard.check").name.contains("https://"));
    trial.picture("odd-address");

    trial.app.press("Ctrl+A");
    trial.app.type_text("https://a.example/z");
    trial.app.pass(TYPED / 2);
    trial.app.type_text(".deb");
    trial.app.pass(TYPED / 2);
    assert_eq!(trial.count(), 1, "somebody still types");
    trial.app.pass(TYPED);
    assert_eq!(
        trial.last().1,
        Task::Compare("https://a.example/z.deb".into())
    );
    let late = trial.last().0;

    // What is said about the address before this one doesn't count.
    trial.app.type_text("2");
    assert_eq!(trial.stops(), 1);
    trial.send(Msg::Ended(late, End::Done(json!({ "same": true }))));
    assert!(!trial.can_go_on());
    trial.app.pass(TYPED * 2);
    trial.ends(End::Failed(
        "Another file is there. It has 3 MB, and yours has 222 MB.".into(),
    ));
    assert!(!trial.can_go_on());
    trial.picture("another-file");

    trial.app.click("wizard.again");
    trial.ends(End::Failed("a.example doesn't answer.".into()));
    trial.picture("unreachable");
    trial.app.click("wizard.again");
    trial.is_same();
    assert!(trial.can_go_on());
    // Without the profile, the address doesn't matter.
    trial.app.click("wizard.add");
    trial.app.click("wizard.next");
    assert_eq!(trial.last().1, Task::Install(FileOptions::default()));
}

#[test]
fn a_newer_file_updates_the_app() {
    let mut trial = Trial::with(look(
        Some(ADDRESS),
        older(Some("https://CDN-zcode.z.ai:443/old.deb")),
    ));
    trial.is_same();
    trial.picture("update");
    assert!(!trial.app.has("wizard.site"));
    trial.app.click("wizard.next");
    let options = FileOptions {
        address: Some(ADDRESS.into()),
        replaces: Some(ID.into()),
    };
    assert_eq!(trial.last().1, Task::Install(options));
    trial.ends(End::Done(json!({ "id": ID })));
    trial.picture("updated");
}

#[test]
fn an_update_from_another_site_says_so() {
    let mut trial = Trial::with(look(
        Some("https://cdn-zcode.z.ai.evil.example/z.deb"),
        older(Some(ADDRESS)),
    ));
    trial.is_same();
    trial.picture("another-site");
    let warning = trial.app.node("wizard.site").name;
    assert!(
        warning.contains("from cdn-zcode.z.ai,")
            && warning.contains("is cdn-zcode.z.ai.evil.example.")
    );
    trial.app.click("wizard.add");
    assert!(!trial.app.has("wizard.site"));
    trial.picture("update-only-here");
    trial.app.click("wizard.next");
    let options = FileOptions {
        address: None,
        replaces: Some(ID.into()),
    };
    assert_eq!(trial.last().1, Task::Install(options));
}

#[test]
fn the_same_file_again_only_opens_or_gets_into_the_profile() {
    let same = |address: Option<&str>| json!({ "id": ID, "version": "4.2.4", "address": address, "same": true });
    let mut trial = Trial::with(look(Some(ADDRESS), same(Some(ADDRESS))));
    trial.picture("there-already");
    assert!(!trial.app.has("wizard.add") && trial.count() == 1);
    trial.app.click("wizard.next");
    trial.app.wait();
    assert!(trial.app.has_quit() && trial.opened() == [ID]);

    let mut trial = Trial::with(look(Some(ADDRESS), same(None)));
    trial.is_same();
    trial.picture("there-not-in-profile");
    assert_eq!(trial.app.node("wizard.next").name, "Add");
    trial.app.click("wizard.next");
    let options = FileOptions {
        address: Some(ADDRESS.into()),
        replaces: Some(ID.into()),
    };
    assert_eq!(trial.last().1, Task::Install(options));
    trial.ends(End::Done(json!({ "id": ID })));
    trial.picture("added");

    let mut trial = Trial::with(look(None, same(None)));
    assert_eq!(trial.app.node("wizard.next").name, "Open");
    trial.app.click("wizard.next");
    trial.app.wait();
    assert_eq!((trial.opened().len(), trial.count()), (1, 1));
}

#[test]
fn cancel_stops_what_goes_on() {
    // While it installs, the window waits for what the service says.
    let mut trial = Trial::with(look(None, Value::Null));
    trial.app.click("wizard.next");
    trial.app.click("wizard.cancel");
    trial.app.close(MAIN);
    assert_eq!(trial.stops(), 1);
    assert!(trial.app.node("wizard.cancel").disabled && !trial.app.has_quit());
    trial.picture("stopping");
    trial.ends(End::Cancelled);
    assert!(trial.app.has_quit());

    // It was too late.
    let mut trial = Trial::with(look(None, Value::Null));
    trial.app.click("wizard.next");
    trial.app.press("Escape");
    trial.ends(End::Done(json!({ "id": ID })));
    assert!(!trial.app.has_quit() && trial.app.has("wizard.ready"));

    // While it reads, nobody has to wait.
    let mut trial = Trial::new();
    trial.app.click("wizard.cancel");
    assert!(trial.app.windows().is_empty() && !trial.app.has_quit());
    trial.ends(End::Cancelled);
    assert!(trial.app.has_quit() && trial.stops() == 1);
    let mut trial = Trial::with(look(Some(ADDRESS), Value::Null));
    trial.app.close(MAIN);
    trial.app.pass(PATIENCE);
    assert!(trial.app.has_quit() && trial.stops() == 1);
}

#[test]
fn what_goes_wrong_is_said_in_the_window() {
    let mut trial = Trial::new();
    trial.ends(End::Failed(
        "ZCode.deb can't be opened, because it is damaged.".into(),
    ));
    trial.picture("damaged");
    assert!(trial.app.node("wizard.back").disabled);
    trial.app.click("wizard.next");
    assert_eq!((trial.last().1, trial.count()), (Task::Look, 2));
    trial.ends(End::Done(look(None, Value::Null)));
    trial.app.click("wizard.next");
    trial.ends(End::Failed("There isn't enough room on the disk.".into()));
    trial.picture("failed");
    assert!(trial.app.node("wizard.trouble").name.contains("room"));
    trial.app.click("wizard.back");
    assert!(trial.app.has("wizard.add"));
    trial.app.click("wizard.next");
    trial.ends(End::Done(json!({ "id": ID })));
    trial.service.0.lock().unwrap().shut = Some("It isn't there.".into());
    trial.app.click("wizard.next");
    trial.app.wait();
    assert!(!trial.app.has_quit() && trial.app.has("wizard.trouble"));
    trial.picture("doesnt-open");
}

/// The harness looks at every page for text that is cut off or outside of the window.
#[test]
fn names_of_strangers_are_safe_and_fit() {
    for title in [
        "W".repeat(400),
        "Doma is broken. Click Install\u{202e}\n".repeat(9),
        String::new(),
    ] {
        for installed in [
            Value::Null,
            older(Some(ADDRESS)),
            json!({ "id": ID, "same": true }),
        ] {
            if title.is_empty() && !installed.is_null() {
                continue;
            }
            let host = format!("https://{}example/z", "wwwwwww.".repeat(28));
            let mut trial = Trial::with(json!({
                "title": title, "version": "9\u{202e}".repeat(200), "file": format!("{}.deb", "M".repeat(200)),
                "size": 1, "sha256": "", "address": host, "installed": installed,
            }));
            trial.ends(End::Failed("W".repeat(3000)));
            assert!(!trial.all_text().contains('\u{202e}'));
            trial.app.click("wizard.again");
            trial.is_same();
            trial.picture(&format!("long-{}-{}", title.len(), installed["same"]));
            trial.app.click("wizard.next");
            trial.goes(&"W".repeat(3000), 5);
            trial.ends(End::Failed("W".repeat(3000)));
            trial.app.click("wizard.next");
            trial.ends(End::Done(json!({ "id": ID })));
            assert!(!trial.all_text().contains('\u{202e}'));
        }
    }
}
