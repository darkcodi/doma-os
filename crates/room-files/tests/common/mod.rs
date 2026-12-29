//! A made-up owner with files, a gate that answers for him, and a real mount.

#![allow(dead_code)]

use doma_permissions::{
    App, Asking, Everywhere, FileRule, Gate, Kind, Level, May, Request, Verdict,
};
use doma_room_files::{Folders, Served};
use std::ffi::CString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Condvar, Mutex, OnceLock, mpsc};
use std::time::Duration;
use tokio::sync::watch;

const WORLD: &str = "DOMA_TEST_WORLD";
/// Nothing in these tests takes that long. Whoever waits longer hangs.
pub const DEADLINE: Duration = Duration::from_secs(20);

fn unshare() -> Command {
    let mut c = Command::new("unshare");
    c.args(["--map-current-user", "--keep-caps", "--mount"]);
    c.args(["--propagation", "private", "--kill-child", "--fork", "--"]);
    c
}

fn mounts_work() -> bool {
    static WORKS: OnceLock<bool> = OnceLock::new();
    *WORKS.get_or_init(|| {
        let works = Path::new("/dev/fuse").exists()
            && unshare().arg("true").status().is_ok_and(|s| s.success())
            && fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open("/dev/fuse")
                .is_ok();
        if !works {
            eprintln!("skipped: no FUSE or no user namespaces here");
        }
        works
    })
}

/// Runs a test in a namespace where it may mount. `name` is the name of the test function, because the test starts itself again there.
pub fn world(name: &str, test: impl FnOnce(&World)) {
    if let Some(base) = std::env::var_os(WORLD) {
        test(&World::new(Path::new(&base)));
        return;
    }
    if !mounts_work() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let status = unshare()
        .arg(std::env::current_exe().unwrap())
        .args(["--exact", name, "--nocapture", "--test-threads=1"])
        .env(WORLD, dir.path())
        .status();
    assert!(status.unwrap().success(), "see above");
}

pub struct World {
    pub base: PathBuf,
    /// What the app sees, with the same path as the owner's Home.
    pub home: PathBuf,
    /// Home as the owner sees it.
    pub owner: PathBuf,
    /// The app's own home on the disk.
    pub own: PathBuf,
    /// A drive as the app sees it, and as it is.
    pub drive: PathBuf,
    pub real_drive: PathBuf,
    pub gate: Arc<Owner>,
    served: Mutex<Option<Served>>,
}

impl World {
    fn new(base: &Path) -> World {
        let path = |name: &str| base.join(name);
        for folder in ["home", "owner", "at", "usb", "rooms/app"] {
            fs::create_dir_all(path(folder)).unwrap();
        }
        let home = path("home");
        for (file, text) in [
            ("Documents/a.txt", "about a"),
            ("Documents/b.txt", "about b"),
            ("Documents/deep/er/c.txt", "about c"),
            ("Pictures/sea.png", "blue"),
            ("Secret/key", "secret"),
            ("letter.txt", "dear"),
            (".ssh/id", "secret"),
            (".config/user-dirs.dirs", "XDG_MUSIC_DIR=\"$HOME/Musik\"\n"),
            ("Musik/song.ogg", "la"),
        ] {
            let file = home.join(file);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, text).unwrap();
        }
        fs::write(path("usb/film.mkv"), "film").unwrap();
        let folders = Folders {
            home: home.clone(),
            own: path("rooms/app/home"),
            others: vec![path("usb")],
        };
        let gate = Arc::new(Owner::new(&home));
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        // A runtime runs only while somebody is in it.
        let handle = runtime.handle().clone();
        std::thread::spawn(move || runtime.block_on(std::future::pending::<()>()));
        let at = path("at");
        let fuse = doma_room_files::mount(&at).unwrap();
        let served = {
            let _inside = handle.enter();
            let everywhere = Everywhere::default();
            doma_room_files::serve(fuse, folders.clone(), gate.clone(), everywhere).unwrap()
        };
        bind(&home, &path("owner"));
        let places = folders.places(&at);
        bind(&places[0].0, &places[0].1);
        World {
            base: base.to_owned(),
            owner: path("owner"),
            own: folders.own.clone(),
            drive: places[1].0.clone(),
            real_drive: path("usb"),
            home,
            gate,
            served: Mutex::new(Some(served)),
        }
    }

    pub fn close(&self, folder: &str) {
        let everywhere = Everywhere {
            closed_folders: vec![folder.into()],
            ..Default::default()
        };
        self.gate.state.lock().unwrap().everywhere = everywhere.clone();
        self.served
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .everywhere(everywhere);
    }

    /// `doma-room` is gone.
    pub fn stop(&self) {
        drop(self.served.lock().unwrap().take());
    }
}

fn bind(from: &Path, to: &Path) {
    let none: Option<&std::ffi::CStr> = None;
    let flags = rustix::mount::MountFlags::BIND;
    rustix::mount::mount(from, to, "", flags, none).unwrap();
}

struct State {
    app: App,
    everywhere: Everywhere,
    asked: Vec<Request>,
    refused: Vec<Request>,
}

/// Decides with the real rules, and answers questions as a test says.
pub struct Owner {
    state: Mutex<State>,
    news: Condvar,
    says: watch::Sender<Option<May>>,
}

impl Owner {
    fn new(_home: &Path) -> Owner {
        Owner {
            state: Mutex::new(State {
                app: App::default(),
                everywhere: Everywhere::default(),
                asked: Vec::new(),
                refused: Vec::new(),
            }),
            news: Condvar::new(),
            says: watch::Sender::new(Some(May::No)),
        }
    }

    /// From now on, this is the answer to every question.
    pub fn says(&self, may: May) {
        self.says.send_replace(Some(may));
    }

    /// From now on, questions stay open.
    pub fn thinks(&self) {
        self.says.send_replace(None);
    }

    pub fn allow(&self, path: &str, may: May) {
        let rule = FileRule {
            path: path.into(),
            may,
            is_folder: true,
            last_used: None,
            until_closed: false,
        };
        let mut state = self.state.lock().unwrap();
        state.app.files.retain(|r| r.path != path);
        state.app.files.push(rule);
    }

    pub fn level(&self, level: Level) {
        let mut state = self.state.lock().unwrap();
        state.app.levels.insert(Kind::Folders, level);
    }

    pub fn forget(&self) {
        self.state.lock().unwrap().app = App::default();
    }

    /// What was asked since the last time, as `read ~/a` or `change ~/a/`.
    pub fn asked(&self) -> Vec<String> {
        let asked = std::mem::take(&mut self.state.lock().unwrap().asked);
        asked.iter().map(shown).collect()
    }

    /// What an old no has stopped since the last time. The owner hears about these.
    pub fn refused(&self) -> Vec<String> {
        let refused = std::mem::take(&mut self.state.lock().unwrap().refused);
        refused.iter().map(shown).collect()
    }

    /// Waits until so many questions are open.
    pub fn wait_for(&self, questions: usize) {
        let state = self.state.lock().unwrap();
        let less = |s: &mut State| s.asked.len() < questions;
        let (state, time) = self.news.wait_timeout_while(state, DEADLINE, less).unwrap();
        assert!(!time.timed_out(), "only {:?}", state.asked);
    }
}

fn shown(request: &Request) -> String {
    match request {
        Request::File {
            path,
            is_folder,
            change,
        } => {
            let how = if *change { "change" } else { "read" };
            format!("{how} {path}{}", if *is_folder { "/" } else { "" })
        }
        other => format!("{other:?}"),
    }
}

/// The gate needs itself in its futures.
impl Gate for Owner {
    fn look(&self, request: &Request) -> Verdict {
        let verdict = self.peek(request);
        if verdict == Verdict::No {
            self.state.lock().unwrap().refused.push(request.clone());
        }
        verdict
    }

    fn has_line(&self, path: &str) -> bool {
        self.state.lock().unwrap().app.has_line(path)
    }

    fn closed_inside(&self, folder: &str) -> Option<bool> {
        let state = self.state.lock().unwrap();
        Some(state.app.has_closed_inside(&state.everywhere, folder))
    }

    fn peek(&self, request: &Request) -> Verdict {
        let state = self.state.lock().unwrap();
        state.app.verdict(&state.everywhere, request)
    }

    fn ask(&self, request: Request) -> Asking {
        self.state.lock().unwrap().asked.push(request.clone());
        self.news.notify_all();
        let mut says = self.says.subscribe();
        Box::pin(async move {
            let may = says.wait_for(Option::is_some).await.unwrap().unwrap();
            let Request::File { change, .. } = request else {
                return Verdict::No;
            };
            match may {
                May::ReadAndChange => Verdict::Yes,
                May::Read if !change => Verdict::Yes,
                May::EmptyFolder => Verdict::EmptyFolder,
                _ => Verdict::No,
            }
        })
    }
}

/// Runs something that may hang, in a thread of its own.
pub fn within<T: Send + 'static>(what: impl FnOnce() -> T + Send + 'static) -> T {
    let answer = start(what);
    answer.recv_timeout(DEADLINE).expect("it hangs")
}

pub fn start<T: Send + 'static>(what: impl FnOnce() -> T + Send + 'static) -> mpsc::Receiver<T> {
    let (send, receive) = mpsc::channel();
    std::thread::spawn(move || send.send(what()));
    receive
}

pub fn names(folder: &Path) -> Vec<String> {
    let entries = fs::read_dir(folder).unwrap();
    let names = entries.map(|e| e.unwrap().file_name().to_string_lossy().into_owned());
    let mut names: Vec<_> = names.collect();
    names.sort();
    names
}

pub fn c(path: &Path) -> CString {
    use std::os::unix::ffi::OsStrExt;
    CString::new(path.as_os_str().as_bytes()).unwrap()
}

/// The number of an error, for comparing.
pub fn errno<T>(result: std::io::Result<T>) -> i32 {
    match result {
        Ok(_) => 0,
        Err(error) => error.raw_os_error().unwrap_or(-1),
    }
}

/// Waits until this is so.
pub fn soon(is_so: impl Fn() -> bool) {
    let begin = std::time::Instant::now();
    while !is_so() {
        assert!(begin.elapsed() < DEADLINE, "it never came");
        std::thread::yield_now();
    }
}
