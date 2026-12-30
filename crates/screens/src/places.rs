//! Where all windows are, for cases in which displays come and go: whether somebody can get at each of them, and whether they
//! are where they were (docs/TESTING.md, "Cases and fixtures").
//!
//! The wallpaper says which displays there are, because it covers each of them.

use crate::protocol::{Rect, Window};

/// So much of a title bar has to be on a display, or nobody could take hold of it.
const TO_GRAB: f64 = 40.0;

/// One window that isn't part of the desktop.
#[derive(Debug, Clone, PartialEq)]
pub struct Place {
    id: u64,
    title: String,
    bounds: Rect,
    minimized: bool,
    maximized: bool,
}

fn overlap(a: &Rect, b: &Rect) -> (f64, f64) {
    let along = |from: f64, long: f64, other: f64, other_long: f64| {
        (from + long).min(other + other_long) - from.max(other)
    };
    (
        along(a.x, a.width, b.x, b.width),
        along(a.y, a.height, b.y, b.height),
    )
}

fn inside(a: &Rect, b: &Rect) -> bool {
    let (width, height) = overlap(a, b);
    width >= a.width && height >= a.height
}

/// Where every window is, or what is wrong with that.
pub fn look(windows: &[Window]) -> Result<Vec<Place>, String> {
    let of = |app: &'static str| windows.iter().filter(move |window| window.app == app);
    let displays: Vec<&Rect> = of("desktop").map(|window| &window.bounds).collect();
    if displays.is_empty() {
        return Err("no display has a wallpaper".into());
    }
    let bars: Vec<&Rect> = of("taskbar").map(|window| &window.bounds).collect();
    match bars.as_slice() {
        [bar] if displays.iter().any(|display| inside(bar, display)) => {}
        [bar] => return Err(format!("the taskbar is on no display: {bar:?}")),
        bars => return Err(format!("there are {} taskbars", bars.len())),
    }
    let covers: Vec<&Window> = of("lock").filter(|window| window.visible).collect();
    if !covers.is_empty() {
        let shows = |window: &&Window| window.visible && window.app != "lock";
        if let Some(window) = windows.iter().find(shows) {
            return Err(format!("“{}” shows while it is locked", window.title));
        }
        let bare = |display: &&&Rect| !covers.iter().any(|cover| cover.bounds == ***display);
        if let Some(display) = displays.iter().find(bare) {
            return Err(format!(
                "the lock screen isn't on the display at {display:?}"
            ));
        }
    }
    let is_part = |window: &&Window| {
        let is_flat = window.title_bar.width == 0.0;
        !["desktop", "taskbar", "lock"].contains(&window.app.as_str()) || !is_flat
    };
    let mut places = Vec::new();
    for window in windows.iter().filter(is_part) {
        // One that fills its display has no title bar.
        let (grip, least) = match window.title_bar.height {
            0.0 => (&window.bounds, TO_GRAB),
            height => (&window.title_bar, height),
        };
        let reaches = |display: &&Rect| {
            let (width, height) = overlap(grip, display);
            width >= TO_GRAB && height >= least
        };
        if !window.minimized && !displays.iter().any(reaches) {
            let (title, at) = (&window.title, &window.bounds);
            return Err(format!("nobody can reach “{title}” at {at:?}"));
        }
        places.push(Place {
            id: window.id,
            title: window.title.clone(),
            bounds: window.bounds,
            minimized: window.minimized,
            maximized: window.maximized,
        });
    }
    // Whichever is in front.
    places.sort_by_key(|place| place.id);
    Ok(places)
}

/// What is different from `before`, or nothing.
pub fn compare(before: &[Place], now: &[Place]) -> Result<(), String> {
    for place in before {
        match now.iter().find(|other| other.id == place.id) {
            Some(other) if other == place => {}
            Some(other) => {
                return Err(format!(
                    "“{}” was {:?} and is {:?}",
                    place.title, place, other
                ));
            }
            None => return Err(format!("“{}” is gone", place.title)),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(id: u64, app: &str, (x, y, width, height): (f64, f64, f64, f64)) -> Window {
        let bounds = Rect {
            x,
            y,
            width,
            height,
        };
        let has_title = !["desktop", "taskbar", "lock"].contains(&app);
        let title_bar = Rect {
            y: y - 19.0,
            height: 19.0,
            ..bounds
        };
        Window {
            id,
            app: app.into(),
            title: app.into(),
            shadow: None,
            title_bar: if has_title {
                title_bar
            } else {
                Rect::default()
            },
            bounds,
            active: false,
            visible: true,
            pid: None,
            has_tree: true,
            parent: None,
            minimized: false,
            maximized: false,
            attention: false,
            silent: false,
            icon: None,
            display: None,
        }
    }

    fn session() -> Vec<Window> {
        vec![
            window(1, "notepad", (100.0, 100.0, 300.0, 200.0)),
            window(2, "paint", (1400.0, 100.0, 300.0, 200.0)),
            window(3, "taskbar", (0.0, 680.0, 1280.0, 40.0)),
            window(4, "desktop", (0.0, 0.0, 1280.0, 720.0)),
            window(5, "desktop", (1280.0, 0.0, 800.0, 600.0)),
        ]
    }

    #[test]
    fn a_window_that_nobody_can_reach_is_noticed_and_one_that_is_elsewhere() {
        let mut windows = session();
        let before = look(&windows).unwrap();
        assert_eq!(before.len(), 2);
        // The second display goes, and nobody cares about its window.
        let second = windows.pop().unwrap();
        assert!(look(&windows).unwrap_err().contains("nobody can reach"));
        windows[1].minimized = true;
        assert!(look(&windows).is_ok(), "the taskbar has it");
        windows[1] = window(2, "paint", (900.0, 100.0, 300.0, 200.0));
        let now = look(&windows).unwrap();
        assert!(compare(&before, &now).unwrap_err().contains("“paint” was"));
        assert!(compare(&before, &now[..1]).unwrap_err().contains("is gone"));
        windows[1] = window(2, "paint", (1400.0, 100.0, 300.0, 200.0));
        windows.push(second);
        windows.reverse();
        assert_eq!(compare(&before, &look(&windows).unwrap()), Ok(()));
        windows.retain(|window| window.app != "taskbar");
        assert_eq!(look(&windows).unwrap_err(), "there are 0 taskbars");
    }

    #[test]
    fn behind_the_lock_screen_nothing_shows_and_it_is_everywhere() {
        let mut windows = session();
        for (id, at) in [(6, 3), (7, 4)] {
            let bounds = windows[at].bounds;
            windows.push(Window {
                bounds,
                ..window(id, "lock", (0.0, 0.0, 0.0, 0.0))
            });
        }
        assert!(look(&windows).unwrap_err().contains("shows while"));
        for window in &mut windows {
            window.visible = window.app == "lock";
        }
        assert_eq!(look(&windows).unwrap().len(), 2);
        windows.pop();
        assert!(look(&windows).unwrap_err().contains("isn't on the display"));
    }
}
