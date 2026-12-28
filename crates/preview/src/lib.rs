//! Talking to a QEMU that somebody else has started. Only the tests in virtual machines do (`crates/machines` and
//! `crates/small-vm`).

mod control;

pub mod qemu {
    pub use crate::control::{Control, Trouble, ready};
}
