//! The approved design as data: colors, sizes, icons, fonts.
//!
//! Its rules are in `design/`. Every value is in `assets/look.toml`, and every drawing is an SVG file beside it. [`LookPlace`] finds that folder and reads it. Nothing in here draws controls
//! or knows about windows: that is the toolkit's part.
//!
//! ```
//! use doma_look::{IconState, Icons, LookPlace, Paint, Part, State};
//!
//! let place = LookPlace::find();
//! let (look, problem) = place.load();
//! assert!(problem.is_none());
//! assert_eq!(look.color(Paint::Face).to_string(), "#d4d0c8");
//! assert_eq!(look.surface(Part::Sunk, State::Rest).lines(), [2.0; 4]);
//!
//! let mut icons = Icons::new(&look, &place);
//! let home = icons.icon("home", 48.0, 1.5, IconState::default());
//! assert_eq!((home.width, home.height), (72, 72));
//! ```
//!
//! # Drawing an icon
//!
//! An icon is two files: `assets/icons/16/NAME.svg` on a grid of 16 units and `assets/icons/32/NAME.svg` on one of 32.
//! What only a tool bar or the tray shows has the small one alone. All of them are drawn by one hand:
//!
//! - Seen from the front, turned a little to the left where that helps. The light comes from the upper left.
//! - A fine outline of one unit: a dark tone of the object's own color above and at the left, nearly black below and at the
//!   right. Inside, two to four tones or a short gradient, and a white glint along the lit edges.
//! - The small one is made of whole pixels and has less in it. It is never the large one made smaller.
//!
//! [`Icons`] draws the small one up to 19 logical pixels, and the large one in every size above. The logo has a file for
//! more sizes, because it shows more the larger it is. A small clock over the icon says that something is temporary.
//!
//! A glyph in `assets/glyphs` is a small sign inside a control, such as an arrow. Its viewBox is its size in logical
//! pixels. What is `currentColor` takes the color it is asked for, and one without that has colors of its own.

mod color;
mod draw;
mod icons;
mod look;
mod names;
mod pixels;
mod place;
pub mod size;
mod surface;
mod tailscale;
mod watch;

pub use color::Color;
pub use draw::Picture;
pub use icons::{IconState, Icons, Light, icon_names, tool_icon_names};
pub use look::{Fallback, Family, Fonts, Look, LookError, TextStyle};
pub use names::{Paint, Part, State, Type};
pub use pixels::Pixels;
pub use place::{FontFile, LookPlace, WALLPAPERS, glyph_names};
pub use surface::{Dots, Fill, Pattern, Ring, Shadow, Sides, Stop, Surface};
pub use tailscale::TailscaleLook;
pub use watch::Watch;
