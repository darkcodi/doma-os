//! Boot another desktop in a virtual machine, next to your own (docs/ARCHITECTURE.md, "Trying another desktop").
//!
//! ```text
//! let rules = …                                    // [files] of the owner's profile, as it is now
//! let yours = Yours::look(&home, &rules, &own)?;   // name what is gone, before anything starts
//! let system = System::of(&programs, &built)?;     // the system Nix built, and all it needs
//! let preview = Preview::start(&places, &programs, request, |news| …)?;
//! preview.kept().made_or_changed()?;               // at any time, also after a crash
//! preview.kept().take(&home, &["~/notes.txt"])?;   // never replaces a file
//! let ended = preview.close();                     // the machine is gone
//! kept.discard()?;                                 // and now the copy is, too
//! ```
//!
//! **What the other desktop can read of yours** is decided in one place, [`Yours`]: a copy of the files you included
//! without encryption. It is a folder of its own, and the machine is given that folder and never your home folder. So
//! nothing inside can ask for anything else. Of the Nix store it gets the paths its system consists of, and no others.
//!
//! **What was made inside survives.** The home folder of the other desktop is on this disk, in the folder that [`Kept`]
//! stands for. It stays there until somebody calls [`Kept::discard`], whatever happens to the machine, to this program
//! or to the computer. [`leftovers`] finds the ones that nobody has decided about.
//!
//! **What the system inside has to bring.** The machine starts `kernel` and `initrd` of the system directly and passes
//! its `kernel-params`, so there is no boot menu and no disk. The system mounts, all with virtiofs:
//!
//! | Tag | Where | What |
//! | --- | --- | --- |
//! | [`STORE_TAG`] | `/nix/store`, read-only, in the initrd | The store paths of this system. They belong to root there |
//! | [`HOME_TAG`] | The home folder of the account, which has the number 1000 and the group 100 | The author's setup and files, and `Your files` with the copy |
//!
//! Everything else, `/` included, is in its memory.
//!
//! **The clipboard** needs somebody at both ends, and QEMU passes on texts between them:
//!
//! - Inside, an agent for the port `com.redhat.spice.0`, which speaks SPICE's agent protocol. It has to announce that it
//!   gives content on demand and numbers what it copies (`CLIPBOARD_BY_DEMAND` and `CLIPBOARD_GRAB_SERIAL`). Without the
//!   numbers, QEMU never tells the window. The port hangs up whenever a window registers, and has to be opened again.
//! - Outside, the window, with `org.qemu.Display1.Clipboard`. Each time QEMU calls its `Register`, it has to announce
//!   again what the owner has copied.
//!
//! `tests/guest.rs` and `tests/guest/init.sh` do both.
//!
//! When somebody closes the preview, the machine presses its power button, once a second until the system has turned
//! itself off.

mod console;
mod control;
mod error;
mod folder;
mod home;
mod kept;
mod machine;
mod process;
mod profile;
mod programs;
mod run;
mod system;
mod usb;
mod yours;

pub use error::{Error, Result};
pub use home::{YOUR_FILES, author_files};
pub use kept::{Kept, Made, Places, Taken, leftovers};
pub use machine::{Display, Graphics, HOME_TAG, STORE_TAG};
pub use programs::Programs;
pub use run::{End, Ended, Facts, News, Options, Preview, Request};
pub use system::System;
pub use usb::{UsbDevice, UsbKind};
pub use yours::{Gone, Yours};

/// Talking to a QEMU that somebody else has started. The tests in virtual machines do (`crates/machines`).
pub mod qemu {
    pub use crate::control::{Control, Trouble};
    pub use crate::process::ready;
}
