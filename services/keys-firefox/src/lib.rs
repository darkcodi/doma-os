//! Between Firefox and the service with the keys. `doma-keys-firefox` is started by Firefox and only carries messages. What they
//! mean is decided by the service, with the rules in here.
//!
//! | File | What it has |
//! | --- | --- |
//! | `fields.rs` | What the fields of a page are for |
//! | `sites.rs` | Which entries belong to a page |
//! | `passkeys.rs` | Making passkeys and signing with them |
//! | `frames.rs` | Messages as Firefox frames them |

pub mod fields;
pub mod frames;
pub mod passkeys;
pub mod sites;
