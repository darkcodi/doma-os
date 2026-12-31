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
mod from_linux;
mod guard;
mod guard_attacks;
mod install;
mod installer_disks;
mod kept;
mod keys;
mod keys_computers;
mod keys_trouble;
mod password;
mod pictures;
mod power;
mod power_cut;
mod printing;
mod protected;
mod radios;
mod real_update;
mod replace;
mod rooms;
mod root_reset;
mod sign_in;
mod starts;
mod story;
mod switch;
mod system;
mod tailscale;
mod third_party;
mod unlock;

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
    from_linux
    guard
    guard_attacks
    install
    installer_disks
    kept
    keys
    keys_computers
    keys_trouble
    password
    pictures
    power
    power_cut
    printing
    protected
    radios
    real_update
    replace
    rooms
    root_reset
    sign_in
    starts
    story
    switch
    system
    tailscale
    third_party
    unlock
};
