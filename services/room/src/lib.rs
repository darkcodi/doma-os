//! `doma-room` runs an app in a room of its own: it sees its own part of the store, a home folder of its own, and what the owner has
//! allowed. See `docs/APP_ISOLATION_DESIGN.md`.
//!
//! Three processes make a room:
//!
//! 1. `doma-room run`, outside. It asks the permission service, and stays as long as the app runs. The files, the internet, the filter
//!    of the message bus and the programs from outside are its work, each in a module or crate of its own. [`run`]
//! 2. The first stage, a child of it. It makes a network and a view of the disk of its own, and then becomes bubblewrap. [`stage`]
//! 3. The first program inside of the room. It starts the app and every other program that is asked for later, and with it, the whole
//!    room ends. [`inside`]
//!
//! What a part adds to the room goes into [`Extras`], before the room is made.

pub mod bubble;
pub mod bus;
pub mod etc;
pub mod gate;
pub mod inside;
pub mod outside;
pub mod programs;
pub mod run;
pub mod seccomp;
pub mod sound;
pub mod stage;
pub mod store;
pub mod tun;
pub mod wayland;
pub mod x11;

use doma_permissions::{Everywhere, Gate, Source};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Where Doma's own things are in a room. Nothing of an app is ever there.
pub const INSIDE: &str = "/run/doma-room";

/// One run of an app, for all parts of a room.
pub struct Room {
    /// As in [`doma_permissions::App::app`].
    pub app: String,
    pub name: String,
    pub icon: String,
    pub source: Source,
    /// For the permission service, see [`doma_permissions::Started::run`].
    pub run: String,
    pub everywhere: Everywhere,
    pub gate: Arc<dyn Gate>,
    /// The owner's session bus. Nothing of it gets into the room but what [`bus`] lets through.
    pub bus: zbus::Connection,
    pub uid: u32,
    /// The home folder of the owner. Inside, the home folder of the app has the same path.
    pub home: PathBuf,
    /// The app's own home folder, `~/.local/share/doma/rooms/<id>/home`. It stays.
    pub own_home: PathBuf,
    /// The owner's `XDG_RUNTIME_DIR`. Inside, the app has one of its own at the same path.
    pub runtime: PathBuf,
    /// A folder outside of the room for this run, `$XDG_RUNTIME_DIR/doma/rooms/<id>`. It is gone afterwards.
    pub folder: PathBuf,
    /// What is in the app's own `XDG_RUNTIME_DIR`. A socket that is put here shows there.
    pub own_runtime: PathBuf,
    /// The app's program, with all links followed.
    pub program: PathBuf,
    /// Every path in the store that shows in the room. What the app brings along is in the first ones, see [`store::Closure`].
    pub closure: store::Closure,
}

impl Room {
    /// Where something of [`Room::own_runtime`] is for the app.
    pub fn in_runtime(&self, name: &str) -> PathBuf {
        self.runtime.join(name)
    }
}

/// How something from outside shows in the room.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum How {
    Read,
    Write,
    /// A device. It is left out if this computer doesn't have it.
    Device,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Bind {
    pub from: PathBuf,
    pub to: PathBuf,
    pub how: How,
}

/// What the parts add to the room before it is made.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Extras {
    /// In this order, after everything else. The same path twice: the last one shows.
    pub binds: Vec<Bind>,
    /// Links: where, and what they lead to.
    pub links: Vec<(PathBuf, PathBuf)>,
    /// On top of the short list of what gets in, and in place of what has the same name there.
    pub environment: BTreeMap<String, OsString>,
    /// Folders in the room that come first in `PATH`.
    pub path: Vec<PathBuf>,
    /// Paths in the store that have to be there, with everything that they need.
    pub store: Vec<PathBuf>,
}

impl Extras {
    pub fn read(&mut self, from: impl Into<PathBuf>, to: impl Into<PathBuf>) {
        self.bind(from, to, How::Read);
    }

    pub fn write(&mut self, from: impl Into<PathBuf>, to: impl Into<PathBuf>) {
        self.bind(from, to, How::Write);
    }

    pub fn device(&mut self, path: impl Into<PathBuf>) {
        let path = path.into();
        self.bind(path.clone(), path, How::Device);
    }

    fn bind(&mut self, from: impl Into<PathBuf>, to: impl Into<PathBuf>, how: How) {
        let (from, to) = (from.into(), to.into());
        self.binds.push(Bind { from, to, how });
    }

    pub fn set(&mut self, name: impl Into<String>, value: impl Into<OsString>) {
        self.environment.insert(name.into(), value.into());
    }

    /// One of Doma's programs, for use inside. What it needs of the store comes along. Returns its path in the room.
    pub fn program(&mut self, program: &Path) -> PathBuf {
        let name = program.file_name().unwrap_or_default();
        let inside = Path::new(INSIDE).join("programs").join(name);
        self.read(program, &inside);
        inside
    }
}
