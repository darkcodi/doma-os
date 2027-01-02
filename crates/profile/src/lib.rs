//! Read, check, merge and edit profiles. No D-Bus, no Git, no Nix: only files and rules.

mod change;
mod edit;
mod files;
mod folders;
mod hosts;
mod keys;
mod kinds;
mod load;
mod merge;
mod model;
mod needs_system;
mod origin;
mod photo;
mod pointing;
mod preferences;
mod printers;
mod problem;
mod restart;
mod sounds;
mod words;

pub use change::*;
pub use edit::*;
pub use files::*;
pub use folders::*;
pub use hosts::*;
pub use keys::*;
pub use kinds::*;
pub use load::*;
pub use merge::*;
pub use model::{
    Account, Appearance, Away, AwayOnBattery, Cache, Changes, Disk, Display, FileApp, FileRule,
    Fit, Git, Hardware, Keep, Kernel, Keys, Minutes, Network, NightLight, Nix, Packages, Percent,
    Portrait, Power, PowerAction, PowerMode, PowerOnBattery, Projection, SCHEMA, Scene,
    ScreenSaver, Security, Setup, Shortcut, Software, Startup, Storage as Retention, System,
    Taskbar, TrayPlace, Wallpaper, Wifi,
};
pub use needs_system::*;
pub use origin::*;
pub use photo::*;
pub use pointing::*;
pub use preferences::*;
pub use printers::*;
pub use problem::*;
pub use restart::*;
pub use sounds::*;
pub use words::*;
