//! Pages: a text or a picture as it comes out of a printer.
//!
//! [`Form`] says how large a page is and what stands around the text. [`Maker`] breaks a text into [`Page`]s, one after the
//! other, so that a text of 100 MB is never laid out as a whole. A page can be drawn as a picture ([`draw`]) and written into a
//! PDF ([`Pdf`]), and both are the same page: what the print window shows is what comes out.
//!
//! All lengths are in points, 72 to an inch, and count from the top left corner of the page.

mod draw;
mod flow;
mod letters;
mod pdf;
mod pictures;

pub use draw::draw;
pub use flow::{Maker, Start};
pub use pdf::{Pdf, Turned};
pub use pictures::{own_size, place};

use doma_toolkit::Picture;
use std::ops::Range;
use std::sync::Arc;
use vello_cpu::peniko::FontData;

/// Points in a centimeter.
pub const CM: f32 = 72.0 / 2.54;

/// How a page looks before anything is on it.
#[derive(Debug, Clone, PartialEq)]
pub struct Form {
    pub width: f32,
    pub height: f32,
    /// What stays white: top, right, bottom, left.
    pub margins: [f32; 4],
    /// The edge that the printer can't reach. The lines at the top and the bottom stay out of it.
    pub edges: [f32; 4],
    /// Stands at the top of every page.
    pub head: Option<String>,
    /// Whether the number of the page stands at the bottom.
    pub foot: bool,
    /// All letters are equally wide.
    pub even: bool,
}

/// What is on a page.
#[derive(Debug, Clone)]
pub struct Page {
    pub width: f32,
    pub height: f32,
    pub runs: Vec<Run>,
    pub picture: Option<(Arc<Picture>, Place)>,
}

/// Where something is on a page.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Place {
    pub left: f32,
    pub top: f32,
    pub width: f32,
    pub height: f32,
}

/// Letters of one font, as they stand from left to right.
#[derive(Debug, Clone)]
pub struct Run {
    pub font: FontData,
    /// Which one of a font that can change, such as how bold.
    pub coords: Vec<i16>,
    pub size: f32,
    /// What [`Letter::said`] counts in.
    pub text: Arc<str>,
    pub letters: Vec<Letter>,
}

/// The drawing of a letter, and where it stands on its line.
#[derive(Debug, Clone, PartialEq)]
pub struct Letter {
    pub glyph: u32,
    pub x: f32,
    pub y: f32,
    /// What it stands for. Empty for an accent that has a drawing of its own: the letter below says both.
    pub said: Range<usize>,
}

impl Page {
    pub fn empty(form: &Form) -> Page {
        Page {
            width: form.width,
            height: form.height,
            runs: Vec::new(),
            picture: None,
        }
    }

    /// With this picture on it.
    pub fn with_picture(form: &Form, picture: Arc<Picture>, own: bool) -> Page {
        let place = place(form, (picture.width, picture.height), own);
        Page {
            picture: Some((picture, place)),
            ..Page::empty(form)
        }
    }

    /// Its words, one line for each run. For tests.
    pub fn said(&self) -> String {
        let mut all = String::new();
        for run in &self.runs {
            let from = run.letters.iter().map(|letter| letter.said.start).min();
            let to = run.letters.iter().map(|letter| letter.said.end).max();
            all += &run.text[from.unwrap_or(0)..to.unwrap_or(0)];
            all.push('\n');
        }
        all
    }
}
