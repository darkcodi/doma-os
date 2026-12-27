//! The windows that are open.

use super::apps::{Catalog, Icon};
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
    pub pid: Option<u32>,
    /// Without its frame.
    pub area: Area,
    pub active: bool,
    pub minimized: bool,
    pub maximized: bool,
    /// The window that this dialog belongs to.
    pub parent: Option<u64>,
    /// It wants to be looked at, and hasn't been yet.
    pub attention: bool,
    /// Its app doesn't answer.
    pub silent: bool,
    /// The name of an icon that it has instead of the one of its app.
    pub icon: Option<String>,
}

/// The button of a window.
#[derive(Debug, Clone, PartialEq)]
pub struct WindowRow {
    /// `taskbar.window.<number>`, counted from 0.
    pub number: usize,
    pub id: u64,
    pub title: String,
    pub app: String,
    pub icon: Icon,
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

    /// The windows that get a button, the oldest first. Nothing moves when another window is activated.
    pub fn rows(&self, apps: &Catalog) -> Vec<WindowRow> {
        let front = self.front();
        let listed = self.all.values().filter(|w| {
            // A dialog whose window is gone would otherwise be out of reach. The taskbar's own questions belong to the
            // taskbar, which is no window.
            let alone = w
                .parent
                .is_none_or(|parent| !self.all.contains_key(&parent));
            alone && w.app != OWN
        });
        listed
            .enumerate()
            .map(|(number, window)| {
                let app = apps.of_window(&window.app);
                let own = window
                    .icon
                    .as_deref()
                    .and_then(|wanted| doma_look::icon_names().find(|icon| *icon == wanted));
                let dialogs = self.all.values().filter(|w| w.parent == Some(window.id));
                WindowRow {
                    number,
                    id: window.id,
                    title: match window.silent {
                        // As its own title says it.
                        true => format!("{} (Not responding)", title(&window.title, &app.name)),
                        false => title(&window.title, &app.name),
                    },
                    app: app.name,
                    icon: own.map_or(app.icon, Icon::look),
                    front: front == Some(window.id),
                    minimized: window.minimized,
                    attention: window.attention || dialogs.into_iter().any(|w| w.attention),
                }
            })
            .collect()
    }

    /// The app in front, by its ID.
    pub fn front_app(&self) -> Option<&str> {
        let front = self.get(self.front()?)?;
        Some(front.app.as_str())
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
            .map(|row| {
                let front = if row.front { " *" } else { "" };
                format!("{} {}{front}", row.number, row.title)
            })
            .collect()
    }

    #[test]
    fn each_window_has_a_button_that_keeps_its_place() {
        let mut script = window(4, "editor", "script.txt");
        script.active = true;
        let mut windows = windows(vec![
            window(6, "editor", "studio-notes.txt"),
            window(1, "firefox", "The Harbor Museum"),
            window(2, "explorer", "Home"),
            script,
        ]);
        let before = lines(&windows);
        assert_eq!(
            before,
            [
                "0 The Harbor Museum",
                "1 Home",
                "2 script.txt *",
                "3 studio-notes.txt",
            ]
        );
        let mut home = windows.get(2).unwrap().clone();
        home.active = true;
        windows.change(home);
        let after = lines(&windows);
        assert_eq!(
            after[1..3],
            ["1 Home *", "2 script.txt"],
            "only one is in front"
        );
        assert_eq!(after.len(), before.len());
    }

    #[test]
    fn a_dialog_has_no_button_and_shows_its_window_as_the_front_one() {
        let mut dialog = window(3, "explorer", "Rename");
        dialog.parent = Some(2);
        dialog.active = true;
        dialog.attention = true;
        let windows = windows(vec![window(2, "explorer", "Home"), dialog]);
        assert_eq!(lines(&windows), ["0 Home *"]);
        let row = &windows.rows(&Catalog::default())[0];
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
