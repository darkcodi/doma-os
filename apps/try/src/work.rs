//! What the window asks for. [`Here`] does it on this computer, and `fake.rs` only says so.

use crate::computer::{Computer, Places};
use crate::fetch::{Failed, News, fetch};
use crate::image::Image;
use crate::power::{Consent, Session};
use crate::remote;
use crate::start::NOTE;
use crate::stop::Stop;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;

/// Where starting is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    /// The other Linux asks for the password.
    Password,
    /// In percent.
    Preparing(u8),
    /// The person is being signed out.
    SigningOut,
    Loading,
    /// All programs are closing.
    Starting,
}

/// How starting ended, if this window is still there to see it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ended {
    /// The computer is Doma's in a moment.
    Started,
    /// Nobody typed a password, or somebody said stop. Everything is as it was.
    Stopped,
    Failed(String),
}

pub trait Work: Send + Sync {
    fn image(&self) -> &Image;
    fn look(&self) -> Computer;
    /// Why Doma didn't start the last time, if it tried since this computer was started.
    fn last_time(&self) -> Option<String>;
    fn fetch(&self, stop: &Stop, say: &mut dyn FnMut(News)) -> Result<PathBuf, Failed>;
    /// The last step. It ends everything on this computer.
    fn start(&self, yes: Consent, image: &Path, stop: &Stop, say: &mut dyn FnMut(Stage)) -> Ended;
    fn restart_into_settings(&self, yes: Consent) -> Result<(), String>;
    /// Shows a page in the browser.
    fn open(&self, address: &str) -> Result<(), String>;
}

/// This computer.
pub struct Here {
    pub image: Image,
    pub places: Places,
    pub session: Arc<dyn Session>,
}

impl Work for Here {
    fn image(&self) -> &Image {
        &self.image
    }

    fn look(&self) -> Computer {
        Computer::read(&self.places, &self.image)
    }

    fn last_time(&self) -> Option<String> {
        let note = std::fs::read_to_string(self.places.root.join(NOTE)).ok()?;
        Some(note.chars().take(500).collect())
    }

    fn fetch(&self, stop: &Stop, say: &mut dyn FnMut(News)) -> Result<PathBuf, Failed> {
        fetch(&self.image, &self.places, stop, say)
    }

    fn start(&self, yes: Consent, image: &Path, stop: &Stop, say: &mut dyn FnMut(Stage)) -> Ended {
        remote::start(&*self.session, yes, image, stop, say)
    }

    fn restart_into_settings(&self, yes: Consent) -> Result<(), String> {
        let done = self.session.restart_into_settings(&yes);
        done.map_err(|error| format!("{error}."))
    }

    fn open(&self, address: &str) -> Result<(), String> {
        let mut open = Command::new("xdg-open");
        open.arg(address).stdin(Stdio::null());
        match open.status() {
            Ok(status) if status.success() => Ok(()),
            _ => Err(format!("No browser opened. The page is {address}.")),
        }
    }
}
