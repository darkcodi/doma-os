//! Running apps and their windows.

use super::apps::{App, Catalog, Icon};
use std::collections::BTreeMap;

/// A place on the desktop, in logical pixels.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Area {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl Area {
    pub fn new(x: f64, y: f64, width: f64, height: f64) -> Area {
        Area {
            x,
            y,
            width,
            height,
        }
    }

    /// The smallest one around both.
    pub fn with(self, other: Area) -> Area {
        if self.width <= 0.0 || self.height <= 0.0 {
            return other;
        }
        let (x, y) = (self.x.min(other.x), self.y.min(other.y));
        Area {
            x,
            y,
            width: (self.x + self.width).max(other.x + other.width) - x,
            height: (self.y + self.height).max(other.y + other.height) - y,
        }
    }
}

/// A window, as the compositor describes it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Window {
    /// Counts up, and is never used again.
    pub id: u64,
    /// `explorer`, or the app ID of a third-party app.
    pub app: String,
    pub title: String,
    /// Without its frame.
    pub area: Area,
    pub active: bool,
    pub minimized: bool,
    pub maximized: bool,
    /// The window that this dialog belongs to.
    pub parent: Option<u64>,
    /// It wants to be looked at, and hasn't been yet.
    pub attention: bool,
    /// The name of an icon that it has instead of the one of its app.
    pub icon: Option<String>,
}

/// A line in the list of running apps.
#[derive(Debug, Clone, PartialEq)]
pub enum Row {
    /// The name of an app with more than one window. Its windows follow.
    App {
        name: String,
        icon: Icon,
    },
    Window(WindowRow),
}

#[derive(Debug, Clone, PartialEq)]
pub struct WindowRow {
    /// `taskbar.window.<number>`. Counts from 0 and leaves out the names of apps.
    pub number: usize,
    pub id: u64,
    pub title: String,
    pub app: String,
    /// Only where the app has no line of its own.
    pub icon: Option<Icon>,
    pub front: bool,
    pub minimized: bool,
    pub attention: bool,
}

/// Everything that is open.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Windows {
    all: BTreeMap<u64, Window>,
    /// All displays together.
    pub desktop: Area,
}

/// What the taskbar itself is called among the apps.
const OWN: &str = "taskbar";

impl Windows {
    /// Replaces the list.
    pub fn set(&mut self, windows: Vec<Window>) {
        self.all = windows.into_iter().map(|w| (w.id, w)).collect();
    }

    pub fn change(&mut self, window: Window) {
        if window.active {
            // The line that says so for the last active window may come later.
            for other in self.all.values_mut() {
                other.active = false;
            }
        }
        self.all.insert(window.id, window);
    }

    pub fn close(&mut self, id: u64) {
        self.all.remove(&id);
    }

    pub fn get(&self, id: u64) -> Option<&Window> {
        self.all.get(&id)
    }

    pub fn is_empty(&self) -> bool {
        self.all.is_empty()
    }

    /// The window with the focus. For a dialog, the window it belongs to.
    pub fn front(&self) -> Option<u64> {
        let active = self.all.values().find(|w| w.active && !w.minimized)?;
        Some(self.root(active).id)
    }

    fn root<'a>(&'a self, window: &'a Window) -> &'a Window {
        let mut at = window;
        // An app can name any parent, even in a circle.
        for _ in 0..8 {
            match at.parent.and_then(|id| self.all.get(&id)) {
                Some(parent) => at = parent,
                None => break,
            }
        }
        at
    }

    /// The windows that get a line, the oldest first. Nothing moves when another window is activated.
    fn listed(&self) -> Vec<&Window> {
        self.all
            .values()
            .filter(|w| {
                // A dialog whose window is gone would otherwise be out of reach. The taskbar's own questions belong to
                // the taskbar, which is no window.
                let alone = w
                    .parent
                    .is_none_or(|parent| !self.all.contains_key(&parent));
                alone && w.app != OWN
            })
            .collect()
    }

    /// The list of running apps: an app with one window has one line, and one with several has its name above them.
    pub fn rows(&self, apps: &Catalog) -> Vec<Row> {
        let front = self.front();
        let mut groups: Vec<(App, Vec<&Window>)> = Vec::new();
        for window in self.listed() {
            let app = apps.of_window(&window.app);
            match groups.iter_mut().find(|(other, _)| other.id == app.id) {
                Some((_, windows)) => windows.push(window),
                None => groups.push((app, vec![window])),
            }
        }
        let mut rows = Vec::new();
        let mut number = 0;
        for (app, windows) in groups {
            let one = windows.len() == 1;
            if !one {
                rows.push(Row::App {
                    name: app.name.clone(),
                    icon: app.icon.clone(),
                });
            }
            for window in windows {
                rows.push(Row::Window(WindowRow {
                    number,
                    id: window.id,
                    title: title(&window.title, &app.name),
                    app: app.name.clone(),
                    icon: one.then(|| {
                        let own = window.icon.as_deref().and_then(|wanted| {
                            doma_look::icon_names().find(|icon| *icon == wanted)
                        });
                        own.map_or_else(|| app.icon.clone(), Icon::look)
                    }),
                    front: front == Some(window.id),
                    minimized: window.minimized,
                    attention: window.attention
                        || self
                            .all
                            .values()
                            .any(|w| w.attention && w.parent == Some(window.id)),
                }));
                number += 1;
            }
        }
        rows
    }
}

/// What to call a window. Apps can send any text, or none.
fn title(title: &str, app: &str) -> String {
    let title = super::plain(title, 200);
    if title.is_empty() {
        app.to_owned()
    } else {
        title
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(id: u64, app: &str, title: &str) -> Window {
        Window {
            id,
            app: app.into(),
            title: title.into(),
            area: Area::new(0.0, 0.0, 100.0, 100.0),
            ..Window::default()
        }
    }

    fn windows(all: Vec<Window>) -> Windows {
        let mut windows = Windows {
            desktop: Area::new(0.0, 0.0, 1000.0, 500.0),
            ..Windows::default()
        };
        windows.set(all);
        windows
    }

    fn lines(windows: &Windows) -> Vec<String> {
        windows
            .rows(&Catalog::default())
            .into_iter()
            .map(|row| match row {
                Row::App { name, .. } => format!("{name}:"),
                Row::Window(row) => format!(
                    "{}{} {}{}",
                    if row.icon.is_some() { "" } else { "  " },
                    row.number,
                    row.title,
                    if row.front { " *" } else { "" }
                ),
            })
            .collect()
    }

    /// The scene `desktop` of the mock.
    fn the_mock() -> Windows {
        let mut script = window(4, "editor", "script.txt");
        script.active = true;
        windows(vec![
            window(1, "firefox", "The Harbor Museum"),
            window(2, "explorer", "Home"),
            window(3, "viewer", "harbor.jpg"),
            script,
            window(5, "terminal", "Terminal"),
            window(6, "editor", "studio-notes.txt"),
        ])
    }

    #[test]
    fn an_app_with_several_windows_has_its_name_above_them() {
        assert_eq!(
            lines(&the_mock()),
            [
                "0 The Harbor Museum",
                "1 Home",
                "2 harbor.jpg",
                "Editor:",
                "  3 script.txt *",
                "  4 studio-notes.txt",
                "5 Terminal",
            ]
        );
    }

    #[test]
    fn the_list_keeps_its_order_when_another_window_comes_to_the_front() {
        let mut windows = the_mock();
        let before = lines(&windows);
        let mut home = windows.get(2).unwrap().clone();
        home.active = true;
        windows.change(home);
        let after = lines(&windows);
        assert_eq!(after[1], "1 Home *");
        assert_eq!(after[4], "  3 script.txt", "only one window is in front");
        let plain = |lines: Vec<String>| -> Vec<String> {
            lines.iter().map(|l| l.replace(" *", "")).collect()
        };
        assert_eq!(plain(after), plain(before));
    }

    #[test]
    fn a_dialog_has_no_line_and_shows_its_window_as_the_front_one() {
        let mut dialog = window(3, "explorer", "Rename");
        dialog.parent = Some(2);
        dialog.active = true;
        dialog.attention = true;
        let windows = windows(vec![window(2, "explorer", "Home"), dialog]);
        assert_eq!(lines(&windows), ["0 Home *"]);
        let Row::Window(row) = &windows.rows(&Catalog::default())[0] else {
            panic!("a window");
        };
        assert!(row.attention, "a dialog that asks counts for its window");
    }

    #[test]
    fn a_dialog_stays_in_reach_when_its_window_is_gone() {
        let mut dialog = window(3, "explorer", "Save?");
        dialog.parent = Some(2);
        assert_eq!(lines(&windows(vec![dialog])), ["0 Save?"]);
    }

    #[test]
    fn parents_in_a_circle_do_no_harm() {
        let mut a = window(1, "x", "a");
        a.parent = Some(2);
        a.active = true;
        let mut b = window(2, "x", "b");
        b.parent = Some(1);
        let windows = windows(vec![a, b]);
        assert!(windows.front().is_some());
        assert!(windows.rows(&Catalog::default()).len() <= 1);
    }

    #[test]
    fn a_window_without_a_title_is_called_like_its_app() {
        let all = windows(vec![window(1, "org.example.Player", " \n")]);
        assert_eq!(lines(&all), ["0 Player"]);
    }

    #[test]
    fn several_displays_are_one_desktop() {
        let left = Area::new(0.0, 0.0, 100.0, 100.0);
        assert_eq!(
            left.with(Area::new(100.0, -50.0, 50.0, 100.0)),
            Area::new(0.0, -50.0, 150.0, 150.0)
        );
        assert_eq!(Area::default().with(left), left);
    }
}
