#![cfg_attr(target_os = "uefi", no_main, no_std)]
#[cfg(target_os = "uefi")]
extern crate alloc;
#[cfg(target_os = "uefi")]
mod firmware;

#[cfg(not(target_os = "uefi"))]
fn main() {
    eprintln!("Only the firmware of a computer starts this.");
    std::process::exit(2);
}
