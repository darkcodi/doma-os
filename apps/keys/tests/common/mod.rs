//! The window against a made-up Doma Keys at a real socket, and a guard that is only a list.
#![allow(dead_code)]

use doma_keys::fake::{Fake, content};
use doma_keys::{Client, Id, Reply, Request, Role};
use doma_keys_app::app::{APP, Keys, Own};
use doma_keys_app::outside::{Guarded, Outside};
use doma_keys_app::part::{self, Msg};
use doma_keys_app::profile::Own as Profile;
use doma_keys_app::view::ROW;
use doma_toolkit::*;
use serde_json::Value as Json;
use std::io::{Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

/// The harness begins on 24 December at 14:05, and the pictures are from the 30th at 14:05:12.
const TO_THE_PICTURE: Duration = Duration::from_secs(6 * 24 * 3600 + 12);

#[derive(Default)]
pub struct Said {
    pub guarded: Guarded,
    /// The guard doesn't answer.
    pub fails: Option<String>,
    /// `site https://github.com`, `take back [1]`
    pub did: Vec<String>,
    /// The mark of the profile's recovery key. Empty if it has none, and `None` if nobody says so.
    pub recovery_key: Option<String>,
}

#[derive(Clone, Default)]
pub struct Pretended(pub Arc<Mutex<Said>>);

impl Pretended {
    fn did(&self, what: String) {
        self.0.lock().unwrap().did.push(what);
    }

    pub fn has_done(&self) -> Vec<String> {
        self.0.lock().unwrap().did.clone()
    }
}

impl Outside for Pretended {
    fn follow_guard(&mut self, _: &mut Cx<Msg>) {}

    fn read_guard(&mut self, cx: &mut Cx<Msg>) {
        let said = self.0.lock().unwrap();
        let guarded = match said.fails.clone() {
            Some(why) => Err(why),
            None => Ok(said.guarded.clone()),
        };
        cx.work(|| Msg::Own(Own::Guard(guarded)));
    }

    fn take_back(&mut self, grants: Vec<u64>, cx: &mut Cx<Msg>) {
        self.did(format!("take back {grants:?}"));
        let mut said = self.0.lock().unwrap();
        said.guarded
            .allowed
            .retain(|grant| !grants.contains(&grant.id));
        cx.work(|| Msg::Own(Own::TakenBack(Ok(()))));
    }

    fn site(&mut self, address: String, _: &mut Cx<Msg>) {
        self.did(format!("site {address}"));
    }

    fn app(&mut self, app: &'static str, _: &mut Cx<Msg>) {
        self.did(format!("app {app}"));
    }

    fn start(&mut self, app: part::OtherApp, _: &mut Cx<Msg>) {
        self.did(format!("start {app:?}"));
    }

    fn read_profile(&mut self, cx: &mut Cx<Msg>) {
        if let Some(mark) = self.0.lock().unwrap().recovery_key.clone() {
            let own = Profile {
                mark: Some(mark).filter(|mark| !mark.is_empty()),
                ..Profile::default()
            };
            cx.work(|| Msg::Own(Own::Profile(Ok(own))));
        }
    }
}

pub struct World {
    pub keys: Fake,
    pub guard: Pretended,
    folder: tempfile::TempDir,
}

impl World {
    pub fn new(keys: Fake) -> World {
        let folder = tempfile::tempdir().unwrap();
        keys.serve(&folder.path().join("owner"), Role::Window)
            .unwrap();
        let guard = Pretended::default();
        let now = content::now();
        guard.0.lock().unwrap().guarded = Guarded {
            log: [content::log(&now), content::log_before(&now)].concat(),
            allowed: content::allowed(&now),
        };
        World {
            keys,
            guard,
            folder,
        }
    }

    /// The content of the pictures.
    pub fn of_the_pictures() -> World {
        World::new(Fake::with_content())
    }

    pub fn open(&self) -> Harness<Keys> {
        self.open_at(&[], Json::Null)
    }

    pub fn open_at(&self, words: &[&str], saved: Json) -> Harness<Keys> {
        let mut app = self.open_with(&self.folder.path().join("owner"), words, saved);
        app.wait_until("the window has something to show", |app| {
            app.has("keys.title") || app.has("keys.empty")
        });
        app.wait();
        app
    }

    /// With another service at this socket, or none.
    pub fn open_with(&self, socket: &Path, words: &[&str], saved: Json) -> Harness<Keys> {
        part::at(socket);
        let guard = self.guard.clone();
        let words = words.iter().map(|word| (*word).to_owned()).collect();
        let mut app = Harness::with(APP, 1.0, saved, words, move |start, cx| {
            Keys::with(guard.clone(), start, cx)
        });
        app.pass(TO_THE_PICTURE);
        app
    }

    /// What is half typed and sealed.
    pub fn draft(&self) -> String {
        let mut keys = Client::at(&self.socket()).unwrap();
        match keys.ask(&Request::Draft) {
            Ok(Reply::Secret(draft)) => draft.reveal().into(),
            other => panic!("{other:?}"),
        }
    }

    pub fn socket(&self) -> PathBuf {
        self.folder.path().join("owner")
    }

    /// The first one of this name.
    pub fn id(&self, title: &str) -> Id {
        use doma_keys::Core;
        let rows = self.keys.rows().into_iter();
        rows.filter(|row| row.title == title)
            .map(|row| row.id)
            .next()
            .unwrap_or_else(|| panic!("there is no {title}"))
    }

    pub fn row(&self, title: &str) -> String {
        format!("{ROW}{}", self.id(title))
    }

    pub fn choose(&self, app: &mut Harness<Keys>, title: &str) {
        app.call(&[&format!("--entry={}", self.id(title))]);
        app.wait();
    }
}

/// `DOMA_PICTURES=folder cargo test -p doma-keys-app --test window` writes pictures, at 100% and at 150%.
pub fn picture(app: &mut Harness<Keys>, window: &str, name: &str) {
    if let Some(folder) = std::env::var_os("DOMA_PICTURES") {
        for (scale, end) in [(1.0, ""), (1.5, "-1.5"), (2.0, "-2")] {
            app.set_scale(scale);
            let file = Path::new(&folder).join(format!("{name}{end}.png"));
            doma_toolkit::write_png(&app.picture_of(window), file).unwrap();
        }
        app.set_scale(1.0);
    }
}

/// Everything that a test or a screen reader finds in a window.
pub fn all_of(app: &Harness<Keys>, window: &str) -> String {
    fn add(node: &doma_screens::protocol::Node, all: &mut String) {
        for part in [Some(&node.id), Some(&node.name), node.value.as_ref()] {
            all.push_str(part.map_or("", String::as_str));
            all.push('\n');
        }
        node.children.iter().for_each(|child| add(child, all));
    }
    let mut all = String::new();
    add(&app.tree_of(window), &mut all);
    all
}

/// Stands between the window and the service. It can hang up, as a service that is replaced, and hold back what both say.
pub struct Between {
    /// The window comes here.
    pub place: PathBuf,
    service: PathBuf,
    listener: Option<UnixListener>,
    ends: Arc<Mutex<Vec<UnixStream>>>,
    held: Arc<(Mutex<Held>, Condvar)>,
}

/// What doesn't get through right now.
#[derive(Default)]
struct Held {
    all: bool,
    answers: bool,
}

impl Between {
    pub fn new(world: &World) -> Between {
        let mut between = Between {
            place: world.folder.path().join("between"),
            service: world.socket(),
            listener: None,
            ends: Arc::default(),
            held: Arc::default(),
        };
        between.answers();
        between
    }

    /// There is a service again.
    pub fn answers(&mut self) {
        let listener = UnixListener::bind(&self.place).unwrap();
        self.listener = Some(listener.try_clone().unwrap());
        let (service, ends, held) = (self.service.clone(), self.ends.clone(), self.held.clone());
        std::thread::spawn(move || {
            for (at, window) in listener.incoming().enumerate() {
                let Ok(window) = window else { return };
                let service = UnixStream::connect(&service).unwrap();
                // The first one is for the events, and nobody asks anything there.
                let answers = [false, at > 0];
                let ways = [(&window, &service), (&service, &window)];
                for ((from, to), is_answer) in ways.into_iter().zip(answers) {
                    let (mut from, mut to) = (from.try_clone().unwrap(), to.try_clone().unwrap());
                    let held = held.clone();
                    std::thread::spawn(move || {
                        // The service greets first, and that is no answer.
                        let (mut bytes, mut has_greeted) = ([0; 4096], false);
                        while let Ok(count @ 1..) = from.read(&mut bytes) {
                            let (is_held, news) = &*held;
                            let waits = |held: &mut Held| {
                                held.all || held.answers && is_answer && has_greeted
                            };
                            let free = news.wait_while(is_held.lock().unwrap(), waits);
                            drop(free.unwrap());
                            has_greeted = true;
                            if to.write_all(&bytes[..count]).is_err() {
                                break;
                            }
                        }
                        let _ = to.shutdown(std::net::Shutdown::Both);
                    });
                }
                ends.lock().unwrap().extend([window, service]);
            }
        });
    }

    pub fn hangs_up(&mut self) {
        std::fs::remove_file(&self.place).unwrap();
        if let Some(listener) = self.listener.take() {
            rustix::net::shutdown(&listener, rustix::net::Shutdown::Both).unwrap();
        }
        for end in self.ends.lock().unwrap().drain(..) {
            let _ = end.shutdown(std::net::Shutdown::Both);
        }
    }

    /// Nothing gets through, in neither direction.
    pub fn holds(&self, holds: bool) {
        self.held.0.lock().unwrap().all = holds;
        self.held.1.notify_all();
    }

    /// The service hears every question and does what it is asked, and only its answers are late. What happens there is still heard.
    pub fn holds_answers(&self, holds: bool) {
        self.held.0.lock().unwrap().answers = holds;
        self.held.1.notify_all();
    }
}

/// Nobody waits for ever, also not the threads of a test that has failed.
impl Drop for Between {
    fn drop(&mut self) {
        self.holds(false);
        self.holds_answers(false);
    }
}
