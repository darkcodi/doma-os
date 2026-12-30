//! **Doma Keys**, the window (`docs/DOMA_KEYS.md`). It never keeps a value: **Show**, **Copy** and **Edit…** ask the service for one.
//!
//! | File | What it is | Package |
//! | --- | --- | --- |
//! | `app.rs`, `view.rs`, `editor.rs`, `log.rs` | The main window, its tabs, the editor, the log and **Allowed now** | 2 |
//! | [`part`] | What every other window here has in common, and how it asks the service | 2 |
//! | [`unlock`] | The field for the password, and what to do when no password opens it | 2 |
//! | [`computers`], [`words`] | The other computers, and the 24 words | 7 |
//! | [`back`] | **Put everything back…** | 7 |
//! | [`import`], [`export`], [`generator`], [`leaks`] | What goes in and out, new passwords, and leaked ones | 9 |

pub mod back;
pub mod computers;
pub mod export;
pub mod generator;
pub mod import;
pub mod leaks;
pub mod part;
pub mod unlock;
pub mod words;
