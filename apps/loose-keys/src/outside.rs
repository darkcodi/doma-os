//! What is outside of the window: the owner's files, Doma Keys and Protected files. All of it happens beside the window, one thing after
//! the other.

use crate::app::Msg;
use doma_bus::{ProfileProxy, SessionProxy};
use doma_key_programs::moving::{self, Places, Which};
use doma_keys::window::{APP as KEYS, Page, Place};
use doma_loose_keys::look::{Where, check};
use doma_loose_keys::moving::{Failed, Move};
use doma_loose_keys::outside::{Guard, Trouble, Vault as _};
use doma_loose_keys::vault::{DomaKeys, tell_what_left};
use doma_loose_keys::way::{self, Mover};
use doma_loose_keys::{Key, Limits, List, Way, look};
use doma_profile::{Change, Computers, Setup};
use doma_protected_windows::Protection as _;
use doma_toolkit::Cx;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// How long the session may take to open Explorer.
const SOON: Duration = Duration::from_secs(5);

/// What can be done with the keys right now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Can {
    /// Doma Keys is there and open, or why not.
    pub vault: Result<(), Trouble>,
    /// `gh` finds Doma Keys. It doesn't if `security.doma-keys` is off, and then its token stays.
    pub gh: bool,
    /// Protected files is there.
    pub protect: bool,
}

impl Can {
    pub fn moves(&self, key: &Key) -> bool {
        let way = way::way_of(&key.path, &key.what);
        self.vault.is_ok() && way.moves() && (way != Way::GitHub || self.gh)
    }
}

/// What came of a key that was to move.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Went {
    /// The names of its entries in Doma Keys.
    Moved(Vec<String>),
    /// It is in Doma Keys and in its file, until the owner has typed the 24 words.
    WaitsForWords,
    /// The window of Doma Keys goes on with it.
    Window,
}

/// Whether Doma looks once a day. It is a line in the profile.
pub trait Daily: Send {
    /// None if nobody can say.
    fn is_on(&mut self) -> Option<bool>;
    fn set(&mut self, on: bool) -> Result<(), String>;
}

const KEY: &str = "security.keys-in-files";

/// The owner's profile, by its service.
struct Profile;

impl Profile {
    fn ask<T>(work: impl Future<Output = Result<T, doma_bus::Error>>) -> Result<T, String> {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build();
        let work = async { tokio::time::timeout(SOON, work).await };
        match runtime.map_err(|error| error.to_string())?.block_on(work) {
            Ok(done) => done.map_err(|error| error.to_string()),
            Err(_) => Err("Doma doesn't answer. Try again in a moment.".into()),
        }
    }
}

impl Daily for Profile {
    fn is_on(&mut self) -> Option<bool> {
        let setup = Profile::ask(async {
            let bus = zbus::Connection::session().await?;
            Ok(ProfileProxy::new(&bus).await?.setup().await?)
        });
        let setup: Setup = serde_json::from_str(&setup.ok()?).ok()?;
        Some(setup.security.keys_in_files)
    }

    fn set(&mut self, on: bool) -> Result<(), String> {
        let change = Change::Set {
            key: KEY.into(),
            value: on.into(),
            computers: Computers::All,
        };
        let changes = serde_json::to_string(&[change]).map_err(|error| error.to_string())?;
        Profile::ask(async {
            let bus = zbus::Connection::session().await?;
            ProfileProxy::new(&bus).await?.apply(&changes).await?;
            Ok(())
        })
    }
}

/// Protected files, by the guard. Control Panel has the window that asks who may open a file.
struct Protected {
    home: PathBuf,
}

impl Guard for Protected {
    fn guarded(&mut self) -> Option<Vec<PathBuf>> {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build();
        runtime
            .ok()?
            .block_on(doma_guard::files::closed(&self.home))
    }

    fn protect(&mut self, file: PathBuf, programs: &[&str]) -> Result<(), String> {
        let odd = || "Its name has letters that Doma can't read.".to_owned();
        let file = file.strip_prefix(&self.home).ok().and_then(Path::to_str);
        let file = format!("~/{}", file.ok_or_else(odd)?);
        let address = doma_protected_windows::address_of_new(&file, programs);
        Profile::ask(async {
            let bus = zbus::Connection::session().await?;
            let session = SessionProxy::new(&bus).await?;
            session.open("settings", &[&address], "").await?;
            Ok(())
        })
    }
}

/// Says [`Msg::Changed`] whenever something else is protected, for as long as the window is there.
pub fn follow(cx: &mut Cx<Msg>) {
    cx.listen(|sender| async move {
        let guard = doma_protected_windows::Guard::default();
        let tell = Arc::new(move || sender.send(Msg::Changed));
        guard.watch(tell).await;
    });
}

struct Inner {
    home: PathBuf,
    state: PathBuf,
    places: Places,
    vault: DomaKeys,
    guard: Mutex<Box<dyn Guard>>,
    daily: Mutex<Box<dyn Daily>>,
    stop: AtomicBool,
}

/// This computer, or another home folder for tests.
#[derive(Clone)]
pub struct Outside(Arc<Inner>);

impl Outside {
    pub fn here() -> Outside {
        let get = |name: &str| {
            std::env::var_os(name)
                .map(PathBuf::from)
                .filter(|path| path.is_absolute())
        };
        let home = get("HOME").unwrap_or_else(|| "/".into());
        let state = get("DOMA_STATE")
            .or_else(|| Some(get("XDG_STATE_HOME")?.join("doma")))
            .unwrap_or_else(|| home.join(".local/state/doma"));
        let guard = Protected { home: home.clone() };
        let places = Places::of_the_owner().filter(|places| places.home == home);
        Outside::with(
            places.unwrap_or_else(|| Places::below(&home)),
            state,
            DomaKeys::default(),
            Box::new(guard),
            Box::new(Profile),
        )
    }

    pub fn with(
        places: Places,
        state: PathBuf,
        vault: DomaKeys,
        guard: Box<dyn Guard>,
        daily: Box<dyn Daily>,
    ) -> Outside {
        Outside(Arc::new(Inner {
            home: places.home.clone(),
            places,
            state,
            vault,
            guard: Mutex::new(guard),
            daily: Mutex::new(daily),
            stop: AtomicBool::new(false),
        }))
    }

    /// Reads the list and looks whether it is still true. The first time ever, and if somebody wants it, it goes through all files, and
    /// that takes a while. Ends in [`Msg::Listed`].
    pub fn list(&self, everything: bool, cx: &mut Cx<Msg>) {
        let own = self.0.clone();
        cx.work_with(move |sender| {
            let everything = everything || List::read(&own.state).looked.is_none();
            if everything {
                sender.send(Msg::Looking);
            }
            sender.send(own.list(everything));
        });
    }

    /// Ends in [`Msg::Moved`].
    pub fn move_in(&self, keys: Vec<Key>, cx: &mut Cx<Msg>) {
        let own = self.0.clone();
        cx.work_with(move |sender| {
            let mut done = Vec::new();
            for key in keys {
                let went = own.move_one(&key);
                if let Err(error) = &went {
                    tracing::warn!("a key can't move: {error}");
                }
                done.push(went);
                // Without Doma Keys, all others would fail in the same way.
                if own.vault.clone().is_open().is_err() {
                    break;
                }
            }
            sender.send(Msg::Moved(done));
            sender.send(own.list(false));
        });
    }

    /// Ends in [`Msg::Listed`].
    pub fn be_fine_with(&self, keys: Vec<Key>, cx: &mut Cx<Msg>) {
        let own = self.0.clone();
        cx.work(move || {
            let changed = List::change(&own.state, |list| {
                keys.iter()
                    .for_each(|key| list.be_fine_with(&key.path, &key.what))
            });
            if let Err(error) = changed {
                tracing::warn!("the list of keys can't be changed: {error}");
            }
            own.list(false)
        });
    }

    /// Ends in [`Msg::Protecting`].
    pub fn protect(&self, key: Key, cx: &mut Cx<Msg>) {
        let own = self.0.clone();
        cx.work(move || {
            let programs = way::programs(&key.path, &key.what);
            let mut guard = own.guard.lock().unwrap();
            Msg::Protecting(guard.protect(own.home.join(&key.path), programs))
        });
    }

    /// Whether Doma looks once a day, after setting it if somebody wants that. Ends in [`Msg::Daily`].
    pub fn daily(&self, set: Option<bool>, cx: &mut Cx<Msg>) {
        let own = self.0.clone();
        cx.work(move || {
            let mut daily = own.daily.lock().unwrap();
            let set = set.map_or(Ok(()), |on| daily.set(on));
            Msg::Daily(daily.is_on(), set)
        });
    }

    /// Shows a file in Explorer.
    pub fn show(&self, path: &str, cx: &mut Cx<Msg>) {
        let address = format!("doma:explorer/show/{}", self.0.home.join(path).display());
        open("explorer", vec![address], cx);
    }

    /// Opens the window of Doma Keys: at the 24 words, or at the keys of SSH.
    pub fn keys(&self, page: Page, cx: &mut Cx<Msg>) {
        open(KEYS, Place::page(page).arguments(), cx);
    }

    /// Ends a look that is going on.
    pub fn stop(&self) {
        self.0.stop.store(true, Ordering::Relaxed);
    }
}

/// Has the session open an app, which is where the owner sees it.
fn open(app: &'static str, words: Vec<String>, cx: &mut Cx<Msg>) {
    cx.spawn(async move {
        let opened = async {
            let bus = zbus::Connection::session().await?;
            let words: Vec<&str> = words.iter().map(String::as_str).collect();
            SessionProxy::new(&bus).await?.open(app, &words, "").await
        };
        match tokio::time::timeout(SOON, opened).await {
            Ok(Ok(_)) => {}
            Ok(Err(error)) => tracing::warn!("\"{app}\" can't be opened: {error}"),
            Err(_) => {
                tracing::warn!("\"{app}\" can't be opened, because the session doesn't answer")
            }
        }
        Msg::Nothing
    });
}

impl Inner {
    fn move_one(&self, key: &Key) -> Result<Went, String> {
        let way = way::way_of(&key.path, &key.what);
        let went = |to: Vec<String>, waits_for_words| match waits_for_words {
            true => Went::WaitsForWords,
            false => Went::Moved(to),
        };
        match way.mover(&key.path) {
            Some(Mover::Window) => Ok(Went::Window),
            Some(Mover::Programs) => {
                let moved = self
                    .by_the_programs(way, key)
                    .map_err(|why| why.to_string())?;
                if !moved.waits_for_words {
                    let to = moved.entries.join(", ");
                    let noted = List::change(&self.state, |list| {
                        list.note_move(&key.path, &key.what, &to)
                    });
                    if let Err(error) = noted {
                        tracing::warn!("the list of keys can't be changed: {error}");
                    }
                }
                Ok(went(moved.entries, moved.waits_for_words))
            }
            _ => {
                let one = Move {
                    home: &self.home,
                    state: &self.state,
                    path: &key.path,
                    what: &key.what,
                };
                let done = one.run(&mut self.vault.clone());
                let done = done.map_err(|why: Failed| why.to_string())?;
                Ok(went(done.to, done.waits_for_words))
            }
        }
    }

    /// The tokens of Cargo and `gh`, and a `.env`, in the same way as `doma keys move`.
    fn by_the_programs(&self, way: Way, key: &Key) -> Result<moving::Moved, moving::Failed> {
        let plan = match way {
            Way::Cargo => moving::cargo(&self.places)?,
            Way::GitHub => moving::gh(&self.places)?,
            _ => moving::env(&self.places, &self.home.join(&key.path), Which::Keys)?,
        };
        if plan.is_empty() {
            let why = plan.notes().next();
            let why = why.unwrap_or("There is no key in the file any more.");
            return Err(moving::Failed::Odd(why.into()));
        }
        plan.run(&mut self.vault.connect()?, false)
    }

    fn list(&self, everything: bool) -> Msg {
        let known = self.guard.lock().unwrap().guarded();
        let protect = known.is_some();
        let guarded = known.unwrap_or_default();
        let places = Where {
            home: &self.home,
            state: &self.state,
            guarded: &guarded,
        };
        let list = match everything {
            true => look(&places, &Limits::default(), &self.stop),
            false => check(&places),
        };
        // The owner sees them now, so no balloon has to speak of them.
        let list = list.and_then(|list| {
            let keys: Vec<Key> = list.open().cloned().collect();
            List::change(&self.state, |list| list.tell(&keys))?;
            Ok(keys)
        });
        if let Ok(mut keys) = self.vault.connect() {
            // What is protected stays shut, so only a file that is gone counts here.
            tell_what_left(&mut keys, &self.home, |_| false);
        }
        let can = Can {
            vault: self.vault.clone().is_open(),
            gh: self.places.socket.exists(),
            protect,
        };
        Msg::Listed(list.map_err(|error| error.to_string()), can)
    }
}
