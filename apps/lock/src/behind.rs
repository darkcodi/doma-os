//! What is behind the dialog, or in front of it while nobody is there. Made for each display on a thread of its own.
//!
//! **Nothing waits for a picture.** Until one is there, or if it can't be made, its display shows plain blue with the time, and the
//! dialog and the lock are there all the same. A picture that is late replaces the one before it when it comes.
//!
//! If a picture even brings this program down, it is started again without one, see [`Tries`].

use crate::app::Msg;
use crate::clock::Clock;
use crate::photos::Photos;
use crate::scene::{self, Moment};
use doma_profile::Scene;
use doma_toolkit::{Picture, Rect, Sender};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

/// What a display should show.
#[derive(Debug, Clone, PartialEq)]
pub struct Order {
    pub width: u32,
    pub height: u32,
    pub what: What,
}

#[derive(Debug, Clone, PartialEq)]
pub enum What {
    Drawn {
        shows: Scene,
        clock: Clock,
        /// Somebody is in front of the dialog and has typed so many letters, as far as [`letters`] counts them.
        letters: Option<usize>,
    },
    Photo {
        photos: Arc<Photos>,
        number: usize,
    },
}

/// Letters that make a difference in the windows of your houses.
pub fn letters(typed: usize) -> usize {
    typed.min(scene::YOUR_WINDOWS / 2)
}

impl Order {
    /// The same without anybody there.
    fn dark(&self) -> Order {
        let mut dark = self.clone();
        if let What::Drawn { letters, .. } = &mut dark.what {
            *letters = None;
        }
        dark
    }
}

/// A picture as large as the display, and the light in your houses, which lies over a part of it.
#[derive(Debug, Clone, PartialEq)]
pub struct Shown {
    pub picture: Arc<Picture>,
    pub lights: Option<(Rect, Arc<Picture>)>,
}

/// What comes back from the thread.
pub struct Made {
    window: String,
    order: Order,
    shown: Option<Shown>,
    /// Which photo it is. Not the one that was asked for if that can't be shown.
    pub photo: Option<usize>,
}

#[derive(Default)]
struct Display {
    /// What is being made. Only one thing at a time: letters come faster than pictures.
    making: Option<Order>,
    /// What was made last, also if it didn't work. It isn't tried again.
    made: Option<Order>,
    shown: Option<Shown>,
}

/// The pictures of all displays, by the key of their window.
pub struct Behind {
    sender: Sender<Msg>,
    displays: RefCell<BTreeMap<String, Display>>,
    tries: Tries,
}

impl Behind {
    pub fn new(sender: Sender<Msg>, tries: Tries) -> Behind {
        Behind {
            sender,
            displays: RefCell::default(),
            tries,
        }
    }

    /// What there is for this window now. If it isn't what is wanted, that is made, and [`Msg::Painted`] says when it is there.
    pub fn get(&self, window: &str, order: &Order) -> Option<Shown> {
        if !self.tries.may() {
            return None;
        }
        let mut displays = self.displays.borrow_mut();
        let display = displays.entry(window.to_owned()).or_default();
        if display.making.is_none() && display.made.as_ref() != Some(order) {
            let dark = order.dark();
            let is_same = display
                .made
                .as_ref()
                .is_some_and(|made| made.dark() == dark);
            let known = display.shown.as_ref().filter(|_| is_same);
            if dark == *order && known.is_some() {
                // Your houses are dark in it already.
                if let Some(shown) = &mut display.shown {
                    shown.lights = None;
                }
                display.made = Some(order.clone());
            } else {
                let known = known.map(|shown| shown.picture.clone());
                self.make(window, order, known);
                display.making = Some(order.clone());
            }
        }
        // While the size of a display changes, the old picture doesn't fit.
        let fits = |shown: &&Shown| {
            (shown.picture.width, shown.picture.height) == (order.width, order.height)
        };
        display.shown.as_ref().filter(fits).cloned()
    }

    fn make(&self, window: &str, order: &Order, known: Option<Arc<Picture>>) {
        let (window, order) = (window.to_owned(), order.clone());
        let (sender, tries) = (self.sender.clone(), self.tries.clone());
        let thread = std::thread::Builder::new().name("picture".into());
        let started = thread.spawn(move || {
            tries.begin();
            let made = make(window, order, known);
            tries.worked();
            sender.send(Msg::Painted(made));
        });
        if let Err(e) = started {
            tracing::warn!("The lock screen has no picture: {e}");
        }
    }

    pub fn painted(&self, made: Made) {
        if let Some(display) = self.displays.borrow_mut().get_mut(&made.window) {
            display.making = None;
            display.made = Some(made.order);
            display.shown = made.shown;
        }
    }
}

fn make(window: String, order: Order, known: Option<Arc<Picture>>) -> Made {
    let (width, height) = (order.width, order.height);
    let mut photo = None;
    let shown = match &order.what {
        What::Drawn {
            shows,
            clock,
            letters,
        } => {
            let dark = Moment::at(clock);
            let picture =
                known.or_else(|| scene::paint(*shows, width, height, &dark).map(Arc::new));
            let lights = letters.and_then(|letters| {
                let part = scene::yours(*shows, width, height, &dark)?;
                let lit = dark.with_letters(letters);
                let picture = scene::paint_part(*shows, width, height, &lit, part)?;
                Some((part, Arc::new(picture)))
            });
            picture.map(|picture| Shown { picture, lights })
        }
        What::Photo { photos, number } => {
            photos
                .show(*number, width, height)
                .map(|(number, picture)| {
                    photo = Some(number);
                    Shown {
                        picture: Arc::new(picture),
                        lights: None,
                    }
                })
        }
    };
    Made {
        window,
        order,
        shown,
        photo,
    }
}

/// Remembers in a file that a picture is being made. If this program dies of it, whoever comes next finds that file. **After two of
/// them, the lock screen has no picture until it is unlocked:** a mistake in a drawing must not lock anybody out.
#[derive(Debug, Clone, Default)]
pub struct Tries {
    file: Option<PathBuf>,
    given_up: bool,
    /// Pictures that are being made now.
    running: Arc<Mutex<usize>>,
}

impl Tries {
    /// In a folder that is empty after the next start of the computer. Without a folder, every picture is tried.
    pub fn new(folder: Option<PathBuf>) -> Tries {
        let file = folder.map(|folder| folder.join("doma-lock-is-drawing"));
        let died = file.as_ref().and_then(|file| std::fs::metadata(file).ok());
        // One can also have been killed while it was drawing.
        let given_up = died.is_some_and(|file| file.len() >= 2);
        if given_up {
            tracing::error!(
                "Pictures of the lock screen have ended it twice. It goes on without one."
            );
        }
        if let Some(file) = file.as_ref().filter(|_| given_up) {
            let _ = std::fs::remove_file(file);
        }
        Tries {
            file,
            given_up,
            running: Arc::default(),
        }
    }

    fn may(&self) -> bool {
        !self.given_up
    }

    fn begin(&self) {
        use std::io::Write;
        let Some(file) = &self.file else { return };
        let mut running = self.running.lock().unwrap_or_else(PoisonError::into_inner);
        *running += 1;
        // Several displays are one try.
        if *running > 1 {
            return;
        }
        let open = std::fs::File::options()
            .create(true)
            .append(true)
            .open(file);
        if let Err(e) = open.and_then(|mut file| file.write_all(b"x")) {
            tracing::debug!("Nobody remembers this picture: {e}");
        }
    }

    /// Somebody has come back, or was quick to unlock. What was being made has done nothing wrong.
    pub fn was_asked_to_end(&self) {
        let Some(file) = &self.file else { return };
        let running = self.running.lock().unwrap_or_else(PoisonError::into_inner);
        if *running == 0 {
            return;
        }
        let died = std::fs::metadata(file).map_or(0, |file| file.len());
        let done = match died {
            0 | 1 => std::fs::remove_file(file),
            died => std::fs::File::options()
                .write(true)
                .open(file)
                .and_then(|file| file.set_len(died - 1)),
        };
        if let Err(e) = done {
            tracing::debug!("The next lock screen may do without a picture: {e}");
        }
    }

    fn worked(&self) {
        let Some(file) = &self.file else { return };
        let mut running = self.running.lock().unwrap_or_else(PoisonError::into_inner);
        *running = running.saturating_sub(1);
        if *running == 0 {
            let _ = std::fs::remove_file(file);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_that_kills_twice_isnt_tried_again() {
        let folder = tempfile::tempdir().unwrap();
        let start = || Tries::new(Some(folder.path().into()));
        let first = start();
        first.begin();
        first.worked();
        assert!(start().may());
        // Twice in a row, nothing comes after the beginning.
        let two_displays = start();
        two_displays.begin();
        two_displays.begin();
        assert!(start().may(), "once can be an accident");
        start().begin();
        assert!(!start().may());
        assert!(start().may(), "the next time it gets another chance");
    }

    /// Every one of them ends while its picture is being made.
    #[test]
    fn somebody_who_always_comes_back_at_once_goes_on_having_pictures() {
        let folder = tempfile::tempdir().unwrap();
        let start = || Tries::new(Some(folder.path().into()));
        for _ in 0..3 {
            let quick = start();
            assert!(quick.may());
            quick.begin();
            quick.was_asked_to_end();
        }
        // One that has really died still counts.
        start().begin();
        let quick = start();
        quick.begin();
        quick.was_asked_to_end();
        start().begin();
        assert!(!start().may());
    }
}
