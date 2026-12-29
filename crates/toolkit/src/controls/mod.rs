//! The controls that every app needs. Each is one file, and none knows another.

mod area;
mod balloon;
mod bars;
mod button;
mod full;
mod graph;
mod image;
mod label;
mod menu;
mod meter;
mod pane;
mod pie;
mod scroll;
pub mod signs;

pub use area::Area;
pub use balloon::{balloon, balloon_with};
pub(crate) use bars::DropButton;
pub use bars::{
    Tool, address_bar, field_box, menu_bar_with_logo, status_bar, tool, tool_bar, tool_line,
};
pub use button::{Button, button, icon_button, split_button};
pub use full::fullness;
pub use graph::{gauge, graph};
pub(crate) use image::whole_in;
pub use image::{Fit, Glyph, Icon, Image, glyph, icon, icon_as, image, link_arrow, link_icon};
pub use label::{Label, RichText, label, paragraph, rich, text};
pub(crate) use menu::menu_view;
pub use menu::{MenuTitle, key_caps, menu_bar};
pub use meter::{meter, meter_upright};
pub use pane::{Link, folder_pane, link, note, side_pane};
pub use pie::{pie, swatch};
pub(crate) use scroll::{BarHit, BarParts, along, bar_hit, bar_parts, draw_bars};
pub use scroll::{scroll, scroll_across, scroll_both, separator};
