//! Says what is in a window: to tests and agents as `doma_screens` knows it, and in AccessKit's words for screen
//! readers. Both come from the same place, so they never disagree.

use std::collections::HashMap;

use accesskit::{Action, NodeId, Role as Kit, Toggled, TreeId, TreeInfo, TreeUpdate};
use doma_desktop::Command;
use doma_screens::protocol::{Node, Rect as Bounds};

use super::{Content, Host, Win, WinId};
use crate::{
    app::MenuItem,
    control::{MenuPlace, Refusal},
    draw::key_of,
    geometry::{Point, Rect},
    layout::{Element, children, hit_of},
    view::{Role, View},
};

impl Host {
    /// The window that the tree of a menu or a popup is a part of.
    #[cfg_attr(not(feature = "shell"), allow(dead_code))]
    pub fn top_of(&self, id: WinId) -> WinId {
        let above = self.win(id).and_then(|win| win.owner.or(win.parent));
        above.map_or(id, |above| self.top_of(above))
    }

    /// The controls of a window, with its open menus and with the popups that hang on it.
    pub fn tree(&self, id: WinId) -> Option<Node> {
        let win = self.win(id)?;
        let mut root = Node {
            id: format!("window.{}", self.info.id),
            role: "window".into(),
            name: win.spec.title.clone(),
            bounds: Bounds {
                x: 0.0,
                y: 0.0,
                width: f64::from(win.size.0),
                height: f64::from(win.size.1),
            },
            focused: win.active && win.focus.is_none(),
            ..Node::default()
        };
        self.add_window(win, id, &mut root.children);
        Some(root)
    }

    /// Adds what is in a window, and in everything that hangs on it. `top` is the window that places count from.
    fn add_window(&self, win: &Win, top: WinId, into: &mut Vec<Node>) {
        if win.elements.is_empty() {
            return;
        }
        self.add_node(win, 0, self.offset_of(win, top), into);
        let menus = self.menus_of(win.id).map(|(_, menu)| menu);
        for more in menus.chain(self.tip_of(win.id)) {
            if !more.elements.is_empty() {
                self.add_node(more, 0, self.offset_of(more, top), into);
            }
        }
        for popup in self.popups_of(win.id) {
            self.add_window(popup, top, into);
        }
    }

    /// The popups of the app that hang on this window.
    pub fn popups_of(&self, id: WinId) -> impl Iterator<Item = &Win> + '_ {
        self.wins.iter().filter(move |win| {
            matches!(win.content, Content::App) && win.parent == Some(id) && win.id != id
        })
    }

    /// Where the content of a menu begins, in pixels from the content of the window it belongs to.
    fn offset_of(&self, menu: &Win, window: WinId) -> Point {
        let mut from = Point::default();
        let mut at = Some(menu);
        while let Some(win) = at.filter(|win| win.id != window) {
            let place = win.shown_at;
            from = from.offset(place.x, place.y);
            at = win.parent.and_then(|parent| self.win(parent));
        }
        from
    }

    /// Adds a control and what is in it. Boxes that only arrange others are left out, not their children.
    fn add_node(&self, win: &Win, at: usize, from: Point, into: &mut Vec<Node>) {
        let element = &win.elements[at];
        let mut inside = Vec::new();
        for child in children(&win.elements, at) {
            self.add_node(win, child, from, &mut inside);
        }
        let view = &element.view;
        // A menu reaches out of its window, and whoever clicks in it has to know that.
        let menu = view.role == Role::Is(Kit::Menu);
        let plain =
            view.id.is_empty() && !menu && (view.role == Role::None || view.name.is_empty());
        if plain {
            into.append(&mut inside);
            return;
        }
        let content = win.content_rect();
        let scale = f64::from(win.scale);
        let shown = hit_of(&win.elements, at).intersect(element.clip);
        let rect = if shown.is_empty() {
            // Lists have some rows more than they show. They lie under whatever is above the list, and nobody should
            // take them for something that covers it, or click there.
            let (at, clip) = (element.rect, element.clip);
            let x = at.x.clamp(clip.x, clip.right().max(clip.x));
            let y = at.y.clamp(clip.y, clip.bottom().max(clip.y));
            Rect::new(x, y, 0, 0)
        } else {
            shown
        };
        let logical = |px: i32| f64::from(px) / scale;
        into.push(Node {
            id: view.id.clone(),
            role: view.role.name(),
            name: view.name.clone(),
            value: value_of(view),
            bounds: Bounds {
                x: logical(rect.x - content.x + from.x),
                y: logical(rect.y - content.y + from.y),
                width: logical(rect.width),
                height: logical(rect.height),
            },
            focused: win.active && win.focus == Some(element.key),
            disabled: element.disabled,
            selected: view.selected,
            checked: view.checked,
            expanded: self.expanded(win, element),
            actions: actions(element),
            source: view
                .source
                .map(|place| format!("{}:{}", place.file(), place.line())),
            key: view.profile_key.clone(),
            children: inside,
        });
    }

    fn expanded(&self, win: &Win, element: &Element) -> Option<bool> {
        let opens = element
            .view
            .control
            .as_ref()
            .is_some_and(|control| control.menu().is_some());
        if opens {
            return Some(self.menu_owner(win.id) == Some(element.view.id.as_str()));
        }
        element.view.expanded
    }

    /// Every command in the menu bar that could be used now, with the title of its menu. For Search.
    pub fn commands(&self, window: &str) -> Vec<Command> {
        fn add(items: &[MenuItem], menu: &str, list: &mut Vec<Command>) {
            for item in items.iter().filter(|item| item.can_be_chosen()) {
                if item.children.is_empty() {
                    list.push(Command {
                        id: item.id.clone(),
                        name: item.text.clone(),
                        menu: menu.to_string(),
                        keys: item.keys.map(|keys| keys.to_string()),
                    });
                } else {
                    add(&item.children, &item.text, list);
                }
            }
        }
        let mut list = Vec::new();
        if let Some(at) = self.with_key(window) {
            for element in &self.wins[at].elements {
                let control = element.view.control.as_ref();
                if let Some(menu) = control.and_then(|control| control.menu())
                    && element.view.role == Role::Is(Kit::MenuItem)
                {
                    add(&menu.items, &menu.title, &mut list);
                }
            }
            let mut more = Vec::new();
            for menu in self.app.more_commands(window) {
                add(&menu.items, &menu.title, &mut more);
            }
            more.retain(|new| list.iter().all(|command| command.id != new.id));
            list.extend(more);
        }
        list
    }

    /// Whether the app would rather open this window a moment later.
    #[cfg_attr(not(feature = "shell"), allow(dead_code))]
    pub(crate) fn not_yet(&self, id: WinId) -> bool {
        self.win(id)
            .is_some_and(|win| self.app.not_yet(&win.spec.key))
    }

    /// Uses a command of the menu bar while the menu is closed, or one of [`App::more_commands`](crate::App::more_commands).
    fn use_command(&mut self, win: usize, id: &str) -> Option<Result<(), Refusal>> {
        fn find<'a>(items: &'a [MenuItem], id: &str) -> Option<&'a MenuItem> {
            items.iter().find_map(|item| {
                if item.id == id && item.children.is_empty() {
                    Some(item)
                } else {
                    find(&item.children, id)
                }
            })
        }
        let item = self.wins[win]
            .elements
            .iter()
            .filter(|element| element.view.role == Role::Is(Kit::MenuItem))
            .filter_map(|element| element.view.control.as_ref()?.menu())
            .find_map(|menu| find(&menu.items, id))
            .cloned()
            .or_else(|| {
                let more = self.app.more_commands(&self.wins[win].spec.key);
                more.iter().find_map(|menu| find(&menu.items, id)).cloned()
            })?;
        if !item.can_be_chosen() {
            return Some(Err(Refusal::new(
                "disabled",
                format!("\"{id}\" is turned off at the moment."),
            )));
        }
        self.use_item(win, &item, "");
        Some(Ok(()))
    }

    /// The same for screen readers.
    pub fn describe(&self, id: WinId) -> Option<TreeUpdate> {
        let win = self.win(id)?;
        let root = NodeId(key_of(("window", win.spec.key.as_str())));
        let mut nodes: Vec<(NodeId, accesskit::Node)> = Vec::new();
        let mut inside: HashMap<Option<usize>, Vec<NodeId>> = HashMap::new();
        let node_id = |element: &Element| NodeId(element.key);
        for element in &win.elements {
            let id = node_id(element);
            inside.entry(element.parent).or_default().push(id);
        }
        for (at, element) in win.elements.iter().enumerate() {
            let mut node = self.kit_node(win, at);
            node.set_children(inside.remove(&Some(at)).unwrap_or_default());
            nodes.push((node_id(element), node));
        }
        let mut top = accesskit::Node::new(Kit::Window);
        top.set_label(win.spec.title.as_str());
        top.set_children(inside.remove(&None).unwrap_or_default());
        nodes.push((root, top));
        let focus = win
            .focus
            .filter(|key| win.element(*key).is_some())
            .map_or(root, NodeId);
        Some(TreeUpdate {
            nodes,
            tree: Some(TreeInfo::new(root)),
            tree_id: TreeId::ROOT,
            focus,
        })
    }

    fn kit_node(&self, win: &Win, at: usize) -> accesskit::Node {
        let element = &win.elements[at];
        let view = &element.view;
        let role = match view.role {
            Role::Is(role) => role,
            Role::Folder | Role::File => Kit::ListItem,
            Role::None => Kit::GenericContainer,
        };
        let mut node = accesskit::Node::new(role);
        if !view.id.is_empty() {
            node.set_author_id(view.id.as_str());
        }
        // AccessKit wants the words of a label as its value.
        if role == Kit::Label {
            node.set_value(view.name.as_str());
        } else {
            if !view.name.is_empty() {
                node.set_label(view.name.as_str());
            }
            if let Some(value) = value_of(view) {
                node.set_value(value);
            }
        }
        if matches!(view.role, Role::Folder | Role::File) {
            node.set_role_description(view.role.name());
        }
        if let Some(text) = &view.tooltip {
            node.set_tooltip(text.as_str());
        }
        let rect = hit_of(&win.elements, at);
        node.set_bounds(accesskit::Rect {
            x0: f64::from(rect.x),
            y0: f64::from(rect.y),
            x1: f64::from(rect.right()),
            y1: f64::from(rect.bottom()),
        });
        if let Some(checked) = view.checked {
            node.set_toggled(if checked {
                Toggled::True
            } else {
                Toggled::False
            });
        }
        if view.selected {
            node.set_selected(true);
        }
        if let Some(expanded) = self.expanded(win, element) {
            node.set_expanded(expanded);
        }
        if element.disabled {
            node.set_disabled();
        }
        if view.busy {
            node.set_busy();
        }
        if let Some(keys) = view.shortcut {
            node.set_keyboard_shortcut(keys.to_string());
        }
        for action in actions(element) {
            match action.as_str() {
                "click" => node.add_action(Action::Click),
                "focus" => node.add_action(Action::Focus),
                "show-context-menu" => node.add_action(Action::ShowContextMenu),
                "set-value" => node.add_action(Action::SetValue),
                "expand" => node.add_action(Action::Expand),
                "collapse" => node.add_action(Action::Collapse),
                "scroll-into-view" => node.add_action(Action::ScrollIntoView),
                _ => {}
            }
        }
        if let Some(control) = &view.control {
            control.describe(&mut node);
        }
        node
    }

    /// Finds a control of a window by its ID, also in its open menus.
    pub(super) fn find(&self, window: &str, id: &str) -> Option<(usize, usize)> {
        let own = self.with_key(window)?;
        let mut windows = vec![self.wins[own].id];
        let mut next = 0;
        while let Some(owner) = windows.get(next).copied() {
            next += 1;
            windows.extend(self.popups_of(owner).map(|popup| popup.id));
        }
        let menus = self
            .menus
            .iter()
            .filter(|menu| windows.contains(&menu.owner))
            .map(|menu| menu.win);
        let all: Vec<WinId> = windows.iter().copied().chain(menus).collect();
        all.into_iter()
            .filter_map(|id| self.at(id))
            .find_map(|win| {
                let elements = &self.wins[win].elements;
                let element = elements
                    .iter()
                    .position(|element| !id.is_empty() && element.view.id == id)?;
                Some((win, element))
            })
    }

    /// Does what a test asks for, without the pointer.
    pub fn invoke(
        &mut self,
        window: &str,
        id: &str,
        action: &str,
        value: Option<&str>,
    ) -> Result<(), Refusal> {
        if self.with_key(window).is_none() {
            return Err(Refusal::new(
                "not-found",
                format!("No window \"{window}\" is open."),
            ));
        }
        let Some((win, element)) = self.find(window, id) else {
            if action == "click"
                && let Some(win) = self.with_key(window)
                && let Some(done) = self.use_command(win, id)
            {
                return done;
            }
            return Err(Refusal::new(
                "not-found",
                format!("The window \"{window}\" has no control \"{id}\"."),
            ));
        };
        let win_id = self.wins[win].id;
        let own = &self.wins[win].elements[element];
        if own.disabled && action != "scroll-into-view" {
            return Err(Refusal::new(
                "disabled",
                format!("\"{id}\" is turned off at the moment."),
            ));
        }
        if action != "scroll-into-view" && !actions(own).iter().any(|known| known == action) {
            return Err(Refusal::unsupported(action));
        }
        match action {
            "click" => match self.menu_depth(win_id) {
                Some(depth) => self.choose(depth, element.saturating_sub(1)),
                None => self.click(win, element),
            },
            "focus" => self.focus(win, Some(element), true),
            "show-context-menu" => {
                let (corner, hit) = (own.rect.origin(), hit_of(&self.wins[win].elements, element));
                let hit = hit.translate(-corner.x, -corner.y);
                let place =
                    MenuPlace::At(Point::new(hit.x + hit.width / 2, hit.y + hit.height / 2));
                self.open_menu(win, element, None, place);
            }
            "scroll-into-view" => match value {
                Some(name) => {
                    let row = self.app.row_of(window, id, name).ok_or_else(|| {
                        Refusal::new("not-found", format!("\"{id}\" has no row \"{name}\"."))
                    })?;
                    self.wins[win].reveal.push((id.to_string(), row));
                    self.wins[win].needs(super::Mark::Layout);
                }
                None => self.reveal_whole(win, element),
            },
            _ => {
                let key = own.key;
                let Some(control) = own.view.control.clone() else {
                    return Err(Refusal::unsupported(action));
                };
                let (done, asks) =
                    self.with_input_cx(win, element, |cx| control.act(action, value, cx));
                self.wins[win].needs(super::Mark::Paint);
                self.carry_out(win_id, key, asks);
                done?;
            }
        }
        Ok(())
    }
}

/// What can be done with a control from outside.
fn actions(element: &Element) -> Vec<String> {
    let mut actions = Vec::new();
    let control = element.view.control.as_ref();
    // The rows of a list have no control of their own: the list takes the click.
    let row = matches!(
        element.view.role,
        Role::Folder | Role::File | Role::Is(Kit::ListItem)
    );
    if row || control.is_some_and(|control| control.interactive()) {
        actions.push("click".to_string());
    }
    if control.is_some_and(|control| control.focusable()) {
        actions.push("focus".to_string());
    }
    if element.view.has_menu {
        actions.push("show-context-menu".to_string());
    }
    if let Some(control) = control {
        actions.extend(control.actions().iter().map(|action| action.to_string()));
    }
    actions
}

fn value_of(view: &View) -> Option<String> {
    let own = || view.control.as_ref()?.value();
    view.value.clone().or_else(own)
}
