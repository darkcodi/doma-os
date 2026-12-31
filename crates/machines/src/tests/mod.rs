//! The tests, one file each. The machines of `retry.rs` are in `nix/tests/retry.nix`, which names it with `test = "retry"`. A new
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
mod boot_menu;
mod commits;
mod drivers;
mod events;
mod firefox;
mod first;
mod from_linux;
mod going_back;
mod guard;
mod install;
mod installer_disks;
mod kept;
mod keys;
mod keys_computers;
mod nobody_there;
mod password;
mod pictures;
mod power;
mod power_button;
mod power_cut;
mod printing;
mod protected;
mod radios;
mod real_update;
mod replace;
mod retry;
mod rooms;
mod root_reset;
mod session;
mod sign_in;
mod start;
mod starts;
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
    boot_menu
    commits
    drivers
    events
    firefox
    first
    from_linux
    going_back
    guard
    install
    installer_disks
    kept
    keys
    keys_computers
    nobody_there
    password
    pictures
    power
    power_button
    power_cut
    printing
    protected
    radios
    real_update
    replace
    retry
    rooms
    root_reset
    session
    sign_in
    start
    starts
    stock
    story
    switch
    system
    tailscale
    third_party
    unlock
    updates
};
