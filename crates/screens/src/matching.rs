//! Finds the one control a step means. A target that fits several controls, or none, is refused with the ones that
//! came close, and never guessed.

use crate::error::listed;
use crate::protocol::{Display, Node, Rect, Target, Until, Window};
use crate::screen::{Code, Described, Screen};
use crate::tree::{Path, changed_controls, same_alone};
use std::sync::Arc;

/// Roles that open above the rest of their window and may reach beyond its edge.
const FLOATING: &[&str] = &["menu", "tooltip", "dialog", "alert-dialog", "list-box"];
/// Roles that only hold others and show nothing themselves.
const HOLDERS: &[&str] = &["", "unknown", "generic-container", "group"];

/// Every window and its controls at one moment.
#[derive(Debug, Clone)]
pub struct View {
    pub frame: u64,
    pub windows: Vec<Seen>,
}

/// One window and everything in it.
#[derive(Debug, Clone)]
pub struct Seen {
    pub window: Window,
    /// The window itself, as a control. The app's own root stands in for it if that is a window too.
    pub own: Node,
    /// What the compositor draws around it.
    pub around: Vec<Node>,
    pub tree: Option<Arc<Node>>,
    /// The app has been sent input, or has drawn, since it described itself.
    pub outdated: bool,
    pub drawn_at: u64,
}

/// One control in one window.
#[derive(Debug, Clone, PartialEq)]
pub struct Control {
    pub window: Window,
    pub place: Place,
    /// Without the controls inside it.
    pub node: Node,
}

/// Where in a window a control is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Place {
    /// The window as a whole.
    Window,
    /// Drawn by the compositor, such as the tab.
    Around(usize),
    /// In the tree of its app.
    Tree(Path),
}

/// Why a target means no single control.
#[derive(Debug, Clone, PartialEq)]
pub struct Miss {
    pub code: Code,
    pub message: String,
    pub near: Vec<Node>,
    /// The part of the screen worth looking at.
    pub area: Option<Rect>,
    /// The app that was asked for, if it is known.
    pub app: Option<String>,
}

impl Miss {
    fn new(code: Code, message: String) -> Miss {
        Miss {
            code,
            message,
            near: Vec::new(),
            area: None,
            app: None,
        }
    }
}

impl Seen {
    /// Whether `desktop@DP-1` means this one.
    fn is_on_a_display(&self, name: &str) -> bool {
        let named = name.rsplit_once('@');
        named.is_some_and(|(app, display)| {
            self.window.app == app && self.window.display.as_deref() == Some(display)
        })
    }
}

impl View {
    /// Asks the screen for everything it knows right now.
    pub fn of(screen: &(impl Screen + ?Sized)) -> View {
        let windows = screen
            .windows()
            .into_iter()
            .map(|window| {
                let (tree, outdated) = match screen.describe(window.id) {
                    Described::Nothing => (None, false),
                    Described::Now(tree) => (Some(tree), false),
                    Described::Before(tree) => (Some(tree), true),
                };
                Seen {
                    own: Node {
                        id: format!("window.{}", window.app),
                        role: "window".into(),
                        name: window.title.clone(),
                        bounds: Rect {
                            x: 0.0,
                            y: 0.0,
                            ..window.bounds
                        },
                        focused: window.active,
                        actions: vec!["click".into()],
                        ..Node::default()
                    },
                    around: screen.frame_controls(&window),
                    drawn_at: screen.drawn_at(window.id),
                    tree,
                    outdated,
                    window,
                }
            })
            .collect();
        View {
            frame: screen.frame(),
            windows,
        }
    }

    /// The window with this number.
    pub fn window(&self, id: u64) -> Option<&Seen> {
        self.windows.iter().find(|w| w.window.id == id)
    }

    /// The window a target is looked for in: the one it names, that of the app its ID begins with, or the active one.
    /// None if nothing is open.
    pub fn scope(&self, target: &Target) -> Result<Vec<&Seen>, Miss> {
        if let Some(name) = &target.window {
            return self.named(name).map(|w| vec![w]);
        }
        // `explorer.persistence` belongs to the active window of Explorer, `window.explorer.title` too.
        if let Some(app) = target.id.as_deref().and_then(|id| self.app_of(id)) {
            return self.named(app).map(|w| vec![w]);
        }
        // Everything else would be ambiguous once a second window is open.
        let visible = || self.windows.iter().filter(|w| w.window.visible);
        Ok(visible()
            .find(|w| w.window.active)
            .or_else(|| visible().next())
            .into_iter()
            .collect())
    }

    /// The app an ID starts with, if it has a window.
    fn app_of<'a>(&self, id: &'a str) -> Option<&'a str> {
        let mut parts = id.split('.');
        let first = parts.next()?;
        let app = if first == "window" {
            parts.next()?
        } else {
            first
        };
        self.windows
            .iter()
            .any(|w| w.window.app == app)
            .then_some(app)
    }

    /// `explorer` is the active window of Explorer, `desktop@DP-1` the wallpaper on this display, and `#7` the window with this
    /// number.
    pub fn named(&self, name: &str) -> Result<&Seen, Miss> {
        if let Some(number) = name.strip_prefix('#').and_then(|n| n.parse().ok()) {
            return self.window(number).ok_or_else(|| {
                Miss::new(
                    Code::Stale,
                    format!("There is no window #{number} any more. {}", self.open_now()),
                )
            });
        }
        // The most recently active comes first, so an app in the background has an active window as well.
        self.windows
            .iter()
            .filter(|w| w.window.app == name || w.is_on_a_display(name))
            .min_by_key(|w| !w.window.active)
            .map_or_else(
                || {
                    let mut miss = Miss::new(
                        Code::NotFound,
                        format!("\"{name}\" has no window. {}", self.open_now()),
                    );
                    miss.app = Some(name.to_owned());
                    Err(miss)
                },
                Ok,
            )
    }

    fn open_now(&self) -> String {
        if self.windows.is_empty() {
            return "No window is open.".into();
        }
        let names: Vec<_> = self.windows.iter().map(|w| title(&w.window)).collect();
        format!("Open now: {}.", listed(&names))
    }

    /// The one control this target means.
    pub fn find(&self, target: &Target) -> Result<Control, Miss> {
        let scope = self.scope(target)?;
        let app = match scope.as_slice() {
            [only] => Some(only.window.app.clone()),
            _ => None,
        };
        let only_window = target.id.is_none() && target.role.is_none() && target.name.is_none();
        let mut found: Vec<Control> = Vec::new();
        if only_window {
            if let [seen] = scope.as_slice()
                && target.window.is_some()
            {
                found.push(seen.itself());
            }
        } else {
            for seen in &scope {
                seen.collect(target, &mut found);
            }
        }
        if let Some((x, y)) = target.at {
            found.retain(|c| c.on_screen().contains(x, y));
        }
        match found.len() {
            1 => {}
            0 => {
                let mut miss = self.not_found(target, &scope);
                miss.app = app;
                return Err(miss);
            }
            n => {
                let mut miss = Miss::new(
                    Code::Ambiguous,
                    format!(
                        "{n} controls match {}: {}. Add the window, or something else that tells them apart.",
                        wording(target),
                        listed(&found.iter().map(Control::title).collect::<Vec<_>>())
                    ),
                );
                miss.area = found
                    .iter()
                    .map(Control::on_screen)
                    .reduce(|a, b| a.union(&b));
                miss.near = found.into_iter().map(|c| c.node).collect();
                miss.app = app;
                return Err(miss);
            }
        }
        // There is exactly one.
        let control = found.remove(0);
        if let Some(seen) = target.seen
            && let Some(window) = self.window(control.window.id)
            && window.drawn_at > seen
        {
            return Err(Miss {
                area: Some(control.on_screen()),
                near: vec![control.node.clone()],
                app: Some(control.window.app.clone()),
                ..Miss::new(
                    Code::Stale,
                    format!(
                        "{} has drawn again since frame {seen}, in frame {}. Look at it once more.",
                        title(&control.window),
                        window.drawn_at
                    ),
                )
            });
        }
        Ok(control)
    }

    fn not_found(&self, target: &Target, scope: &[&Seen]) -> Miss {
        let mut close: Vec<(f64, Node)> = Vec::new();
        for seen in scope {
            seen.each(&mut |place, node| {
                let likeness = likeness(target, node);
                if likeness > 0.75 && place != Place::Window {
                    close.push((likeness, node.alone()));
                }
            });
        }
        close.sort_by(|a, b| b.0.total_cmp(&a.0));
        close.truncate(10);
        let place = match scope {
            [only] => format!(" in {}", title(&only.window)),
            [] => " on this screen, because no window is open".into(),
            _ => " on this screen".into(),
        };
        // The same control in another window is what people trip over most.
        let elsewhere: Vec<String> = self
            .windows
            .iter()
            .filter(|w| !scope.iter().any(|s| s.window.id == w.window.id))
            .filter(|w| {
                let mut found = Vec::new();
                w.collect(target, &mut found);
                !found.is_empty()
            })
            .map(|w| title(&w.window))
            .collect();
        let hint = if !elsewhere.is_empty() {
            format!(" It is in {}. Name that window.", listed(&elsewhere))
        } else if let Some((_, node)) = close.first() {
            format!(" The closest is {}.", node.title())
        } else {
            String::new()
        };
        Miss {
            near: close.into_iter().map(|(_, node)| node).collect(),
            area: match scope {
                [only] => Some(only.window.bounds.union(&only.window.title_bar)),
                _ => None,
            },
            ..Miss::new(
                Code::NotFound,
                format!("There is no {}{place}.{hint}", wording(target)),
            )
        }
    }

    /// Every control that is new or different since `before`. A new window counts as one.
    pub fn changed_since(&self, before: &View) -> Vec<Node> {
        let mut changed = Vec::new();
        for now in &self.windows {
            let Some(then) = before.window(now.window.id) else {
                changed.push(now.itself().node);
                continue;
            };
            let (own, old) = (now.itself().node, then.itself().node);
            // The app's root is part of its tree and is compared there.
            if now.root_is_window().is_none() && !same_alone(&own, &old) {
                changed.push(own);
            }
            for (i, node) in now.around.iter().enumerate() {
                if !then.around.get(i).is_some_and(|old| same_alone(old, node)) {
                    changed.push(node.alone());
                }
            }
            match (&then.tree, &now.tree) {
                (Some(old), Some(new)) if !Arc::ptr_eq(old, new) => {
                    changed.extend(changed_controls(old, new));
                }
                (None, Some(new)) => new.walk(&mut |_, node| changed.push(node.alone())),
                _ => {}
            }
        }
        changed
    }

    /// The whole screen as one tree: a window with its controls for each window.
    pub fn whole(&self, displays: &[Display]) -> Node {
        Node {
            role: "screen".into(),
            bounds: displays
                .iter()
                .map(area_of)
                .reduce(|a, b| a.union(&b))
                .unwrap_or_default(),
            children: self.windows.iter().map(Seen::whole).collect(),
            ..Node::default()
        }
    }
}

/// The part of the screen a display shows, in logical pixels.
pub fn area_of(display: &Display) -> Rect {
    let (width, height) = if matches!(display.rotation, 90 | 270) {
        (display.height, display.width)
    } else {
        (display.width, display.height)
    };
    Rect {
        x: f64::from(display.x),
        y: f64::from(display.y),
        width: f64::from(width) / display.scale,
        height: f64::from(height) / display.scale,
    }
}

impl Seen {
    fn root_is_window(&self) -> Option<&Arc<Node>> {
        self.tree.as_ref().filter(|root| root.role == "window")
    }

    /// The window as a control.
    pub fn itself(&self) -> Control {
        let (place, node) = match self.root_is_window() {
            Some(root) => (Place::Tree(Vec::new()), root.alone()),
            None => (Place::Window, self.own.clone()),
        };
        Control {
            window: self.window.clone(),
            place,
            node,
        }
    }

    /// Everything in this window as one tree.
    pub fn whole(&self) -> Node {
        let mut whole = match self.root_is_window() {
            Some(root) => root.as_ref().clone(),
            None => {
                let mut own = self.own.clone();
                own.children.extend(self.tree.as_deref().cloned());
                own
            }
        };
        whole.children.splice(0..0, self.around.iter().cloned());
        whole
    }

    fn each<'a>(&'a self, visit: &mut impl FnMut(Place, &'a Node)) {
        if self.root_is_window().is_none() {
            visit(Place::Window, &self.own);
        }
        for (i, node) in self.around.iter().enumerate() {
            visit(Place::Around(i), node);
        }
        if let Some(tree) = &self.tree {
            tree.walk(&mut |path, node| visit(Place::Tree(path.to_vec()), node));
        }
    }

    fn collect(&self, target: &Target, found: &mut Vec<Control>) {
        let first = found.len();
        self.each(&mut |place, node| {
            if !fits(target, node) {
                return;
            }
            // The text inside a button has the button's name. It is the same control.
            if node.role == "label"
                && let Place::Tree(path) = &place
                && let Some((_, parent)) = path.split_last()
                && found[first..]
                    .iter()
                    .any(|c| c.place == Place::Tree(parent.to_vec()))
            {
                return;
            }
            found.push(Control {
                window: self.window.clone(),
                place,
                node: node.alone(),
            });
        });
    }

    /// The part of a control that nothing in its own window cuts off, from the window's corner.
    pub fn visible_part(&self, place: &Place) -> Rect {
        match place {
            Place::Window => self.own.bounds,
            Place::Around(i) => self.around.get(*i).map(|n| n.bounds).unwrap_or_default(),
            Place::Tree(path) => {
                let Some(root) = &self.tree else {
                    return Rect::default();
                };
                let mut part = root.at(path).map(|n| n.bounds).unwrap_or_default();
                let mut floating = false;
                for depth in (0..=path.len()).rev() {
                    let Some(node) = root.at(&path[..depth]) else {
                        return Rect::default();
                    };
                    if node.role == "scroll-view" && depth < path.len() && !floating {
                        part = part.intersection(&node.bounds);
                    }
                    floating |= FLOATING.contains(&node.role.as_str());
                }
                if !floating {
                    part = part.intersection(&self.own.bounds);
                }
                part
            }
        }
    }

    /// The control a click at this point of the window would reach: the last one drawn there.
    pub fn hit(&self, x: f64, y: f64) -> Option<(Place, &Node)> {
        let mut hit = None;
        let mut hit_floats = false;
        if let Some(root) = &self.tree {
            root.walk(&mut |path, node| {
                let shows = !HOLDERS.contains(&node.role.as_str()) || !node.actions.is_empty();
                if !shows || !node.bounds.contains(x, y) {
                    return;
                }
                let place = Place::Tree(path.to_vec());
                if !self.visible_part(&place).contains(x, y) {
                    return;
                }
                // A menu is above the rest, wherever it is in the tree.
                let floats = (0..=path.len())
                    .filter_map(|depth| root.at(&path[..depth]))
                    .any(|n| FLOATING.contains(&n.role.as_str()));
                if floats || !hit_floats {
                    hit = Some((place, node));
                    hit_floats = floats;
                }
            });
        }
        // A menu can reach over the tab of its window. Nothing else in there can.
        let around = self.around.iter().enumerate().rev();
        match around.into_iter().find(|(_, n)| n.bounds.contains(x, y)) {
            Some((i, node)) if !hit_floats => Some((Place::Around(i), node)),
            _ => hit,
        }
    }
}

impl Control {
    /// Its rectangle on the screen.
    pub fn on_screen(&self) -> Rect {
        self.node
            .bounds
            .moved(self.window.bounds.x, self.window.bounds.y)
    }

    /// `folder "Sample" in explorer #3 "Home"`.
    pub fn title(&self) -> String {
        match self.place {
            Place::Window => title(&self.window),
            _ => format!("{} in {}", self.node.title(), title(&self.window)),
        }
    }
}

fn title(window: &Window) -> String {
    format!("{} #{} \"{}\"", window.app, window.id, window.title)
}

fn fits(target: &Target, node: &Node) -> bool {
    target.id.as_ref().is_none_or(|id| *id == node.id)
        && target.role.as_ref().is_none_or(|role| *role == node.role)
        && target.name.as_ref().is_none_or(|name| *name == node.name)
}

/// How close a control comes to a target, from 0 to 1.
fn likeness(target: &Target, node: &Node) -> f64 {
    let alike =
        |wanted: &str, has: &str| strsim::jaro_winkler(&wanted.to_lowercase(), &has.to_lowercase());
    match (&target.id, &target.name) {
        (Some(id), _) if !node.id.is_empty() => alike(id, &node.id),
        (None, Some(name)) if !node.name.is_empty() => {
            // The right name in the wrong role is worth showing, and so is a typo in the right role.
            let role = target.role.as_ref().is_none_or(|role| *role == node.role);
            alike(name, &node.name) - if role { 0.0 } else { 0.1 }
        }
        (None, None) => target
            .role
            .as_ref()
            .map_or(0.0, |role| alike(role, &node.role)),
        _ => 0.0,
    }
}

/// `folder "Sample"`, `control explorer.persistence`.
pub fn wording(target: &Target) -> String {
    let as_node = Node {
        id: target.id.clone().unwrap_or_default(),
        role: target.role.clone().unwrap_or_default(),
        name: target.name.clone().unwrap_or_default(),
        ..Node::default()
    };
    let mut text = as_node.title();
    if text == "control" && target.window.is_some() {
        text = "window".into();
    }
    if let Some((x, y)) = target.at {
        text.push_str(&format!(" at {x}, {y}"));
    }
    text
}

/// What a wait or check asks for and what is there instead.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unmet {
    pub expected: String,
    pub actual: String,
}

/// Compares a control with what it has to be like. `visible` says whether any of it can be seen in its window.
pub fn unmet(until: &Until, node: &Node, visible: bool) -> Option<Unmet> {
    if until.gone {
        return visible.then(|| Unmet {
            expected: "gone".into(),
            actual: "still there".into(),
        });
    }
    if !visible {
        return Some(Unmet {
            expected: "visible".into(),
            actual: "out of sight".into(),
        });
    }
    let mut expected = Vec::new();
    let mut actual = Vec::new();
    let mut compare = |what: &str, wanted: String, has: String| {
        if wanted != has {
            expected.push(format!("{what} {wanted}"));
            actual.push(format!("{what} {has}"));
        }
    };
    let quoted = |text: &str| format!("\"{text}\"");
    if let Some(value) = &until.value {
        let has = node.value.as_deref().map_or("none".into(), quoted);
        compare("value", quoted(value), has);
    }
    if let Some(name) = &until.name {
        compare("name", quoted(name), quoted(&node.name));
    }
    if let Some(focused) = until.focused {
        compare("focused", focused.to_string(), node.focused.to_string());
    }
    if let Some(disabled) = until.disabled {
        compare("disabled", disabled.to_string(), node.disabled.to_string());
    }
    if let Some(checked) = until.checked {
        let has = node.checked.map_or("none".into(), |c| c.to_string());
        compare("checked", checked.to_string(), has);
    }
    (!expected.is_empty()).then(|| Unmet {
        expected: expected.join(", "),
        actual: actual.join(", "),
    })
}

/// What `until` asks for, in words.
pub fn expectation(until: &Until) -> String {
    let nothing = Node {
        // Differs from anything that could be asked for.
        name: "\u{0}".into(),
        focused: !until.focused.unwrap_or_default(),
        disabled: !until.disabled.unwrap_or_default(),
        ..Node::default()
    };
    match unmet(until, &nothing, true) {
        Some(unmet) => unmet.expected,
        None => "visible".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::{FakeScreen, control, folder};

    fn target(id: &str) -> Target {
        Target {
            id: Some(id.into()),
            ..Target::default()
        }
    }

    fn named(role: &str, name: &str) -> Target {
        Target {
            role: Some(role.into()),
            name: Some(name.into()),
            ..Target::default()
        }
    }

    /// Home with Sample and Archive, and Sample with Projects in front of it.
    fn two_windows() -> FakeScreen {
        let mut screen = FakeScreen::default();
        let status = |value: &str| Node {
            value: Some(value.into()),
            ..control(
                "explorer.persistence",
                "status",
                "",
                0.0,
                300.0,
                400.0,
                20.0,
            )
        };
        screen.open(
            "explorer",
            "Home",
            (100.0, 100.0, 400.0, 320.0),
            Some(vec![
                folder("Sample", 0),
                folder("Archive", 1),
                status("persistent"),
            ]),
        );
        screen.open(
            "explorer",
            "Sample",
            (300.0, 200.0, 400.0, 320.0),
            Some(vec![folder("Projects", 0), status("inherited")]),
        );
        screen
    }

    #[test]
    fn an_id_means_the_active_window_of_its_app() {
        let screen = two_windows();
        let view = View::of(&screen);
        let found = view.find(&target("explorer.persistence")).unwrap();
        assert_eq!(found.window.title, "Sample");
        assert_eq!(found.node.value.as_deref(), Some("inherited"));
    }

    #[test]
    fn an_app_in_the_background_has_an_active_window_too() {
        let mut screen = two_windows();
        screen.open("firefox", "Doma", (0.0, 0.0, 200.0, 200.0), None);
        let found = View::of(&screen)
            .find(&target("explorer.persistence"))
            .unwrap();
        assert_eq!(found.window.title, "Sample");
    }

    #[test]
    fn a_number_means_exactly_that_window() {
        let screen = two_windows();
        let view = View::of(&screen);
        let home = view
            .windows
            .iter()
            .find(|w| w.window.title == "Home")
            .unwrap();
        let number = format!("#{}", home.window.id);
        let with_window = |window: &str| Target {
            window: Some(window.into()),
            ..target("explorer.persistence")
        };
        let found = view.find(&with_window(&number)).unwrap();
        assert_eq!(found.node.value.as_deref(), Some("persistent"));
        let gone = view.find(&with_window("#99")).unwrap_err();
        assert_eq!(gone.code, Code::Stale);
        assert!(
            gone.message.contains("no window #99 any more"),
            "{}",
            gone.message
        );
    }

    #[test]
    fn without_a_window_the_active_one_is_meant() {
        let mut screen = two_windows();
        let view = View::of(&screen);
        let found = view.find(&named("folder", "Projects")).unwrap();
        assert_eq!(found.window.title, "Sample");
        // It isn't picked from another window. The message says where it is.
        let miss = view.find(&named("folder", "Sample")).unwrap_err();
        assert!(
            miss.message.contains("\"Home\". Name that window."),
            "{}",
            miss.message
        );
        let home = screen
            .windows()
            .iter()
            .find(|w| w.title == "Home")
            .unwrap()
            .id;
        screen.activate(home);
        assert!(View::of(&screen).find(&named("folder", "Sample")).is_ok());
    }

    #[test]
    fn several_matches_are_refused_with_all_of_them() {
        let mut screen = two_windows();
        let sample = screen.windows()[0].id;
        screen.edit(sample, |root| root.children.push(folder("Sample", 2)));
        // The folder, the window called Sample and its tab.
        let miss = View::of(&screen)
            .find(&Target {
                name: Some("Sample".into()),
                ..Target::default()
            })
            .unwrap_err();
        assert_eq!(miss.code, Code::Ambiguous);
        assert_eq!(miss.near.len(), 3);
        assert!(
            miss.message.contains("folder \"Sample\" in explorer"),
            "{}",
            miss.message
        );
        assert!(miss.area.is_some());
    }

    #[test]
    fn the_text_in_a_button_is_the_button() {
        let mut button = control(
            "software.install",
            "button",
            "Install",
            0.0,
            0.0,
            80.0,
            20.0,
        );
        button.children = vec![control("", "label", "Install", 10.0, 0.0, 60.0, 20.0)];
        let mut screen = FakeScreen::default();
        screen.open(
            "software",
            "Software",
            (0.0, 50.0, 400.0, 300.0),
            Some(vec![button]),
        );
        let found = View::of(&screen)
            .find(&Target {
                name: Some("Install".into()),
                ..Target::default()
            })
            .unwrap();
        assert_eq!(found.node.id, "software.install");
    }

    #[test]
    fn a_typo_shows_what_is_close() {
        let screen = two_windows();
        let view = View::of(&screen);
        let miss = view.find(&named("folder", "Projetcs")).unwrap_err();
        assert_eq!(miss.code, Code::NotFound);
        assert_eq!(miss.near[0].name, "Projects");
        let miss = view.find(&target("explorer.persistance")).unwrap_err();
        assert_eq!(miss.near[0].id, "explorer.persistence");
    }

    #[test]
    fn a_control_in_another_window_is_pointed_out() {
        let mut screen = two_windows();
        let only_here = control("explorer.empty", "label", "Empty", 0.0, 0.0, 50.0, 10.0);
        let home = screen
            .windows()
            .iter()
            .find(|w| w.title == "Home")
            .unwrap()
            .id;
        screen.edit(home, |root| root.children.push(only_here));
        let miss = View::of(&screen)
            .find(&target("explorer.empty"))
            .unwrap_err();
        assert!(
            miss.message
                .contains(&format!("It is in explorer #{home} \"Home\"")),
            "{}",
            miss.message
        );
    }

    #[test]
    fn an_app_without_a_window_is_named() {
        let screen = two_windows();
        let miss = View::of(&screen)
            .find(&Target {
                window: Some("software".into()),
                ..target("software.install")
            })
            .unwrap_err();
        assert_eq!(miss.app.as_deref(), Some("software"));
        assert!(
            miss.message
                .starts_with("\"software\" has no window. Open now: explorer #"),
            "{}",
            miss.message
        );
    }

    #[test]
    fn a_window_that_has_drawn_since_is_out_of_date() {
        let mut screen = two_windows();
        let frame = screen.frame();
        let seen = Target {
            seen: Some(frame),
            ..named("folder", "Projects")
        };
        assert!(View::of(&screen).find(&seen).is_ok());
        let sample = screen.windows()[0].id;
        screen.edit(sample, |root| root.name = "Sample".into());
        let miss = View::of(&screen).find(&seen).unwrap_err();
        assert_eq!(miss.code, Code::Stale);
    }

    #[test]
    fn a_menu_is_above_what_it_covers() {
        let mut screen = two_windows();
        let sample = screen.windows()[0].id;
        screen.edit(sample, |root| {
            let mut menu = control("explorer.menu", "menu", "", 5.0, 5.0, 150.0, 60.0);
            menu.children = vec![control(
                "explorer.open",
                "menu-item",
                "Open",
                5.0,
                5.0,
                150.0,
                20.0,
            )];
            // First in the tree, but still drawn above the folders after it.
            root.children.insert(0, menu);
        });
        let view = View::of(&screen);
        let seen = view.window(sample).unwrap();
        let (_, hit) = seen.hit(10.0, 10.0).unwrap();
        assert_eq!(hit.id, "explorer.open");
    }

    #[test]
    fn what_is_scrolled_away_has_no_visible_part() {
        let mut list = control("explorer.list", "scroll-view", "", 0.0, 0.0, 200.0, 100.0);
        list.children = vec![
            control("explorer.first", "folder", "First", 0.0, 80.0, 200.0, 40.0),
            control("explorer.last", "folder", "Last", 0.0, 120.0, 200.0, 40.0),
        ];
        let mut screen = FakeScreen::default();
        screen.open(
            "explorer",
            "Home",
            (0.0, 50.0, 400.0, 300.0),
            Some(vec![list]),
        );
        let view = View::of(&screen);
        let seen = &view.windows[0];
        let part = |id: &str| seen.visible_part(&view.find(&target(id)).unwrap().place);
        assert_eq!(part("explorer.first").height, 20.0);
        assert!(part("explorer.last").is_empty());
        assert_eq!(
            seen.hit(10.0, 130.0).map(|(_, n)| n.role.as_str()),
            Some("window")
        );
    }

    #[test]
    fn conditions_are_compared_and_named() {
        let node = Node {
            value: Some("temporary".into()),
            ..Node::default()
        };
        let until = |value: &str| Until {
            value: Some(value.into()),
            ..Until::default()
        };
        assert_eq!(unmet(&until("temporary"), &node, true), None);
        assert_eq!(
            unmet(&until("persistent"), &node, true),
            Some(Unmet {
                expected: "value \"persistent\"".into(),
                actual: "value \"temporary\"".into()
            })
        );
        assert!(unmet(&until("temporary"), &node, false).is_some());
        assert_eq!(expectation(&until("persistent")), "value \"persistent\"");
        assert_eq!(expectation(&Until::default()), "visible");
        let gone = Until {
            gone: true,
            ..Until::default()
        };
        assert!(unmet(&gone, &node, true).is_some());
        assert_eq!(unmet(&gone, &node, false), None);
        let unchecked = Until {
            checked: Some(false),
            ..Until::default()
        };
        assert_eq!(
            unmet(&unchecked, &node, true).unwrap().actual,
            "checked none"
        );
    }
}
