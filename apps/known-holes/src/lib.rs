//! **Known holes**: which packages in the owner's projects are on the public list, what is wrong with each, and what to do about it.
//! The balloon of the daily look opens it.
//!
//! | File | What it does |
//! | --- | --- |
//! | [`app`], [`view`] | What the window knows and does, and how it looks |
//! | [`outside`] | The list and the projects (`services/lookout`), the profile and the browser |

pub mod app;
pub mod outside;
pub mod view;
