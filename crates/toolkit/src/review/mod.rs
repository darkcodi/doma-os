//! Looks for mistakes in the layout of a window: words that are cut off, things that lie on each other, things that nobody
//! can reach, and what stands almost on a line with its neighbors but not quite.
//!
//! That is arithmetic on the places of all controls and on what each of them draws, letters included. It needs no picture
//! to compare with, so it works for every window at every scale and in every size. It doesn't know what looks good.
//!
//! [`Harness`](crate::Harness) does it for every state that a test of an app reaches.

mod rules;
mod seen;

use std::{fmt, panic::Location};

use crate::{geometry::Rect, host::Win, paint::Painter};

pub(crate) use seen::Seen;

/// A kind of mistake. [`View::on_purpose`](crate::View::on_purpose) says that it is none.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Flaw {
    /// Words end at an edge, maybe in the middle of a letter, and nothing says that there is more.
    Cut,
    /// What a button, a link or a tab is called ends in an ellipsis, or an ellipsis is nearly all that is left of a word.
    Shortened,
    /// It lies on something else, or under it.
    Covered,
    /// Two words stand next to each other without a gap, like one.
    Crowded,
    /// It is outside of its window, its box or its place, and no scrolling leads there.
    Outside,
    /// The words of a row don't stand on one line, but almost.
    Crooked,
    /// Two edges below each other almost meet.
    Ragged,
    /// It scrolls by only a few pixels, or to where there is nothing.
    Scrolls,
}

impl Flaw {
    /// As a bit of a set of them.
    pub(crate) fn bit(self) -> u8 {
        1 << self as u8
    }
}

/// Something that looks wrong.
#[derive(Debug, Clone, PartialEq)]
pub struct Finding {
    pub flaw: Flaw,
    /// The control, or the nearest one around it that has an ID.
    pub id: String,
    /// The words it is about, if there are any.
    pub words: String,
    /// The rest of the sentence, such as `is cut off at the right, 14 px of it`.
    pub what: String,
    /// Where it is, in pixels of the picture.
    pub place: Rect,
    /// How the window has to be shown to see it. All the rest is about the first one.
    pub at: Vec<Sight>,
    /// Where in the source it was made. Only in development builds.
    pub source: Option<&'static Location<'static>>,
}

/// How a window is shown.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sight {
    pub scale: f32,
    /// In logical pixels.
    pub size: (f32, f32),
}

/// What is wrong with a window as it is. `plain` is the same one at 100%, where every length is a whole number of pixels.
pub(crate) fn review(win: &Win, plain: &Win, painter: &mut Painter) -> Vec<Finding> {
    // Nobody has shown it yet.
    if win.elements.is_empty() || win.size.0 < 1.0 || win.size.1 < 1.0 {
        return Vec::new();
    }
    let seen = Seen::of(win, painter);
    rules::all(&seen, plain)
}

impl Finding {
    /// Whether it is the same mistake, maybe at another scale.
    pub(crate) fn is_same(&self, other: &Finding) -> bool {
        let made = |finding: &Finding| (finding.flaw, finding.source);
        made(self) == made(other) && (self.source.is_some() || self.id == other.id)
    }
}

impl fmt::Display for Finding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.id.as_str() {
            "" => write!(f, "Something without an ID")?,
            id => write!(f, "{id}")?,
        }
        if !self.words.is_empty() {
            // A long text is no help.
            let start: String = self.words.chars().take(60).collect();
            let more = if start.len() < self.words.len() {
                "…"
            } else {
                ""
            };
            write!(f, ", “{start}{more}”,")?;
        }
        write!(f, " {}", self.what)?;
        let mut size = None;
        for sight in &self.at {
            let (width, height) = sight.size;
            if size.replace(sight.size) != Some(sight.size) {
                write!(f, "\n    at {width} × {height}:")?;
            }
            write!(f, " {}%", sight.scale * 100.0)?;
        }
        if let Some(source) = self.source {
            let (file, line) = (source.file(), source.line());
            write!(f, "\n    Flaw::{:?}, made at {file}:{line}", self.flaw)?;
        }
        Ok(())
    }
}
