//! A picture that moves. The next frame is always ready before it is needed, and nothing happens while nobody sees it.

use std::{
    cell::Cell,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use doma_pictures::{Frame, Moving, Small, moving};
use doma_toolkit::Cx;

use crate::app::Msg;

/// No side of a frame is longer than this.
const SIDE: u32 = 2048;
/// After so many frames that weren't drawn, the window must be out of sight.
const UNSEEN: u32 = 3;

pub struct Film {
    pub file: PathBuf,
    /// Which film it is. What comes from an older one doesn't count.
    number: u64,
    source: Arc<Mutex<Option<Moving>>>,
    /// The one that shows.
    pub frame: Option<Arc<Small>>,
    next: Option<Frame>,
    /// The time of the one that shows is over.
    is_due: bool,
    /// Set by the canvas whenever it draws.
    pub seen: Rc<Cell<bool>>,
    unseen: u32,
}

impl Film {
    pub fn new(file: &Path, number: u64, cx: &mut Cx<Msg>) -> Film {
        let film = Film {
            file: file.to_owned(),
            number,
            source: Arc::default(),
            frame: None,
            next: None,
            is_due: true,
            seen: Rc::default(),
            unseen: 0,
        };
        film.load(cx);
        film
    }

    fn load(&self, cx: &mut Cx<Msg>) {
        let (source, file, number) = (self.source.clone(), self.file.clone(), self.number);
        cx.work(move || {
            let mut source = source.lock().unwrap_or_else(PoisonError::into_inner);
            let begun = match source.take() {
                Some(film) => Ok(film),
                None => moving(&file, SIDE),
            };
            let frame = begun.and_then(|mut film| {
                let frame = film.next_frame();
                *source = Some(film);
                frame
            });
            Msg::Frame(number, frame.ok())
        });
    }

    /// A frame is ready. If there is none, the first picture stays.
    pub fn arrived(&mut self, number: u64, frame: Option<Frame>, cx: &mut Cx<Msg>) {
        if number == self.number
            && let Some(frame) = frame
        {
            self.next = Some(frame);
            self.go_on(cx);
        }
    }

    /// The time of a frame is over.
    pub fn is_over(&mut self, number: u64, cx: &mut Cx<Msg>) {
        if number == self.number {
            self.is_due = true;
            self.go_on(cx);
        }
    }

    /// Somebody looks at the window again.
    pub fn look(&mut self, cx: &mut Cx<Msg>) {
        if std::mem::take(&mut self.unseen) >= UNSEEN {
            self.go_on(cx);
        }
    }

    fn go_on(&mut self, cx: &mut Cx<Msg>) {
        if !self.is_due || self.next.is_none() || self.unseen >= UNSEEN {
            return;
        }
        if self.frame.is_some() && !self.seen.replace(false) {
            self.unseen += 1;
        } else {
            self.unseen = 0;
        }
        let Some(Frame { picture, lasts }) = self.next.take() else {
            return;
        };
        self.frame = Some(Arc::new(picture));
        self.is_due = false;
        cx.after(
            lasts.max(Duration::from_millis(20)),
            Msg::FrameOver(self.number),
        );
        self.load(cx);
    }
}
