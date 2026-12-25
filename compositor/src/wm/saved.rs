//! What outlives the compositor: all windows, so that a new version of the desktop can take them over in place.
//!
//! It has to work in both directions, because History also goes back. So nothing here refuses to be read: unknown fields are
//! ignored, missing ones have defaults, and an entry that makes no sense is left out while the others stay. At worst, a window
//! forgets where it was.

use serde::de::{DeserializeOwned, Deserializer};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::display::Spot;
use super::geometry::{Point, Size};

pub(super) const VERSION: u32 = 1;

/// Reads the value, or takes the default if it has another shape than expected.
pub(super) fn or_default<'de, D: Deserializer<'de>, T: DeserializeOwned + Default>(
    from: D,
) -> Result<T, D::Error> {
    Ok(serde_json::from_value(Value::deserialize(from)?).unwrap_or_default())
}

/// Reads a list and leaves out what has another shape than expected.
pub(super) fn each<'de, D: Deserializer<'de>, T: DeserializeOwned>(
    from: D,
) -> Result<Vec<T>, D::Error> {
    Ok(match Value::deserialize(from)? {
        Value::Array(list) => list
            .into_iter()
            .filter_map(|entry| serde_json::from_value(entry).ok())
            .collect(),
        _ => Vec::new(),
    })
}

/// A later version may save parts of a pixel.
fn whole<'de, D: Deserializer<'de>>(from: D) -> Result<i32, D::Error> {
    Ok(f64::deserialize(from)?.round() as i32)
}

/// A place on a display, counted from the display's corner.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct SavedSpot {
    pub display: String,
    #[serde(deserialize_with = "whole")]
    pub x: i32,
    #[serde(deserialize_with = "whole")]
    pub y: i32,
    #[serde(deserialize_with = "whole")]
    pub width: i32,
    #[serde(deserialize_with = "whole")]
    pub height: i32,
    /// How large the display was, in logical pixels.
    #[serde(deserialize_with = "whole")]
    pub display_width: i32,
    #[serde(deserialize_with = "whole")]
    pub display_height: i32,
}

impl From<&Spot> for SavedSpot {
    fn from(spot: &Spot) -> Self {
        SavedSpot {
            display: spot.display.clone(),
            x: spot.offset.x,
            y: spot.offset.y,
            width: spot.size.width,
            height: spot.size.height,
            display_width: spot.area.width,
            display_height: spot.area.height,
        }
    }
}

impl From<SavedSpot> for Spot {
    fn from(saved: SavedSpot) -> Self {
        Spot {
            display: saved.display,
            offset: Point::new(saved.x, saved.y).limited(),
            size: Size::new(saved.width, saved.height).limited(),
            area: Size::new(saved.display_width, saved.display_height).limited(),
        }
    }
}

/// All windows, their stacks and workspaces.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct SavedWindows {
    /// For people who look into the file. No version refuses the file of another one.
    #[serde(deserialize_with = "or_default")]
    pub version: u32,
    #[serde(deserialize_with = "or_default")]
    pub workspace: u32,
    #[serde(deserialize_with = "or_default")]
    pub workspaces: u32,
    #[serde(deserialize_with = "or_default")]
    pub columns: u32,
    /// From the back to the front.
    #[serde(deserialize_with = "each")]
    pub stacks: Vec<SavedStack>,
    #[serde(deserialize_with = "or_default")]
    pub active: Option<u64>,
    /// The next window gets this ID or a higher one.
    #[serde(deserialize_with = "or_default")]
    pub next: u64,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct SavedStack {
    /// From left to right.
    #[serde(deserialize_with = "each")]
    pub windows: Vec<SavedWindow>,
    /// The ID of the window in front.
    #[serde(deserialize_with = "or_default")]
    pub front: u64,
    #[serde(deserialize_with = "or_default")]
    pub workspace: u32,
    #[serde(deserialize_with = "or_default")]
    pub minimized: bool,
    #[serde(deserialize_with = "or_default")]
    pub spot: Option<SavedSpot>,
    #[serde(deserialize_with = "or_default")]
    pub zoomed: bool,
    /// It was moved after it was zoomed, to here.
    #[serde(
        skip_serializing_if = "Option::is_none",
        deserialize_with = "or_default"
    )]
    pub zoomed_spot: Option<SavedSpot>,
    /// How far the tabs are from the left edge of the frame.
    #[serde(deserialize_with = "or_default")]
    pub slide: i32,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct SavedWindow {
    #[serde(deserialize_with = "or_default")]
    pub id: u64,
    #[serde(deserialize_with = "or_default")]
    pub app: String,
    #[serde(
        skip_serializing_if = "Option::is_none",
        deserialize_with = "or_default"
    )]
    pub key: Option<String>,
    #[serde(
        skip_serializing_if = "Option::is_none",
        deserialize_with = "or_default"
    )]
    pub number: Option<u32>,
    #[serde(deserialize_with = "or_default")]
    pub title: String,
    #[serde(
        skip_serializing_if = "Option::is_none",
        deserialize_with = "or_default"
    )]
    pub parent: Option<u64>,
    #[serde(deserialize_with = "or_default")]
    pub modal: bool,
    #[serde(deserialize_with = "or_default")]
    pub fullscreen: bool,
    /// The app asked to fill this one.
    #[serde(
        skip_serializing_if = "Option::is_none",
        deserialize_with = "or_default"
    )]
    pub fullscreen_display: Option<String>,
    #[serde(deserialize_with = "or_default")]
    pub attention: bool,
    /// The window with the highest number was active last.
    #[serde(deserialize_with = "or_default")]
    pub used: u64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_makes_no_sense_is_left_out_and_the_rest_stays() {
        let saved: SavedWindows = serde_json::from_str(
            r#"{
                "version": "two",
                "workspace": -1,
                "invented-later": {"a": 1},
                "stacks": [
                    "not a stack",
                    {"windows": [{"id": 7, "app": "files", "mood": "good"}, 5], "spot": {"display": "Dell"}},
                    {"windows": "none"}
                ],
                "active": 7
            }"#,
        )
        .unwrap();
        assert_eq!(saved.version, 0);
        assert_eq!(saved.workspace, 0);
        assert_eq!(saved.active, Some(7));
        assert_eq!(saved.stacks.len(), 2);
        assert_eq!(saved.stacks[0].windows.len(), 1);
        assert_eq!(saved.stacks[0].windows[0].app, "files");
        assert_eq!(saved.stacks[0].spot, None, "half a place is no place");
    }

    #[test]
    fn parts_of_a_pixel_are_rounded() {
        let spot: SavedSpot = serde_json::from_str(
            r#"{"display": "Dell", "x": 10.5, "y": -3, "width": 1e99, "height": 20,
                "display-width": 1920, "display-height": 1080}"#,
        )
        .unwrap();
        let spot = Spot::from(spot);
        assert_eq!(spot.offset, Point::new(11, -3));
        assert!(spot.size.width < i32::MAX);
    }
}
