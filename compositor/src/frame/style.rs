//! What the look says about frames: surfaces, colors and sizes.

use std::sync::Arc;

use doma_look::{Color, Look, Paint, Part, State, Surface};

/// Sizes in logical pixels. The file with the look says what each one is for.
#[derive(Debug, Clone, Copy)]
pub(super) struct Sizes {
    pub frame: i32,
    pub title: i32,
    pub below: i32,
    pub left: i32,
    pub gap: i32,
    pub icon: i32,
    pub button: (i32, i32),
    pub button_top: i32,
    pub button_right: i32,
    pub button_gap: i32,
    /// Between the words and the buttons.
    pub free: i32,
    pub corner: i32,
    pub margin: i32,
    /// The smallest window, with its frame.
    pub smallest: (i32, i32),
}

pub(super) struct Style {
    pub look: Arc<Look>,
    pub size: Sizes,
}

impl Style {
    pub fn new(look: Arc<Look>) -> Style {
        let whole = |size: f32| size.round() as i32;
        let window = &look.size.window;
        let button = (whole(window.button[0]), whole(window.button[1]));
        let buttons = 3 * button.0 + whole(window.button_gap) + whole(window.button_right);
        let size = Sizes {
            frame: whole(window.frame),
            title: whole(window.title),
            below: whole(window.title_below),
            left: whole(window.title_left),
            gap: whole(window.title_gap),
            icon: whole(look.size.icon_small),
            button,
            button_top: whole(window.button_top),
            button_right: whole(window.button_right),
            button_gap: whole(window.button_gap),
            free: (whole(window.title_right) - buttons).max(0),
            corner: whole(window.grip),
            margin: whole(window.side_outside),
            smallest: (whole(window.min_width), whole(window.min_height)),
        };
        Style { look, size }
    }

    pub fn color(&self, paint: Paint) -> Color {
        self.look.color(paint)
    }

    /// The ground of a title and its words.
    pub fn title(&self, front: bool, preview: bool) -> &Surface {
        let part = if preview {
            Part::TitlePreview
        } else {
            Part::Title
        };
        let state = if front { State::Selected } else { State::Rest };
        self.look.surface(part, state)
    }
}
