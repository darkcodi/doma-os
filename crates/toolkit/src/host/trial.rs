//! Lays a window out as it would be on another display or in another size, without anybody noticing: neither the app nor
//! the window itself. Only the review of a layout needs that.

use std::hash::{DefaultHasher, Hash, Hasher};

use super::{Content, Host, Win, WinId};
use crate::{
    app::{Extent, Kind},
    draw::Op,
    geometry::Rect,
    memory::Memory,
    paint::Canvas,
    review::{Finding, review},
};

/// The number of every window on trial. No real one gets that far.
const TRIAL: WinId = WinId::MAX;

/// What Control Panel offers for a display. Only the largest ones have more, and nothing is rounded there that isn't here.
const SCALES: [f32; 4] = [1.0, 1.25, 1.5, 2.0];

impl Host {
    /// The window as it would open with this scale, everything in it at rest and scrolled to its beginning. `size` is in logical
    /// pixels. A window that is as large as its content takes what it needs, if that is the size it has now.
    pub fn on_trial(&mut self, id: WinId, scale: f32, size: (f32, f32)) -> Option<Win> {
        let at = self.at(id)?;
        let real = &self.wins[at];
        let (spec, menu) = (real.spec.clone(), matches!(real.content, Content::Menu));
        let content = match &real.content {
            Content::App => Content::App,
            Content::Menu => Content::Menu,
            Content::Tip(words) => Content::Tip(words.clone()),
        };
        let follows = real.follows() && real.sizes().first() == Some(&size);
        let (next, counts) = (self.next_id, self.counts);
        let mut trial = self.new_win(spec, content, Memory::default());
        self.next_id = next;
        // What is in a menu is found by its number.
        trial.id = if menu { id } else { TRIAL };
        let real = &self.wins[at];
        trial.owner = real.owner;
        trial.parent = real.parent;
        trial.display = real.display.clone();
        trial.active = real.active;
        trial.opened = true;
        trial.trial = true;
        (trial.scale, trial.size) = (scale, size);
        let real = std::mem::replace(&mut self.wins[at], trial);
        self.make_view(at);
        if follows {
            self.wins[at].size = self.natural_size(at);
        }
        self.lay_out(at);
        for _ in 0..2 {
            if self.view_knows_enough(at) {
                break;
            }
            self.make_view(at);
            self.lay_out(at);
        }
        self.draw(at);
        self.counts = counts;
        Some(std::mem::replace(&mut self.wins[at], real))
    }

    /// What is wrong with the layout of a window as it would be at every scale, as large as it is and as small as it gets. It is
    /// at rest then: words move when a button is pressed, and that is no mistake.
    pub fn review(&mut self, id: WinId) -> Vec<Finding> {
        let mut found: Vec<Finding> = Vec::new();
        let mut sizes = self.win(id).map(Win::sizes).unwrap_or_default();
        // What is below the edge of something that scrolls isn't drawn. In a window as high as that it is.
        if let Some(own) = sizes.first().copied()
            && self.win(id).is_some_and(|win| !win.follows())
            && let Some(win) = self.on_trial(id, 1.0, own)
            && let Some(more) = win.more_below()
        {
            sizes.push((own.0, own.1 + more));
        }
        for size in sizes {
            let Some(plain) = self.on_trial(id, 1.0, size) else {
                continue;
            };
            for scale in SCALES {
                let trial = (scale != 1.0).then(|| self.on_trial(id, scale, size));
                let win = trial.flatten();
                let win = win.as_ref().unwrap_or(&plain);
                for new in review(win, &plain, &mut self.painter) {
                    match found.iter_mut().find(|known| known.is_same(&new)) {
                        Some(known) => known.at.extend(new.at),
                        None => found.push(new),
                    }
                }
            }
        }
        found
    }

    /// A picture of a window that isn't shown anywhere, as pixels of [`Win::canvas_size`].
    pub fn picture_of(&mut self, win: &Win) -> Vec<u8> {
        let size = win.canvas_size();
        let mut pixels = vec![0; (size.width * size.height * 4) as usize];
        let all = crate::geometry::Region::of(Rect::from_size(size));
        let mut canvas = Canvas {
            pixels: &mut pixels,
            size,
        };
        self.painter.paint(&win.drawn, &all, &mut canvas, true);
        pixels
    }
}

impl Win {
    /// The same number for windows that show the same in the same place.
    pub fn fingerprint(&self, app: &str) -> u64 {
        let mut hasher = DefaultHasher::new();
        let logical = [self.scale, self.size.0, self.size.1].map(f32::to_bits);
        (app, &self.spec.key, logical).hash(&mut hasher);
        for element in &self.elements {
            (element.key, element.rect, element.clip).hash(&mut hasher);
        }
        for op in self.drawn.iter().flat_map(|drawn| &drawn.ops) {
            if let Op::Text { text, at, .. } = op {
                (text.said(), text.size(), at).hash(&mut hasher);
            }
        }
        hasher.finish()
    }

    /// Whether it is as large as its content, and not as somebody has said.
    fn follows(&self) -> bool {
        !self.resized && !matches!(self.spec.size, Extent::Fixed(..))
    }

    /// How much higher it has to be to show all of its longest page, in logical pixels. The rows of a list are made when they are
    /// needed, and one is like the other.
    fn more_below(&self) -> Option<f32> {
        /// A page that just fits could still scroll by what was rounded.
        const SLACK: f32 = 60.0;
        const MOST: f32 = 4000.0;
        let pages = self.elements.iter().filter_map(|element| {
            let scroll = element.view.scroll?;
            let more = element.scroll.as_ref()?.most().y;
            (scroll.down && scroll.part.is_none() && more > 0).then_some(more)
        });
        let more = pages.max()? as f32 / self.scale;
        Some((more + SLACK).min(MOST))
    }

    /// The sizes in which a person can have this window, in logical pixels: as it is, and as small as it gets.
    pub fn sizes(&self) -> Vec<(f32, f32)> {
        if !matches!(self.spec.kind, Kind::Window | Kind::Dialog { .. }) {
            return vec![self.size];
        }
        let least = self.spec.min_size;
        let own = (self.size.0.max(least.0), self.size.1.max(least.1));
        let mut sizes = vec![own];
        let shrinks = self.spec.resizable && matches!(self.spec.kind, Kind::Window);
        if shrinks && matches!(self.content, Content::App) && least != own {
            sizes.push(least);
        }
        sizes
    }
}
