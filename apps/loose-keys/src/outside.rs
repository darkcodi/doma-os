//! What is outside of the window: the owner's files, Doma Keys and Protected files. All of it happens beside the window, one thing after
//! the other.

use crate::app::Msg;
use doma_bus::{ProfileProxy, SessionProxy};
use doma_loose_keys::look::{Where, check};
use doma_loose_keys::moving::{Failed, Move};
use doma_loose_keys::outside::{Guard, Nobody, Trouble, Vault};
use doma_loose_keys::{Key, Limits, List, Way, look, way};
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
    /// The ways that it can serve.
    pub ways: Vec<Way>,
    /// Protected files is there.
    pub protect: bool,
}

impl Can {
    pub fn moves(&self, key: &Key) -> bool {
        self.vault.is_ok() && self.ways.contains(&way::way_of(&key.path, &key.what))
    }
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
    vault: Mutex<Box<dyn Vault>>,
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
        Outside::with(
            home,
            state,
            Box::new(Nobody),
            Box::new(guard),
            Box::new(Profile),
        )
    }

    pub fn with(
        home: PathBuf,
        state: PathBuf,
        vault: Box<dyn Vault>,
        guard: Box<dyn Guard>,
        daily: Box<dyn Daily>,
    ) -> Outside {
        Outside(Arc::new(Inner {
            home,
            state,
            vault: Mutex::new(vault),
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
                let one = Move {
                    home: &own.home,
                    state: &own.state,
                    path: &key.path,
                    what: &key.what,
                };
                let went = one.run(&mut **own.vault.lock().unwrap());
                if let Err(error) = &went {
                    tracing::warn!("a key can't move: {error}");
                }
                let ends = matches!(went, Err(Failed::Vault(_)));
                done.push(went.map(|done| done.to).map_err(|error| error.to_string()));
                // Without Doma Keys, all others would fail in the same way.
                if ends {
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
        cx.spawn(async move {
            let opened = async {
                let bus = zbus::Connection::session().await?;
                SessionProxy::new(&bus)
                    .await?
                    .open("explorer", &[&address], "")
                    .await
            };
            match tokio::time::timeout(SOON, opened).await {
                Ok(Ok(_)) => {}
                Ok(Err(error)) => tracing::warn!("Explorer can't be opened: {error}"),
                Err(_) => {
                    tracing::warn!("Explorer can't be opened, because the session doesn't answer")
                }
            }
            Msg::Nothing
        });
    }

    /// Ends a look that is going on.
    pub fn stop(&self) {
        self.0.stop.store(true, Ordering::Relaxed);
    }
}

impl Inner {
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
        let mut vault = self.vault.lock().unwrap();
        let open = vault.is_open();
        let mut ways: Vec<Way> = Vec::new();
        for key in list.iter().flatten() {
            let way = way::way_of(&key.path, &key.what);
            if open.is_ok() && !ways.contains(&way) && vault.serves(way) {
                ways.push(way);
            }
        }
        let can = Can {
            vault: open,
            ways,
            protect,
        };
        Msg::Listed(list.map_err(|error| error.to_string()), can)
    }
}
