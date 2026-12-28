//! What outlives the compositor: all windows, so that a new version of the desktop can take them over in place.
//!
//! It has to work in both directions, because History also goes back. So nothing here refuses to be read: unknown fields are
//! ignored, missing ones have defaults, and an entry that makes no sense is left out while the others stay. At worst, a window
//! forgets where it was.

use serde::de::{DeserializeOwned, Deserializer};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use doma_session_manager::names;

use super::display::Spot;
use super::geometry::{Point, Size};
use super::half::Half;

pub(super) const VERSION: u32 = 2;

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

/// All windows.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct SavedWindows {
    /// For people who look into the file. No version refuses the file of another one.
    #[serde(deserialize_with = "or_default")]
    pub version: u32,
    /// From the back to the front.
    #[serde(deserialize_with = "each")]
    pub windows: Vec<SavedWindow>,
    /// Version 1 has groups of windows that share one place instead. For the way back to it, each window is in one by itself.
    #[serde(deserialize_with = "each")]
    stacks: Vec<Group>,
    /// The one in sight in version 1.
    #[serde(skip_serializing, deserialize_with = "or_default")]
    workspace: u32,
    #[serde(deserialize_with = "or_default")]
    pub active: Option<u64>,
    /// The next window gets this ID or a higher one.
    #[serde(deserialize_with = "or_default")]
    pub next: u64,
}

impl SavedWindows {
    pub fn new(windows: Vec<SavedWindow>, active: Option<u64>, next: u64) -> Self {
        let mut saved = SavedWindows {
            version: VERSION,
            windows,
            stacks: Vec::new(),
            workspace: 0,
            active,
            next,
        };
        saved.group();
        saved
    }

    /// Has to be called once `windows` is different.
    pub fn group(&mut self) {
        let alone = |window: &SavedWindow| Group {
            windows: vec![SavedWindow {
                app: names::earlier(&window.app).map_or_else(|| window.app.clone(), Into::into),
                ..window.clone()
            }],
            front: window.id,
            minimized: window.minimized,
            spot: window.spot.clone(),
            zoomed: window.maximized,
            ..Group::default()
        };
        self.stacks = self.windows.iter().map(alone).collect();
    }

    /// Every window by itself under its present name, also those from version 1.
    pub(super) fn all(self) -> Vec<SavedWindow> {
        let mut windows = self.windows;
        let mut groups = match windows.is_empty() {
            true => self.stacks,
            false => Vec::new(),
        };
        // What was on the workspace in sight stays in front of what was on the others.
        groups.sort_by_key(|group| group.workspace == self.workspace);
        for mut group in groups {
            // The one in front of its group comes last.
            group.windows.sort_by_key(|window| window.id == group.front);
            windows.extend(group.windows.into_iter().map(|window| SavedWindow {
                minimized: group.minimized,
                maximized: group.zoomed && group.zoomed_spot.is_none(),
                spot: group.zoomed_spot.clone().or_else(|| group.spot.clone()),
                ..window
            }));
        }
        for window in &mut windows {
            window.app = names::present(&window.app).to_owned();
        }
        windows
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
struct Group {
    #[serde(deserialize_with = "each")]
    windows: Vec<SavedWindow>,
    #[serde(deserialize_with = "or_default")]
    front: u64,
    #[serde(skip_serializing, deserialize_with = "or_default")]
    workspace: u32,
    #[serde(deserialize_with = "or_default")]
    minimized: bool,
    #[serde(deserialize_with = "or_default")]
    spot: Option<SavedSpot>,
    #[serde(deserialize_with = "or_default")]
    zoomed: bool,
    /// Where a zoomed one was moved to.
    #[serde(deserialize_with = "or_default")]
    zoomed_spot: Option<SavedSpot>,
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
    pub minimized: bool,
    #[serde(deserialize_with = "or_default")]
    pub maximized: bool,
    /// Versions before this one put the window back to its spot.
    #[serde(
        skip_serializing_if = "Option::is_none",
        deserialize_with = "or_default"
    )]
    pub half: Option<Half>,
    #[serde(deserialize_with = "or_default")]
    pub fullscreen: bool,
    /// The app asked to fill this one.
    #[serde(
        skip_serializing_if = "Option::is_none",
        deserialize_with = "or_default"
    )]
    pub fullscreen_display: Option<String>,
    #[serde(deserialize_with = "or_default")]
    pub spot: Option<SavedSpot>,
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
                "invented-later": {"a": 1},
                "windows": [
                    "not a window",
                    {"id": 7, "app": "explorer", "mood": "good", "spot": {"display": "Dell"}},
                    {"id": "none"}
                ],
                "active": 7
            }"#,
        )
        .unwrap();
        assert_eq!(saved.version, 0);
        assert_eq!(saved.active, Some(7));
        assert_eq!(saved.windows.len(), 2);
        assert_eq!(saved.windows[0].app, "explorer");
        assert_eq!(saved.windows[0].spot, None, "half a place is no place");
    }

    #[test]
    fn windows_that_shared_a_place_in_version_1_stand_alone() {
        let spot = |x| {
            format!(
                r#"{{"display": "Dell", "x": {x}, "y": 20, "width": 400, "height": 300,
                    "display-width": 1920, "display-height": 1080}}"#
            )
        };
        let saved: SavedWindows = serde_json::from_str(&format!(
            r#"{{
                "version": 1, "workspace": 2, "workspaces": 4, "columns": 2,
                "stacks": [
                    {{"windows": [{{"id": 3}}], "front": 3, "workspace": 2, "minimized": true, "zoomed": true, "spot": {}}},
                    {{"windows": [{{"id": 1}}, {{"id": 2}}], "front": 1, "workspace": 3, "spot": {}, "slide": 9}}
                ],
                "active": 3, "next": 4
            }}"#,
            spot(50),
            spot(10),
        ))
        .unwrap();
        let windows = saved.all();
        let ids: Vec<u64> = windows.iter().map(|window| window.id).collect();
        assert_eq!(ids, [2, 1, 3], "what was in sight comes last");
        assert_eq!(windows[0].spot, windows[1].spot);
        assert_eq!(windows[0].spot.as_ref().map(|spot| spot.x), Some(10));
        assert!(windows[2].minimized && windows[2].maximized);
    }

    #[test]
    fn version_1_finds_each_window_in_a_group_of_its_own() {
        let window = |id, app: &str| SavedWindow {
            id,
            app: app.into(),
            maximized: id == 2,
            ..SavedWindow::default()
        };
        let windows = vec![window(1, "explorer"), window(2, "foot")];
        let written = serde_json::to_value(SavedWindows::new(windows, Some(2), 3)).unwrap();
        let groups = written["stacks"].as_array().unwrap();
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0]["windows"][0]["app"], "files");
        assert_eq!(
            (&groups[1]["zoomed"], &groups[1]["front"]),
            (&true.into(), &2.into())
        );
        // Here, they don't count twice.
        let again: SavedWindows = serde_json::from_value(written.clone()).unwrap();
        assert_eq!(again.all().len(), 2);
        let mut old = written;
        old["windows"] = serde_json::Value::Null;
        let old: SavedWindows = serde_json::from_value(old).unwrap();
        assert_eq!(old.all()[0].app, "explorer");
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
