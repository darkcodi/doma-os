//! The controls that every app needs. Each is one file, and none knows another.

mod area;
mod button;
mod image;
mod label;
mod menu;
mod scroll;
pub mod signs;

pub use area::Area;
pub use button::{Button, button, icon_button};
pub use image::{Fit, Glyph, Icon, Image, glyph, icon, icon_as, image};
pub use label::{Label, RichText, label, paragraph, rich, text};
pub(crate) use menu::menu_view;
pub use menu::{MenuTitle, key_caps, menu_bar};
pub(crate) use scroll::{BarHit, BarParts, bar_hit, bar_parts, draw_bar};
pub use scroll::{scroll, scroll_both, separator, status_bar};
