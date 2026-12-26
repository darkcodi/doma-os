//! What is where. Nothing here changes anything.

use super::Wm;
use super::display::Display;
use super::geometry::{Edges, Insets, Point, Rect};
use super::stack::{Drawn, Frame, Stack, StackId, StackInfo, Tab};
use super::window::{Ask, Hit, Info, Part, Window, WindowId};

impl Wm {
    /// What to draw, from the back to the front. Empty while there is no display.
    pub fn drawn(&self) -> Vec<Drawn> {
        if self.layout.dark {
            return Vec::new();
        }
        self.order
            .iter()
            .filter_map(|id| self.stacks.get(id))
            .filter(|stack| self.is_shown(self.front_of(stack)))
            .map(|stack| self.draw(stack))
            .collect()
    }

    fn draw(&self, stack: &Stack) -> Drawn {
        let window = self.front_of(stack);
        let content = self.content(stack, window);
        let fullscreen = self
            .windows
            .get(&window)
            .and_then(|window| window.fullscreen.as_ref())
            .map(|fullscreen| self.screen(stack, fullscreen).area());
        Drawn {
            stack: stack.id,
            window,
            content,
            outer: match fullscreen {
                Some(_) => content,
                None => content.grown(stack.frame.border),
            },
            tabs: match fullscreen {
                Some(_) => Vec::new(),
                None => tabs(&stack.frame, content.origin()).collect(),
            },
            active: self.active == Some(window),
            fullscreen,
        }
    }

    /// Everything at this spot, from the front to the back. Usually the first one counts, unless the app says that its window has
    /// a hole there.
    pub fn hits(&self, at: Point) -> impl Iterator<Item = Hit> {
        self.drawn()
            .into_iter()
            .rev()
            .filter_map(move |drawn| self.hit_one(&drawn, at))
    }

    /// What is at this spot. `None` is the desktop.
    pub fn hit(&self, at: Point) -> Option<Hit> {
        self.hits(at).next()
    }

    fn hit_one(&self, drawn: &Drawn, at: Point) -> Option<Hit> {
        let content = drawn.content.origin();
        let hit = |window, part| Hit {
            window,
            part,
            content,
        };
        if let Some(area) = drawn.fullscreen {
            return area.contains(at).then(|| hit(drawn.window, Part::Content));
        }
        // The tab of the window in front lies over the others, if they overlap.
        let on_tab = |id: &&(WindowId, Rect)| id.1.contains(at);
        let front = |tab: &&(WindowId, Rect)| tab.0 == drawn.window;
        let tab = (drawn.tabs.iter().filter(front).find(on_tab))
            .or_else(|| drawn.tabs.iter().find(on_tab));
        if let Some((window, _)) = tab {
            return Some(hit(*window, Part::Tab));
        }
        let frame = &self.stacks.get(&drawn.stack)?.frame;
        if drawn.content.contains(at) {
            let from_corner =
                Point::new(drawn.content.right() - at.x, drawn.content.bottom() - at.y);
            if from_corner.x.max(from_corner.y) <= frame.grip {
                let corner = Edges {
                    right: true,
                    bottom: true,
                    ..Edges::default()
                };
                return Some(hit(drawn.window, Part::Border(corner)));
            }
            return Some(hit(drawn.window, Part::Content));
        }
        // The title is a part of what the edges go around.
        let inside = drawn
            .tabs
            .iter()
            .fold(drawn.content, |all, (_, title)| all.around(*title));
        let all = Insets::new(frame.margin, frame.margin, frame.margin, frame.margin);
        drawn.outer.grown(all).contains(at).then(|| {
            hit(
                drawn.window,
                Part::Border(edges(inside, drawn.outer, frame.corner, at)),
            )
        })
    }

    /// Everything there is to know about a window.
    pub fn info(&self, id: WindowId) -> Option<Info> {
        self.here(id).and_then(|window| self.describe(window))
    }

    /// All windows, the oldest one first.
    pub fn windows(&self) -> impl Iterator<Item = Info> {
        self.windows
            .values()
            .filter(|window| window.here)
            .filter_map(|window| self.describe(window))
    }

    fn describe(&self, window: &Window) -> Option<Info> {
        let stack = self.stacks.get(&window.stack)?;
        let root = self.root_stack(window.id)?;
        let content = self.content(stack, window.id);
        let fullscreen = window.fullscreen.is_some();
        Some(Info {
            id: window.id,
            app: window.app.clone(),
            key: window.key.clone(),
            title: window.title.clone(),
            pid: window.pid,
            parent: window.parent,
            modal: window.modal,
            stack: stack.id,
            stacked: stack.windows.iter().filter_map(|id| self.here(*id)).count() > 1,
            workspace: root.workspace,
            content,
            tab: match stack.frame.tab(window.id) {
                Some(tab) if !fullscreen => tab.moved(content.origin()),
                _ => Rect::default(),
            },
            active: self.active == Some(window.id),
            visible: !self.layout.dark && self.is_shown(window.id),
            minimized: root.minimized,
            zoomed: stack.zoom.is_some(),
            fullscreen,
            attention: window.attention,
        })
    }

    /// Everything that the frame of a stack depends on.
    pub fn stack_info(&self, id: StackId) -> Option<StackInfo> {
        let stack = self.stacks.get(&id)?;
        let front = self.front_of(stack);
        Some(StackInfo {
            id,
            tabs: stack
                .windows
                .iter()
                .filter_map(|id| self.here(*id))
                .map(|window| Tab {
                    window: window.id,
                    title: window.title.clone(),
                    attention: window.attention,
                })
                .collect(),
            front,
            size: self.content(stack, front).size(),
            active: self.active == Some(front),
            zoomed: stack.zoom.is_some(),
            fullscreen: self.fills(stack),
            resizable: !self.limits(stack).fixed(),
            slide: stack.slide,
        })
    }

    /// The sizes of the frame that were reported last.
    pub fn frame(&self, stack: StackId) -> Option<&Frame> {
        self.stacks.get(&stack).map(|stack| &stack.frame)
    }

    /// What the app of this window should be told right now. [`super::Changes::asks`] has only what is different from last time.
    pub fn ask(&self, id: WindowId) -> Option<Ask> {
        let window = self.here(id)?;
        let stack = self.stacks.get(&window.stack)?;
        let resizing = self
            .drag
            .as_ref()
            .is_some_and(|drag| drag.resizes() && self.is_in(drag.window, stack.id));
        let in_front = self.front_of(stack) == id;
        let display = self.layout.find(&stack.spot).0;
        let fills = stack.zoom.as_ref().is_some_and(|zoom| zoom.moved.is_none());
        let size = match &window.fullscreen {
            Some(fullscreen) => Some(self.screen(stack, fullscreen).size()),
            // The windows behind it are asked once, when the size is final.
            None if resizing && !in_front => window.told.size,
            None if stack.spot.size.is_empty() && !fills => None,
            None => Some(self.target(stack).size()),
        };
        let bounds = display.usable().shrunk(stack.frame.room()).size();
        Some(Ask {
            size,
            bounds,
            active: self.active == Some(id),
            zoomed: fills && size.is_some_and(|size| size == bounds),
            fullscreen: window.fullscreen.is_some(),
            resizing: resizing && in_front,
            hidden: self.layout.dark || !self.is_shown(id),
        })
    }

    pub fn workspace(&self) -> u32 {
        self.workspace
    }

    pub fn workspaces(&self) -> u32 {
        self.workspaces
    }

    /// The displays, the main one first. While none is connected, these are the ones that were there last.
    pub fn displays(&self) -> &[Display] {
        self.layout.all()
    }

    /// The display that shows most of a window.
    pub fn display_of(&self, id: WindowId) -> Option<&Display> {
        let stack = self.stack_of(id)?;
        let content = self.content(stack, id);
        Some(self.layout.showing(content.grown(stack.frame.border)))
    }

    /// The window that fills this display and has nothing but its own dialogs in front of it. While there is one, the Deskbar and
    /// everything else that lies over windows stays away.
    pub fn covering(&self, display: &str) -> Option<WindowId> {
        let area = self.layout.named(display)?.area();
        let mut dialogs = Vec::new();
        for drawn in self.drawn().into_iter().rev() {
            if drawn.fullscreen == Some(area) {
                let own = |dialog: &WindowId| {
                    self.lineage(*dialog)
                        .any(|window| window.id == drawn.window)
                };
                return dialogs.iter().all(own).then_some(drawn.window);
            }
            if drawn.pieces().any(|piece| piece.common(area).is_some()) {
                dialogs.push(drawn.window);
            }
        }
        None
    }
}

fn tabs(frame: &Frame, corner: Point) -> impl Iterator<Item = (WindowId, Rect)> {
    frame
        .tabs
        .iter()
        .filter(|(_, tab)| !tab.is_empty())
        .map(move |(window, tab)| (*window, tab.moved(corner)))
}

/// Which edges a spot on the frame stands for. Near a corner, both.
fn edges(content: Rect, outer: Rect, corner: i32, at: Point) -> Edges {
    let mut edges = Edges {
        left: at.x < content.x,
        right: at.x >= content.right(),
        top: at.y < content.y,
        bottom: at.y >= content.bottom(),
    };
    // On a small window, the corners share the edge.
    let across = corner.min(outer.width / 2);
    let along = corner.min(outer.height / 2);
    if edges.top || edges.bottom {
        edges.left |= at.x < outer.x + across;
        edges.right |= !edges.left && at.x >= outer.right() - across;
    }
    if edges.left || edges.right {
        edges.top |= !edges.bottom && at.y < outer.y + along;
        edges.bottom |= !edges.top && at.y >= outer.bottom() - along;
    }
    edges.sensible()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_spot_on_the_frame_stands_for_an_edge() {
        let content = Rect::new(100, 100, 200, 100);
        let outer = content.grown(Insets::new(4, 4, 4, 4));
        let name = |x, y| {
            let edges = edges(content, outer, 16, Point::new(x, y));
            let mut name = String::new();
            for (is, letter) in [
                (edges.top, 't'),
                (edges.bottom, 'b'),
                (edges.left, 'l'),
                (edges.right, 'r'),
            ] {
                if is {
                    name.push(letter);
                }
            }
            name
        };
        assert_eq!(name(200, 98), "t");
        assert_eq!(name(200, 202), "b");
        assert_eq!(name(97, 150), "l");
        assert_eq!(name(302, 150), "r");
        assert_eq!(name(97, 97), "tl");
        assert_eq!(name(110, 98), "tl", "along the top, near the corner");
        assert_eq!(name(97, 110), "tl", "down the side, near the corner");
        assert_eq!(name(290, 202), "br");
        assert_eq!(name(302, 190), "br");
        assert_eq!(name(302, 98), "tr");
        assert_eq!(name(98, 202), "bl");
    }
}
