//! Checks by the trusted launcher, never an alternative way to start an app.
//! See docs/PROOF_WORKFLOWS.md.
pub mod profile;
pub mod sign_in;

use doma_launch_proof::{Identity, registered};
use std::io;
use std::os::fd::BorrowedFd;

fn denied() -> io::Error {
    io::ErrorKind::PermissionDenied.into()
}

fn verified(peer: BorrowedFd<'_>) -> io::Result<Identity> {
    registered(peer)?.ok_or_else(denied)
}
