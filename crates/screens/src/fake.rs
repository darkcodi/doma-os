//! A screen without a compositor, for tests of everything around it. It keeps windows and trees in memory, sends input
//! to [`FakeApp`]s and draws plain boxes. It is no picture of how Doma looks.

use crate::engine::app_name;
use crate::keys::{Chord, Modifier};
use crate::matching::{Control, Place, View, area_of};
use crate::picture::Picture;
use crate::programs::Ended;
use crate::protocol::{Button, Display, Node, Rect, Window};
use crate::screen::{Area, Costs, Described, Input, Program, Refusal, Screen};
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Arc;

/// The height of a tab.
const TAB: f64 = 20.0;

/// An app that lives inside the fake screen.
pub trait FakeApp {
    /// Handles one input, by changing what its windows show.
    fn event(&mut self, screen: &mut FakeScreen, window: u64, event: &Event);
}

/// Input as an app sees it.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// Buttons go to the control under the pointer. `count` is 2 for the second click of a double-click.
    Click {
        id: String,
        role: String,
        name: String,
        button: Button,
        count: u32,
        held: Vec<Modifier>,
    },
    Enter {
        id: String,
        name: String,
    },
    Drop {
        /// ID or name of what was dragged, and of what it was dropped on.
        from: String,
        to: String,
    },
    Scroll {
        dx: f64,
        dy: f64,
    },
    Keys(Chord),
    Text(String),
    Invoke {
        id: String,
        action: String,
        value: Option<String>,
    },
}

struct FakeWindow {
    window: Window,
    root: Option<Arc<Node>>,
    /// Input was sent, and the app hasn't handled it.
    behind: bool,
    drawn_at: u64,
    draws: u64,
}

/// Windows and controls without a picture of their own. See the module for what it is for.
pub struct FakeScreen {
    windows: Vec<FakeWindow>,
    displays: Vec<Display>,
    app: Option<Box<dyn FakeApp>>,
    frame: u64,
    damaged: u64,
    next: u64,
    pointer: (f64, f64),
    under_pointer: Option<(u64, String)>,
    down: Option<(u64, Control)>,
    held: Vec<Modifier>,
    last_click: Option<(u64, Control, u32)>,
    events: VecDeque<(u64, Event)>,
    refusal: Option<Refusal>,
    environment: Vec<(String, String)>,
    /// What has been sent, for tests to look at.
    pub sent: Vec<Input>,
    /// Apps never answer.
    pub hangs: bool,
    /// Input is handled the moment it is sent, not when [`FakeScreen::react`] is called.
    pub prompt: bool,
    pub taken: bool,
    pub paused: bool,
    pub look_loaded: u32,
    /// Opens a window for each program started with `run`.
    pub opens: Option<fn(&mut FakeScreen, &str, u32)>,
}

impl Default for FakeScreen {
    fn default() -> FakeScreen {
        FakeScreen {
            windows: Vec::new(),
            displays: vec![Display::default()],
            app: None,
            frame: 1,
            damaged: 0,
            next: 1,
            pointer: (0.0, 0.0),
            under_pointer: None,
            down: None,
            held: Vec::new(),
            last_click: None,
            events: VecDeque::new(),
            refusal: None,
            environment: Vec::new(),
            sent: Vec::new(),
            hangs: false,
            prompt: true,
            taken: false,
            paused: false,
            look_loaded: 0,
            opens: None,
        }
    }
}

/// A control with what most tests need.
pub fn control(id: &str, role: &str, name: &str, x: f64, y: f64, width: f64, height: f64) -> Node {
    Node {
        id: id.into(),
        role: role.into(),
        name: name.into(),
        bounds: Rect {
            x,
            y,
            width,
            height,
        },
        ..Node::default()
    }
}

/// A folder in the given row of a window.
pub fn folder(name: &str, row: u32) -> Node {
    Node {
        actions: vec!["click".into(), "show-context-menu".into()],
        ..control("", "folder", name, 0.0, f64::from(row) * 24.0, 300.0, 24.0)
    }
}

impl FakeScreen {
    /// A screen with these displays instead of the usual one.
    pub fn with_displays(displays: Vec<Display>) -> FakeScreen {
        FakeScreen {
            displays,
            ..FakeScreen::default()
        }
    }

    /// The app that gets all input. There is one for the whole screen.
    pub fn set_app(&mut self, app: impl FakeApp + 'static) {
        self.app = Some(Box::new(app));
    }

    /// What programs started with `run` get, for [`Screen::environment`].
    pub fn set_environment(&mut self, environment: Vec<(String, String)>) {
        self.environment = environment;
    }

    /// Opens a window in front. Without controls, it is a third-party app that describes nothing.
    pub fn open(
        &mut self,
        app: &str,
        title: &str,
        (x, y, width, height): (f64, f64, f64, f64),
        controls: Option<Vec<Node>>,
    ) -> u64 {
        let id = self.next;
        self.next += 1;
        let bounds = Rect {
            x,
            y,
            width,
            height,
        };
        let root = controls.map(|children| {
            Arc::new(Node {
                id: format!("window.{app}"),
                role: "window".into(),
                name: title.into(),
                bounds: Rect {
                    x: 0.0,
                    y: 0.0,
                    width,
                    height,
                },
                children,
                ..Node::default()
            })
        });
        let window = Window {
            id,
            app: app.into(),
            title: title.into(),
            bounds,
            title_bar: Rect {
                x,
                y: y - TAB,
                width: (title.len() as f64 * 8.0 + 24.0).min(width),
                height: TAB,
            },
            active: true,
            visible: true,
            pid: None,
            has_tree: root.is_some(),
            parent: None,
            minimized: false,
            maximized: false,
            attention: false,
            icon: None,
        };
        self.windows.insert(
            0,
            FakeWindow {
                window,
                root,
                behind: false,
                drawn_at: 0,
                draws: 0,
            },
        );
        self.activate(id);
        self.draw(id);
        id
    }

    /// Closes a window. The one behind it becomes active.
    pub fn close(&mut self, id: u64) {
        self.windows.retain(|w| w.window.id != id);
        if let Some(next) = self.windows.first().map(|w| w.window.id) {
            self.activate(next);
        }
        self.frame += 1;
    }

    /// Brings a window to the front.
    pub fn activate(&mut self, id: u64) {
        let Some(at) = self.windows.iter().position(|w| w.window.id == id) else {
            return;
        };
        let window = self.windows.remove(at);
        self.windows.insert(0, window);
        for w in &mut self.windows {
            w.window.active = w.window.id == id;
        }
        self.frame += 1;
    }

    /// Changes what a window shows and says.
    pub fn edit(&mut self, id: u64, change: impl FnOnce(&mut Node)) {
        if let Some(root) = self.window_mut(id).and_then(|w| w.root.as_mut()) {
            change(Arc::make_mut(root));
        }
        self.draw(id);
    }

    /// Changes a window itself: its place, its process, whether it can be seen.
    pub fn change_window(&mut self, id: u64, change: impl FnOnce(&mut Window)) {
        if let Some(window) = self.window_mut(id) {
            change(&mut window.window);
        }
        self.draw(id);
    }

    /// What a window says it holds.
    pub fn root(&self, id: u64) -> Option<&Node> {
        self.windows
            .iter()
            .find(|w| w.window.id == id)?
            .root
            .as_deref()
    }

    fn window_mut(&mut self, id: u64) -> Option<&mut FakeWindow> {
        self.windows.iter_mut().find(|w| w.window.id == id)
    }

    /// Draws a window anew.
    pub fn draw(&mut self, id: u64) {
        self.frame += 1;
        let frame = self.frame;
        if let Some(window) = self.window_mut(id) {
            window.drawn_at = frame;
            window.draws += 1;
            let area = window.window.bounds;
            self.damaged += (area.width * area.height) as u64;
        }
        // The pointer stays where it is, and something else may be under it now.
        self.under_pointer = self.whats_under_pointer();
    }

    fn whats_under_pointer(&self) -> Option<(u64, String)> {
        let (window, control) = self.control_at(self.pointer.0, self.pointer.1)?;
        Some((window, format!("{}/{}", control.node.id, control.node.name)))
    }

    /// Lets apps handle the input they were sent. `false`: there was nothing to do.
    pub fn react(&mut self) -> bool {
        if self.hangs {
            return false;
        }
        let mut anything = false;
        while let Some((window, event)) = self.events.pop_front() {
            anything = true;
            // The app is taken out while it runs, because it gets the screen to work on.
            if let Some(mut app) = self.app.take() {
                app.event(self, window, &event);
                self.app.get_or_insert(app);
            }
        }
        for window in &mut self.windows {
            anything |= std::mem::take(&mut window.behind);
        }
        anything
    }

    /// Whether [`FakeScreen::react`] has anything to do.
    pub fn has_work(&self) -> bool {
        !self.hangs && (!self.events.is_empty() || self.windows.iter().any(|w| w.behind))
    }

    /// The app refuses the last thing it was asked to do.
    pub fn refuse(&mut self, refusal: Refusal) {
        self.refusal = Some(refusal);
    }

    fn tell(&mut self, window: u64, event: Event) {
        self.events.push_back((window, event));
        if let Some(window) = self.window_mut(window) {
            window.behind = true;
        }
        if self.prompt {
            self.react();
        }
    }

    fn control_at(&self, x: f64, y: f64) -> Option<(u64, Control)> {
        let id = self.window_at(x, y)?;
        let view = View::of(self);
        let seen = view.window(id)?;
        let found = seen.hit(x - seen.window.bounds.x, y - seen.window.bounds.y);
        let control = found.map_or_else(
            || seen.itself(),
            |(place, node)| Control {
                window: seen.window.clone(),
                place,
                node: node.alone(),
            },
        );
        Some((id, control))
    }

    fn release(&mut self, button: Button) {
        let (x, y) = self.pointer;
        let Some((window, pressed)) = self.down.take() else {
            return;
        };
        let Some((over, control)) = self.control_at(x, y) else {
            return;
        };
        let name = |c: &Control| {
            if c.node.id.is_empty() {
                c.node.name.clone()
            } else {
                c.node.id.clone()
            }
        };
        if over != window || control.place != pressed.place {
            let (from, to) = (name(&pressed), name(&control));
            self.last_click = None;
            self.tell(window, Event::Drop { from, to });
            return;
        }
        let count = match &self.last_click {
            Some((w, c, n)) if *w == window && c.place == control.place => n + 1,
            _ => 1,
        };
        self.last_click = Some((window, control.clone(), count));
        if matches!(control.place, Place::Around(_)) {
            return;
        }
        self.tell(
            window,
            Event::Click {
                id: control.node.id,
                role: control.node.role,
                name: control.node.name,
                button,
                count,
                held: self.held.clone(),
            },
        );
    }
}

impl Screen for FakeScreen {
    fn windows(&self) -> Vec<Window> {
        self.windows.iter().map(|w| w.window.clone()).collect()
    }

    fn describe(&self, window: u64) -> Described {
        let Some(window) = self.windows.iter().find(|w| w.window.id == window) else {
            return Described::Nothing;
        };
        match &window.root {
            None => Described::Nothing,
            Some(root) if window.behind => Described::Before(Arc::clone(root)),
            Some(root) => Described::Now(Arc::clone(root)),
        }
    }

    fn window_at(&self, x: f64, y: f64) -> Option<u64> {
        let hit = |w: &&FakeWindow| {
            let window = &w.window;
            let mut inside = window.bounds.contains(x, y) || window.title_bar.contains(x, y);
            if let Some(root) = &w.root {
                // Menus reach beyond the edge of their window.
                root.walk(&mut |_, node| {
                    inside |= node.role == "menu"
                        && node
                            .bounds
                            .moved(window.bounds.x, window.bounds.y)
                            .contains(x, y);
                });
            }
            window.visible && inside
        };
        self.windows.iter().find(hit).map(|w| w.window.id)
    }

    fn answered(&self) -> bool {
        self.events.is_empty() && self.windows.iter().all(|w| !w.behind)
    }

    fn refusal(&mut self) -> Option<Refusal> {
        self.refusal.take()
    }

    fn frame(&self) -> u64 {
        self.frame
    }

    fn drawn_at(&self, window: u64) -> u64 {
        self.windows
            .iter()
            .find(|w| w.window.id == window)
            .map_or(0, |w| w.drawn_at)
    }

    fn displays(&self) -> Vec<Display> {
        self.displays.clone()
    }

    fn input(&mut self, input: &Input) -> Result<(), Refusal> {
        self.sent.push(input.clone());
        match input {
            Input::Move { x, y } => {
                self.pointer = (*x, *y);
                let now = self.whats_under_pointer();
                if now != self.under_pointer {
                    self.under_pointer = now;
                    if let Some((window, control)) = self.control_at(*x, *y) {
                        self.tell(
                            window,
                            Event::Enter {
                                id: control.node.id,
                                name: control.node.name,
                            },
                        );
                    }
                }
            }
            Input::Press { .. } => {
                self.down = self.control_at(self.pointer.0, self.pointer.1);
                if let Some((window, _)) = &self.down {
                    let window = *window;
                    if self.windows.first().is_none_or(|w| w.window.id != window) {
                        self.activate(window);
                    }
                }
            }
            Input::Release { button } => self.release(*button),
            Input::Scroll { dx, dy } => {
                if let Some(window) = self.window_at(self.pointer.0, self.pointer.1) {
                    self.tell(window, Event::Scroll { dx: *dx, dy: *dy });
                }
            }
            Input::Keys { chord } => {
                if let Some(window) = self.windows.first().map(|w| w.window.id) {
                    self.tell(window, Event::Keys(chord.clone()));
                }
            }
            Input::Text { text } => {
                if text.contains('\u{0}') {
                    return Err(Refusal::unsupported(
                        "No key of this keyboard types that character.",
                    ));
                }
                if let Some(window) = self.windows.first().map(|w| w.window.id) {
                    self.tell(window, Event::Text(text.clone()));
                }
            }
            Input::Hold { keys } => self.held.clone_from(keys),
            Input::LetGo => {
                self.held.clear();
                self.down = None;
            }
        }
        Ok(())
    }

    fn invoke(
        &mut self,
        control: &Control,
        action: &str,
        value: Option<&str>,
    ) -> Result<(), Refusal> {
        self.tell(
            control.window.id,
            Event::Invoke {
                id: control.node.id.clone(),
                action: action.into(),
                value: value.map(str::to_owned),
            },
        );
        Ok(())
    }

    fn picture(&mut self, area: Area) -> Result<Picture, Refusal> {
        let whole = self
            .displays
            .iter()
            .map(area_of)
            .reduce(|a, b| a.union(&b))
            .unwrap_or_default();
        let scale = self.displays.first().map_or(1.0, |d| d.scale);
        let (shown, only) = match area {
            Area::Screen => (whole, None),
            Area::Region(region) => (region, None),
            Area::Window(id) | Area::WindowRegion(id, _) => {
                let window = self
                    .windows
                    .iter()
                    .find(|w| w.window.id == id)
                    .ok_or_else(|| Refusal::refused("The window is gone."))?;
                let bounds = window.window.bounds;
                match area {
                    Area::WindowRegion(_, region) => (region.moved(bounds.x, bounds.y), Some(id)),
                    _ => (bounds.union(&window.window.title_bar), Some(id)),
                }
            }
        };
        let (width, height) = ((shown.width * scale) as u32, (shown.height * scale) as u32);
        let mut picture = Picture::filled(width, height, [221, 221, 221, 255]);
        let mut paint = |area: Rect, color: [u8; 4]| {
            let left = ((area.x - shown.x) * scale).clamp(0.0, f64::from(width)) as usize;
            let right = ((area.x + area.width - shown.x) * scale).clamp(0.0, f64::from(width));
            let top = ((area.y - shown.y) * scale).clamp(0.0, f64::from(height)) as usize;
            let bottom = ((area.y + area.height - shown.y) * scale).clamp(0.0, f64::from(height));
            for y in top..bottom as usize {
                let row = y * width as usize;
                let line = &mut picture.pixels[(row + left) * 4..(row + right as usize) * 4];
                for pixel in line.as_chunks_mut::<4>().0 {
                    *pixel = color;
                }
            }
        };
        for window in self.windows.iter().rev() {
            if !window.window.visible || only.is_some_and(|id| id != window.window.id) {
                continue;
            }
            let bounds = window.window.bounds;
            paint(window.window.title_bar, [170, 170, 170, 255]);
            paint(bounds, [255, 255, 255, 255]);
            if let Some(root) = &window.root {
                root.walk(&mut |path, node| {
                    if path.is_empty() {
                        return;
                    }
                    // The color says what is there, so that every change of the tree shows.
                    let mut sum = 0u32;
                    for byte in format!("{:?}", node.alone()).bytes() {
                        sum = sum.wrapping_mul(31).wrapping_add(u32::from(byte));
                    }
                    let [a, b, c, _] = sum.to_le_bytes();
                    paint(
                        node.bounds.moved(bounds.x, bounds.y),
                        [128 | a, 128 | b, 128 | c, 255],
                    );
                });
            }
        }
        Ok(picture)
    }

    fn set_displays(&mut self, displays: &[Display]) -> Result<(), Refusal> {
        self.displays = displays.to_vec();
        self.frame += 1;
        Ok(())
    }

    fn reload_look(&mut self) -> Result<(), Refusal> {
        self.look_loaded += 1;
        self.frame += 1;
        Ok(())
    }

    fn costs(&self) -> Costs {
        let mut programs = vec![Program {
            pid: std::process::id(),
            name: "fake-screen".into(),
            frames: self.frame,
            ..Program::default()
        }];
        for window in &self.windows {
            if let Some(pid) = window.window.pid {
                match programs.iter_mut().find(|p| p.pid == pid) {
                    Some(program) => program.frames += window.draws,
                    None => programs.push(Program {
                        pid,
                        name: window.window.app.clone(),
                        frames: window.draws,
                        ..Program::default()
                    }),
                }
            }
        }
        Costs {
            frames: self.frame,
            damaged_pixels: self.damaged,
            programs,
        }
    }

    fn environment(&self) -> Vec<(String, String)> {
        self.environment.clone()
    }

    fn started(&mut self, pid: u32, command: &[String]) {
        if let (Some(open), Some(name)) = (self.opens, command.first()) {
            open(self, &app_name(name), pid);
        }
    }

    fn ended(&mut self, ended: &Ended) {
        let gone: Vec<u64> = self
            .windows
            .iter()
            .filter(|w| w.window.pid == Some(ended.pid))
            .map(|w| w.window.id)
            .collect();
        for id in gone {
            self.close(id);
        }
    }

    fn taken_over(&mut self, taken: bool) {
        self.taken = taken;
    }

    fn paused(&mut self, paused: bool) {
        self.paused = paused;
    }
}

/// Just enough of Explorer to keep a folder: a window for each folder, a menu, and the rule in the profile.
/// Its rules about folders are its own, so that a case also tests the test.
pub struct FakeFiles {
    home: PathBuf,
    profile: PathBuf,
    bug: Option<String>,
    pid: Option<u32>,
}

/// The status a folder has in tests.
fn state(rules: &[String], folder: &str) -> &'static str {
    if rules.iter().any(|rule| rule == folder) {
        return "persistent";
    }
    let below = |rule: &String| {
        folder
            .strip_prefix(rule.as_str())
            .is_some_and(|r| r.starts_with('/'))
    };
    if rules.iter().any(below) {
        "inherited"
    } else {
        "temporary"
    }
}

impl FakeFiles {
    /// `bug` breaks it on purpose: `forgets-inherited`, `second-rule` or `crash`.
    pub fn new(home: PathBuf, profile: PathBuf, bug: Option<String>) -> FakeFiles {
        FakeFiles {
            home,
            profile,
            bug,
            pid: None,
        }
    }

    fn has_bug(&self, name: &str) -> bool {
        self.bug.as_deref() == Some(name)
    }

    /// Opens the window of a folder such as `~/Sample`.
    pub fn open(&mut self, screen: &mut FakeScreen, folder: &str, pid: Option<u32>) -> u64 {
        self.pid = pid.or(self.pid);
        let title = match folder.rsplit_once('/') {
            Some((_, name)) => name,
            None => "Home",
        };
        let old = View::of(screen)
            .windows
            .iter()
            .find(|w| {
                w.tree
                    .as_ref()
                    .is_some_and(|t| t.value.as_deref() == Some(folder))
            })
            .map(|w| w.window.id);
        if let Some(id) = old {
            screen.activate(id);
            return id;
        }
        let nth = screen.windows().len() as f64;
        let place = (120.0 + nth * 340.0, 100.0 + nth * 30.0, 320.0, 300.0);
        let id = screen.open("explorer", title, place, Some(Vec::new()));
        let pid = self.pid;
        screen.change_window(id, |w| w.pid = pid);
        screen.edit(id, |root| root.value = Some(folder.into()));
        self.show(screen, id, None, false);
        id
    }

    fn rules(&self) -> Vec<String> {
        let text = std::fs::read_to_string(self.profile.join("doma.toml")).unwrap_or_default();
        let table: toml::Table = text.parse().unwrap_or_default();
        let folders = table.get("keep").and_then(|k| k.get("folders"));
        folders
            .and_then(toml::Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|f| f.as_str().map(str::to_owned))
            .collect()
    }

    fn state(&self, folder: &str) -> &'static str {
        match state(&self.rules(), folder) {
            "inherited" if self.has_bug("forgets-inherited") => "temporary",
            state => state,
        }
    }

    fn show(&self, screen: &mut FakeScreen, window: u64, selected: Option<&str>, menu: bool) {
        let Some(place) = screen.root(window).and_then(|r| r.value.clone()) else {
            return;
        };
        let mut names: Vec<String> = std::fs::read_dir(self.on_disk(&place))
            .into_iter()
            .flatten()
            .flatten()
            .filter(|entry| entry.file_type().is_ok_and(|t| t.is_dir()))
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| !name.starts_with('.'))
            .collect();
        names.sort();
        let mut list = control("explorer.list", "list", "", 0.0, 0.0, 320.0, 260.0);
        for (row, name) in (0..).zip(&names) {
            list.children.push(Node {
                selected: selected == Some(name),
                ..folder(name, row)
            });
        }
        let shown = selected.map_or(place.clone(), |name| format!("{place}/{name}"));
        let mut children = vec![
            list,
            Node {
                value: Some(self.state(&shown).into()),
                key: Some("keep.folders".into()),
                source: Some("apps/explorer/src/view.rs:1".into()),
                ..control(
                    "explorer.persistence",
                    "status",
                    "",
                    0.0,
                    270.0,
                    320.0,
                    20.0,
                )
            },
        ];
        if menu {
            let row = selected
                .and_then(|name| names.iter().position(|n| n == name))
                .unwrap_or(0) as f64;
            let mut menu = control(
                "explorer.menu",
                "menu",
                "",
                40.0,
                row * 24.0 + 12.0,
                200.0,
                24.0,
            );
            let kept = self.state(&shown) == "persistent";
            let (id, name) = if kept {
                ("explorer.stop-keeping", "Stop keeping")
            } else {
                ("explorer.keep-after-restart", "Keep after restart")
            };
            menu.children = vec![Node {
                actions: vec!["click".into()],
                ..control(id, "menu-item", name, 40.0, row * 24.0 + 12.0, 200.0, 24.0)
            }];
            children.push(menu);
        }
        screen.edit(window, |root| root.children = children);
    }

    fn on_disk(&self, folder: &str) -> PathBuf {
        match folder.strip_prefix("~/") {
            Some(rest) => self.home.join(rest),
            None => self.home.clone(),
        }
    }

    /// Adds or removes one line, as the real service does.
    fn write(&self, folder: &str, keep: bool) {
        let path = self.profile.join("doma.toml");
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        let line = format!("  \"{folder}\",\n");
        let new = if !keep {
            text.replace(&line, "")
        } else if let Some(at) = text.find("folders = [\n") {
            let at = at + "folders = [\n".len();
            let end = text[at..].find(']').map_or(text.len(), |end| at + end);
            format!("{}{line}{}", &text[..end], &text[end..])
        } else {
            format!("{text}\n[keep]\nfolders = [\n{line}]\n")
        };
        let next = self.profile.join(".doma.toml.new");
        if std::fs::write(&next, new).is_ok() {
            let _ = std::fs::rename(next, path);
        }
    }

    fn refresh(&self, screen: &mut FakeScreen) {
        for window in screen.windows() {
            if window.app == "explorer" {
                let selected = selected(screen, window.id);
                self.show(screen, window.id, selected.as_deref(), false);
            }
        }
    }
}

fn selected(screen: &FakeScreen, window: u64) -> Option<String> {
    let mut found = None;
    screen.root(window)?.walk(&mut |_, node| {
        if node.selected {
            found = Some(node.name.clone());
        }
    });
    found
}

impl FakeApp for FakeFiles {
    fn event(&mut self, screen: &mut FakeScreen, window: u64, event: &Event) {
        let Some(place) = screen.root(window).and_then(|r| r.value.clone()) else {
            return;
        };
        let current = selected(screen, window);
        let folder = current
            .as_ref()
            .map_or(place.clone(), |name| format!("{place}/{name}"));
        match event {
            Event::Click {
                role,
                name,
                button: Button::Left,
                count: 2,
                ..
            } if role == "folder" => {
                self.open(screen, &format!("{place}/{name}"), None);
            }
            Event::Click {
                role, name, button, ..
            } if role == "folder" => {
                self.show(screen, window, Some(name), *button == Button::Right);
            }
            Event::Click { id, .. } if id == "explorer.keep-after-restart" => {
                if self.has_bug("crash") {
                    if let Some(pid) = self
                        .pid
                        .and_then(|p| rustix::process::Pid::from_raw(p.cast_signed()))
                    {
                        let _ = rustix::process::kill_process(pid, rustix::process::Signal::SEGV);
                    }
                    return;
                }
                if state(&self.rules(), &folder) == "temporary" || self.has_bug("second-rule") {
                    self.write(&folder, true);
                }
                self.refresh(screen);
            }
            Event::Click { id, .. } if id == "explorer.stop-keeping" => {
                self.write(&folder, false);
                self.refresh(screen);
            }
            Event::Click { id, .. } if id != "explorer.menu" => {
                self.show(screen, window, None, false);
            }
            Event::Keys(chord) if chord.to_string() == "Esc" => {
                self.show(screen, window, current.as_deref(), false);
            }
            _ => {}
        }
    }
}
