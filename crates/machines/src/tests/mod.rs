//! The tests, one file each. The machines of `kept.rs` are in `nix/tests/kept.nix`, which names it with `test = "kept"`. A new
//! one also needs its two lines below.
//!
//! ```text
//! use doma_machines::*;
//!
//! pub fn test() {
//!     machine().start();
//!     started();
//!
//!     subtest("A kept folder is there after a restart");
//!     fill("/home/amber/Sample", "Sample");
//!     let sample = look_at("/home/amber/Sample");
//!     keep("~/Sample");
//!     restart();
//!     same(&sample, look("/home/amber/Sample").as_ref(), "after a restart");
//! }
//! ```

mod apps;
mod bad_update;
mod boot_fallback;
mod boot_hang;
mod boot_menu;
mod commits;
mod drivers;
mod events;
mod firefox;
mod first;
mod from_linux;
mod going_back;
mod install;
mod installer_disks;
mod kept;
mod nobody_there;
mod password;
mod pictures;
mod power;
mod power_button;
mod power_cut;
mod printing;
mod radios;
mod real_update;
mod replace;
mod rooms;
mod root_reset;
mod session;
mod sign_in;
mod start;
mod stock;
mod story;
mod switch;
mod system;
mod tailscale;
mod third_party;
mod unlock;
mod updates;

macro_rules! tests {
    ($($name:ident)*) => {
        &[$((stringify!($name), $name::test)),*]
    };
}

/// By name. In Nix, they have a hyphen for each underscore.
pub const ALL: &[(&str, fn())] = tests! {
    apps
    bad_update
    boot_fallback
    boot_hang
    boot_menu
    commits
    drivers
    events
    firefox
    first
    from_linux
    going_back
    install
    installer_disks
    kept
    nobody_there
    password
    pictures
    power
    power_button
    power_cut
    printing
    radios
    real_update
    replace
    rooms
    root_reset
    session
    sign_in
    start
    stock
    story
    switch
    system
    tailscale
    third_party
    unlock
    updates
};
