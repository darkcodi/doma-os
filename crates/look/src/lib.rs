//! The approved design as data: colors, sizes, icons, fonts.
//!
//! The design is the mock in `design/`. Everything in it that is a value is in `assets/look.toml`, and everything that
//! is a drawing is an SVG file beside it. [`LookPlace`] finds that folder and reads it. Nothing in here draws controls
//! or knows about windows: that is the toolkit's part.
//!
//! ```
//! use doma_look::{IconState, Icons, LookPlace, Paint, Part, State};
//!
//! let place = LookPlace::find();
//! let (look, problem) = place.load();
//! assert!(problem.is_none());
//! assert_eq!(look.color(Paint::Tab).to_string(), "#ffca1c");
//! assert_eq!(look.surface(Part::Button, State::Hover).radius, 2.0);
//!
//! let mut icons = Icons::new(&look, &place);
//! let home = icons.icon("home", 48.0, 1.5, IconState::default());
//! assert_eq!((home.width, home.height), (72, 72));
//! ```
//!
//! # Drawing an icon
//!
//! An icon is one file in `assets/icons`, on a grid of 32 units, and shows a real thing as a small solid model:
//!
//! - Seen from above, in the 2:1 projection of old games. One step along a floor edge is 0.9 across and 0.45 down.
//! - The light comes from the upper left. The top is the lightest side, the left one in between, the right one the
//!   darkest. Each side has one flat color. There are no gradients.
//! - Around the shape is one dark, warm outline, and inside, a thin light line on the upper edges.
//! - It lies on the ground, with a short shadow to the right.
//!
//! In the file, the shape is in `<defs>` and used twice: first with the class `outline`, which gives it a wide stroke,
//! then plain on top. The shadow has the class `shadow`. [`Icons`] sets the width of the outline for each size, and
//! leaves the shadow out of small icons. The logo, `doma`, has a simpler drawing for those: `large` and `small` are the
//! classes of the two. Folders and files also have a version for 16 pixels in `icons/16`, drawn pixel
//! by pixel. A glyph in `assets/glyphs` has one color, `currentColor`.

mod color;
mod draw;
mod icons;
mod look;
mod names;
mod pixels;
mod place;
pub mod size;
mod surface;
mod watch;

pub use color::Color;
pub use draw::Picture;
pub use icons::{IconState, Icons, Light};
pub use look::{Fallback, Family, Fonts, IconRules, Look, LookError, Pale, TextStyle};
pub use names::{Paint, Part, State, Type};
pub use pixels::Pixels;
pub use place::{FontFile, LookPlace, WALLPAPERS, glyph_names, icon_names};
pub use surface::{Fill, Pattern, Ring, Shadow, Sides, Stop, Surface};
pub use watch::Watch;
