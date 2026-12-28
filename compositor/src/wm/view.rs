//! What is where. Nothing here changes anything.

use super::Wm;
use super::display::Display;
use super::frame::Drawn;
use super::geometry::{Edges, Insets, Point, Rect};
use super::window::{Ask, Hit, Info, Part, Window, WindowId};

impl Wm {
    /// What to draw, from the back to the front. Empty while there is no display.
    pub fn drawn(&self) -> Vec<Drawn> {
        if self.layout.dark {
            return Vec::new();
        }
        self.order
            .iter()
            .filter(|id| self.is_shown(**id))
            .filter_map(|id| self.windows.get(id))
            .map(|window| self.draw(window))
            .collect()
    }

    fn draw(&self, window: &Window) -> Drawn {
        let content = self.content(window);
        let fullscreen = window
            .fullscreen
            .as_ref()
            .map(|fullscreen| self.screen(window, fullscreen).area());
        let frame = self.frame(window);
        Drawn {
            window: window.id,
            content,
            outer: match fullscreen {
                Some(_) => content,
                None => content.grown(frame.border),
            },
            title: match fullscreen {
                Some(_) => Rect::default(),
                None => frame.title_of(content),
            },
            active: self.active == Some(window.id),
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
        let hit = |part| Hit {
            window: drawn.window,
            part,
            content: drawn.content.origin(),
        };
        if let Some(area) = drawn.fullscreen {
            return area.contains(at).then(|| hit(Part::Content));
        }
        if drawn.content.contains(at) {
            return Some(hit(Part::Content));
        }
        if drawn.title.contains(at) {
            return Some(hit(Part::Title));
        }
        let window = self.windows.get(&drawn.window)?;
        let frame = self.frame(window);
        let resizes = !window.maximized && !self.limits(window).fixed();
        let margin = if resizes { frame.margin } else { 0 };
        if !drawn
            .outer
            .grown(Insets::new(margin, margin, margin, margin))
            .contains(at)
        {
            return None;
        }
        let edges = if resizes {
            let inside = drawn.content.grown(Insets::new(0, frame.title, 0, 0));
            edges(inside, drawn.outer, frame.corner, at)
        } else {
            Edges::default()
        };
        Some(hit(Part::Border(edges)))
    }

    /// Everything there is to know about a window.
    pub fn info(&self, id: WindowId) -> Option<Info> {
        self.here(id).map(|window| self.describe(window))
    }

    /// All windows, the oldest one first.
    pub fn windows(&self) -> impl Iterator<Item = Info> {
        self.windows
            .values()
            .filter(|window| window.here)
            .map(|window| self.describe(window))
    }

    fn describe(&self, window: &Window) -> Info {
        let content = self.content(window);
        let fullscreen = window.fullscreen.is_some();
        let fixed = self.limits(window).fixed();
        let dialog = window.parent.is_some();
        Info {
            id: window.id,
            app: window.app.clone(),
            key: window.key.clone(),
            title: window.title.clone(),
            pid: window.pid,
            parent: window.parent,
            modal: window.modal,
            content,
            title_bar: if fullscreen {
                Rect::default()
            } else {
                self.frame(window).title_of(content)
            },
            active: self.active == Some(window.id),
            visible: !self.layout.dark && self.is_shown(window.id),
            minimized: self.is_minimized(window.id),
            maximized: window.maximized,
            half: window.half,
            fullscreen,
            attention: window.attention,
            silent: window.silent,
            can_minimize: !dialog,
            can_maximize: !dialog && !fixed,
            can_resize: !fixed,
        }
    }

    /// What the app of this window should be told right now. [`super::Changes::asks`] has only what is different from last time.
    pub fn ask(&self, id: WindowId) -> Option<Ask> {
        let window = self.here(id)?;
        let resizing = self
            .drag
            .as_ref()
            .is_some_and(|drag| drag.resizes() && drag.window == id);
        let size = match &window.fullscreen {
            Some(fullscreen) => Some(self.screen(window, fullscreen).size()),
            None if window.spot.size.is_empty() && !window.is_placed() => None,
            None => Some(self.target(window).size()),
        };
        let display = self.layout.find(&window.spot).0;
        Some(Ask {
            size,
            bounds: display.usable().shrunk(self.frame(window).border).size(),
            active: self.active == Some(id),
            maximized: window.maximized,
            tiled: window.half.is_some(),
            fullscreen: window.fullscreen.is_some(),
            resizing,
            hidden: self.layout.dark || self.covered || !self.is_shown(id),
        })
    }

    /// The displays, the main one first. While none is connected, these are the ones that were there last.
    pub fn displays(&self) -> &[Display] {
        self.layout.all()
    }

    /// The display that shows most of a window.
    pub fn display_of(&self, id: WindowId) -> Option<&Display> {
        Some(self.layout.showing(self.outer(self.here(id)?)))
    }

    /// The window that fills this display and has nothing but its own dialogs in front of it. While there is one, the taskbar and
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
            if drawn.whole().common(area).is_some() {
                dialogs.push(drawn.window);
            }
        }
        None
    }
}

/// Which edges a spot on the frame stands for. Near a corner, both. `inside` is the content with the title bar.
fn edges(inside: Rect, outer: Rect, corner: i32, at: Point) -> Edges {
    let mut edges = Edges {
        left: at.x < inside.x,
        right: at.x >= inside.right(),
        top: at.y < inside.y,
        bottom: at.y >= inside.bottom(),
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
