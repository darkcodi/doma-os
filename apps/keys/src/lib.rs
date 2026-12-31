//! **Doma Keys**, the window (`docs/DOMA_KEYS.md`). It never keeps a value: **Show**, **Copy** and **Edit…** ask the service for one, and it
//! is gone after a minute.
//!
//! | File | What it is | Package |
//! | --- | --- | --- |
//! | [`app`] | What the main window knows and does | 2 |
//! | [`view`], [`page`], [`log`] | How it looks: the frame with the lists, the tabs of an entry, and the log with **Allowed now** | 2 |
//! | [`rows`], [`look_at`], [`values`], [`when`] | What the lists show and in which order, **To look at**, what is shown and copied for a minute, and times in words | 2 |
//! | [`editor`] | Makes an entry or changes one | 2 |
//! | [`outside`] | The guard, the browser and other apps | 2 |
//! | [`part`] | What every other window here has in common, and how it asks the service | 2 |
//! | [`unlock`] | The field for the password, and what to do when no password opens it | 2 |
//! | [`move_in`], [`options`] | **Move in SSH keys…** and **Options…** | 2 |
//! | [`computers`], [`words`] | The other computers, and the 24 words | 7 |
//! | [`host`], [`profile`] | The Git host and the profile, as far as these two need them | 7 |
//! | [`back`] | **Put everything back…** | 7 |
//! | [`one_password`] | **1Password…**: signing in, the first time, and how things are | 10 |
//! | [`import`], [`export`], [`generator`], [`leaks`] | What goes in and out, new passwords, and leaked ones | 9 |

pub mod app;
pub mod back;
pub mod computers;
pub mod editor;
pub mod export;
pub mod generator;
pub mod host;
pub mod import;
pub mod leaks;
pub mod log;
pub mod look_at;
pub mod move_in;
pub mod one_password;
pub mod options;
pub mod outside;
pub mod page;
pub mod part;
pub mod profile;
pub mod rows;
pub mod unlock;
pub mod values;
pub mod view;
pub mod when;
pub mod words;
