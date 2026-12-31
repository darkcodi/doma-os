//! Nothing starts by itself (docs/SECURITY.md): after a restart, only what the system declares or the owner has allowed starts from the
//! home folder. Everything else is put away, never deleted, and a balloon says so.
//!
//! | File | What |
//! | --- | --- |
//! | `places.rs` | Every place from which something starts, and which ones are left out |
//! | `settings.rs` | Single settings in files of Git, Cargo and agents: finding, taking out, putting back |
//! | `look.rs` | What is there right now |
//! | `acts.rs` | What happens to the files |
//! | `hand.rs` | The process with the rights of the owner that does all of that. Root opens nothing in a home folder |
//! | `kept.rs` | The list of what may start, which only root can change |
//! | `keeper.rs` | Decides what goes and what comes back |
//! | `shells.rs` | For the guard: whether a shell has read something that nobody has allowed |
//! | `words.rs` | What the balloon and Control Panel say |
//! | `service.rs` | `os.doma.Starts1` on the system bus, and who may ask what |
//! | `system.rs` | Whose computer this is |

pub mod acts;
pub mod hand;
pub mod keeper;
pub mod kept;
pub mod look;
pub mod places;
pub mod service;
pub mod settings;
pub mod shells;
pub mod system;
pub mod words;
