//! Read, check, merge and edit profiles. No D-Bus, no Git, no Nix: only files and rules.

mod change;
mod edit;
mod files;
mod folders;
mod keys;
mod kinds;
mod load;
mod merge;
mod model;
mod origin;
mod pointing;
mod problem;
mod restart;
mod schemes;
mod sounds;
mod words;

pub use change::*;
pub use edit::*;
pub use files::*;
pub use folders::*;
pub use keys::*;
pub use kinds::*;
pub use load::*;
pub use merge::*;
pub use model::{
    Account, Appearance, Away, AwayOnBattery, Cache, Changes, Disk, Display, FileRule, Fit, Git,
    Hardware, Keep, Kernel, Minutes, Network, NightLight, Nix, Percent, Portrait, Power,
    PowerAction, PowerOnBattery, PowerScheme, SCHEMA, Scene, SchemeValues, ScreenSaver, Setup,
    Shortcut, Software, Speed, Startup, Storage as Retention, System, Wallpaper, Wifi,
};
pub use origin::*;
pub use pointing::*;
pub use problem::*;
pub use restart::*;
pub use schemes::*;
pub use sounds::*;
pub use words::*;
