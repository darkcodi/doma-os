//! The tools, and what is set for them.

use doma_toolkit::Look;
use serde::{Deserialize, Serialize};

use crate::{image::Pixel, shapes::Filling, stroke::Tip};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Tool {
    FreeSelect,
    Select,
    Eraser,
    Fill,
    Pick,
    Zoom,
    #[default]
    Pencil,
    Brush,
    Spray,
    Text,
    Line,
    Curve,
    Box,
    Polygon,
    Ellipse,
    Rounded,
}

use Tool::*;

impl Tool {
    /// As they stand in the box, two beside each other.
    pub const ALL: [Tool; 16] = [
        FreeSelect, Select, Eraser, Fill, Pick, Zoom, Pencil, Brush, Spray, Text, Line, Curve, Box,
        Polygon, Ellipse, Rounded,
    ];

    /// How it is called in IDs.
    pub fn key(self) -> &'static str {
        match self {
            FreeSelect => "free-select",
            Select => "select",
            Eraser => "eraser",
            Fill => "fill",
            Pick => "pick",
            Zoom => "zoom",
            Pencil => "pencil",
            Brush => "brush",
            Spray => "spray",
            Text => "text",
            Line => "line",
            Curve => "curve",
            Box => "box",
            Polygon => "polygon",
            Ellipse => "ellipse",
            Rounded => "rounded",
        }
    }

    pub fn icon(self) -> String {
        match self {
            // The magnifying glass is the same everywhere.
            Zoom => "search".into(),
            other => format!("paint-{}", other.key()),
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            FreeSelect => "Free-form select",
            Select => "Select",
            Eraser => "Eraser",
            Fill => "Fill with color",
            Pick => "Pick color",
            Zoom => "Magnifier",
            Pencil => "Pencil",
            Brush => "Brush",
            Spray => "Spray can",
            Text => "Text",
            Line => "Line",
            Curve => "Curve",
            Box => "Rectangle",
            Polygon => "Polygon",
            Ellipse => "Ellipse",
            Rounded => "Rounded rectangle",
        }
    }

    /// What one does with it, for the status bar.
    pub fn hint(self) -> &'static str {
        match self {
            FreeSelect => "Draw around a part of the picture to move, copy or crop it.",
            Select => "Pull a box over a part of the picture to move, copy or crop it.",
            Eraser => "Rubs out with the background color.",
            Fill => "Click an area to fill it.",
            Pick => "Click a color in the picture to draw with it.",
            Zoom => "Click to come closer, and with the right button to go away.",
            Pencil => "Draws a line one pixel wide. Shift keeps it straight.",
            Brush => "Draws with a brush of the size below the tools. Shift keeps it straight.",
            Spray => "Sprays as long as you hold the button.",
            Text => "Pull a box and write. A click beside it ends the text.",
            Line => "Pull a line. Shift keeps it straight.",
            Curve => "Pull a line, then pull at it once or twice to bend it.",
            Box => "Pull a rectangle. Shift makes a square.",
            Polygon => "Pull the first side, then click each corner. A double-click closes it.",
            Ellipse => "Pull an ellipse. Shift makes a circle.",
            Rounded => "Pull a rectangle with round corners. Shift makes a square.",
        }
    }

    pub fn selects(self) -> bool {
        matches!(self, FreeSelect | Select)
    }

    pub fn has_line(self) -> bool {
        matches!(self, Line | Curve | Box | Polygon | Ellipse | Rounded)
    }

    pub fn has_filling(self) -> bool {
        matches!(self, Box | Polygon | Ellipse | Rounded)
    }
}

/// How wide a line can be, in pixels of the picture. The wide ones are there for pictures of large screens.
pub const LINES: [u8; 6] = [1, 2, 3, 5, 8, 12];
pub const ERASERS: [u8; 4] = [6, 12, 24, 48];
pub const SPRAYS: [u8; 3] = [12, 24, 48];
/// The shapes of the brush, and how large each can be.
pub const TIPS: [Tip; 4] = [Tip::Round, Tip::Square, Tip::Slash, Tip::Backslash];
pub const BRUSHES: [u8; 3] = [4, 8, 16];
pub const LETTERS: [u16; 11] = [12, 14, 16, 18, 24, 32, 40, 48, 64, 96, 144];
pub const ZOOMS: [f64; 10] = [0.125, 0.25, 0.5, 1.0, 2.0, 4.0, 6.0, 8.0, 16.0, 32.0];

/// Everything that is chosen beside the picture. All windows share it, and it is still there the next time.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct Tools {
    pub tool: Tool,
    /// Choices hidden by a temporary tool for a screenshot, a selection or a color pick.
    #[serde(skip)]
    pub(crate) usual: Usual,
    /// What was used before picking a color.
    #[serde(skip)]
    pub before: Tool,
    /// Of the left button and of the right one, which is the background as well.
    pub colors: [Pixel; 2],
    pub palette: Vec<Pixel>,
    pub line: u8,
    pub filling: Filling,
    /// In [`TIPS`] and in [`BRUSHES`].
    pub brush: (usize, usize),
    pub eraser: u8,
    pub spray: u8,
    /// What is moved covers what is below it, also where it has the background color.
    pub covers: bool,
    /// The same for text.
    pub text_covers: bool,
    pub letters: u16,
    pub bold: bool,
    pub grid: bool,
    /// What marks something on a picture of the screen, kept apart, so that a drawing doesn't change it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mark: Option<Mark>,
}

#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub(crate) struct Usual {
    pub tool: Option<Tool>,
    pub ink: Option<Pixel>,
    pub line: Option<u8>,
    pub filling: Option<Filling>,
    pub brush: Option<(usize, usize)>,
    pub letters: Option<u16>,
}

/// What somebody marked with the last time.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Mark {
    pub tool: Tool,
    pub color: Pixel,
}

pub const BLACK: Pixel = [0, 0, 0, 255];
pub const WHITE: Pixel = [255; 4];
pub const RED: Pixel = [255, 0, 0, 255];

pub fn first_palette() -> Vec<Pixel> {
    let palette = &Look::built_in().palette;
    palette.iter().map(|color| color.to_array()).collect()
}

impl Default for Tools {
    fn default() -> Tools {
        Tools {
            tool: Tool::Pencil,
            usual: Usual::default(),
            before: Tool::Pencil,
            colors: [BLACK, WHITE],
            palette: first_palette(),
            line: 1,
            filling: Filling::Outline,
            brush: (0, 1),
            eraser: ERASERS[1],
            spray: SPRAYS[1],
            covers: true,
            text_covers: false,
            letters: 24,
            bold: false,
            grid: false,
            mark: None,
        }
    }
}

impl Tools {
    /// Only choices go in the profile. Opening a screenshot or pasting a picture can
    /// change what is ready to draw without changing the tools for the next drawing.
    pub(crate) fn chosen(&self) -> Tools {
        Tools {
            tool: self.usual.tool.unwrap_or(self.tool),
            colors: [self.usual.ink.unwrap_or(self.colors[0]), self.colors[1]],
            line: self.usual.line.unwrap_or(self.line),
            filling: self.usual.filling.unwrap_or(self.filling),
            brush: self.usual.brush.unwrap_or(self.brush),
            letters: self.usual.letters.unwrap_or(self.letters),
            before: Tool::default(),
            usual: Usual::default(),
            ..self.clone()
        }
    }

    /// What an older or a newer version has saved can say something that isn't there.
    pub fn checked(mut self) -> Tools {
        let usual = Tools::default();
        let opaque = |color: &mut Pixel| color[3] = 255;
        self.colors.iter_mut().for_each(opaque);
        self.palette.iter_mut().for_each(opaque);
        if self.palette.len() != usual.palette.len() {
            self.palette = usual.palette;
        }
        self.line = self.line.clamp(1, 100);
        self.eraser = self.eraser.max(1);
        self.spray = self.spray.max(1);
        self.letters = self.letters.clamp(8, 400);
        if self.brush.0 >= TIPS.len() || self.brush.1 >= BRUSHES.len() {
            self.brush = usual.brush;
        }
        self
    }

    pub fn choose(&mut self, tool: Tool) {
        if self.tool != tool {
            self.before = self.tool;
            self.tool = tool;
        }
    }

    pub fn temporarily(&mut self, tool: Tool) {
        self.usual.tool.get_or_insert(self.tool);
        self.choose(tool);
    }

    /// Gets everything ready to mark something on a picture of the screen: a red ellipse, or what it was the last time. The line
    /// is wide enough to be seen when the picture is made smaller.
    pub fn mark_on(&mut self, longer_side: i32) {
        let mark = self.mark.unwrap_or(Mark {
            tool: Tool::Ellipse,
            color: RED,
        });
        self.temporarily(mark.tool);
        self.usual.ink.get_or_insert(self.colors[0]);
        self.usual.filling.get_or_insert(self.filling);
        self.usual.line.get_or_insert(self.line);
        self.usual.brush.get_or_insert(self.brush);
        self.usual.letters.get_or_insert(self.letters);
        self.colors[0] = mark.color;
        self.filling = Filling::Outline;
        let wide = longer_side / 400;
        let line = LINES.iter().find(|line| i32::from(**line) >= wide);
        self.line = *line.unwrap_or(&LINES[LINES.len() - 1]);
        let brush = BRUSHES.iter().position(|size| i32::from(*size) >= wide);
        self.brush = (0, brush.unwrap_or(BRUSHES.len() - 1));
        self.letters = if longer_side > 2600 { 48 } else { 32 };
    }

    /// The tip and the size of what draws while the button is held.
    pub fn tip(&self) -> Option<(Tip, f64)> {
        match self.tool {
            Tool::Pencil => Some((Tip::Pencil, 1.0)),
            Tool::Eraser => Some((Tip::Square, f64::from(self.eraser))),
            Tool::Spray => Some((Tip::Round, f64::from(self.spray))),
            Tool::Brush => Some((TIPS[self.brush.0], f64::from(BRUSHES[self.brush.1]))),
            _ => None,
        }
    }
}
