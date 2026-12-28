//! | [`scene`], [`behind`], [`photos`] | The picture around the dialog, which covers all of it while nobody is there |The lock screen, in parts that can be tested without a compositor.
//!
//! | Module | What it does |
//! | --- | --- |
//! | [`card`] | The conversation about a password. The greeter has the same one |
//! | [`lock`] | The lock screen around it: when the session may open, and when not |
//! | [`app`] | Carries out what [`lock`] decides, and shows it |
//! | [`cover`], [`field`] | What it looks like. The greeter looks the same |
//! | [`scene`] | The picture that covers all of it while nobody is there |
//! | [`checker`] | Runs `doma-check-password`, the only program here that talks to PAM |
//! | [`change`] | Changes the password, for Control Panel, in steps that always leave one that works |
//! | [`saved`] | Whether the passwords that apps have saved follow to a new one |
//! | [`talk`] | The lines between that program and this one |
//! | [`known`] | What Doma keeps for the time before anybody has signed in: who can sign in |
//! | [`sleep`] | Hears from logind when the computer goes to sleep and wakes up |
//! | [`clock`], [`person`], [`layouts`], [`secret`] | Small things that the greeter and the welcome window use too |
//!
//! **What keeps the session covered is the compositor, not this program.** It shows the session again after one request, which
//! is sent in one place, once [`lock::Do::Open`] has come out of [`lock::Lock`]. Whatever else ends this program, a crash, a
//! signal or an update, sends no such request.

pub mod app;
pub mod behind;
pub mod card;
pub mod change;
pub mod checker;
pub mod clock;
pub mod cover;
pub mod face;
pub mod field;
pub mod known;
pub mod layouts;
pub mod lock;
pub mod person;
pub mod photos;
pub mod power;
pub mod saved;
pub mod scene;
pub mod secret;
pub mod sleep;
pub mod talk;
