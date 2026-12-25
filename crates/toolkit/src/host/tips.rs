//! Tooltips: a few words that show after the pointer rested on a control. Nothing waits for them while the pointer is
//! elsewhere.

use std::time::Duration;

use accesskit::Role as Kit;

use super::{Alarm, Content, Host, Request, WinId};
use crate::{
    app::{Extent, Kind, WindowSpec},
    geometry::Rect,
    look::{Look, Part},
    memory::Memory,
    view::View,
};

/// How long the pointer has to rest.
const REST: Duration = Duration::from_millis(600);

/// The control under the pointer that has a tooltip.
#[derive(Debug, Clone, Copy)]
pub(super) struct Tip {
    owner: WinId,
    key: u64,
    /// While it shows.
    win: Option<WinId>,
}

impl Host {
    /// Other controls are under the pointer than before.
    pub(super) fn follow_tip(&mut self, win: usize) {
        let own = &self.wins[win];
        let id = own.id;
        let found = own.hover.iter().copied().find(|key| {
            own.element(*key)
                .is_some_and(|at| own.elements[at].view.tooltip.is_some())
        });
        match (&self.tip, found) {
            (Some(tip), Some(key)) if tip.owner == id && tip.key == key => return,
            // Another window has nothing to say about it.
            (Some(tip), None) if tip.owner != id => return,
            (None, None) => return,
            _ => {}
        }
        self.end_tip();
        if let Some(key) = found {
            self.tip = Some(Tip {
                owner: id,
                key,
                win: None,
            });
            self.alarm(REST, Alarm::Tip);
        }
    }

    /// Puts it away until the pointer goes to another control, because the person does something.
    pub(super) fn hide_tip(&mut self) {
        self.alarms.retain(|(_, alarm)| *alarm != Alarm::Tip);
        let shown = self.tip.as_mut().and_then(|tip| tip.win.take());
        if let Some(win) = shown {
            self.close(win);
        }
    }

    fn end_tip(&mut self) {
        self.hide_tip();
        self.tip = None;
    }

    /// The window of the control closes, or the compositor closed that of the tooltip.
    pub(super) fn tip_loses(&mut self, id: WinId) -> bool {
        match self.tip {
            Some(tip) if tip.owner == id => {
                self.end_tip();
                false
            }
            Some(tip) if tip.win == Some(id) => {
                self.hide_tip();
                true
            }
            _ => false,
        }
    }

    /// The pointer has rested long enough.
    pub(super) fn show_tip(&mut self) {
        let Some(tip) = self.tip.filter(|tip| tip.win.is_none()) else {
            return;
        };
        let Some(at) = self.at(tip.owner).filter(|_| !self.menus_open()) else {
            return;
        };
        let owner = &self.wins[at];
        let Some(element) = owner.element(tip.key).map(|at| &owner.elements[at]) else {
            return;
        };
        let Some(words) = element
            .view
            .tooltip
            .clone()
            .filter(|words| !words.is_empty())
        else {
            return;
        };
        let content = owner.content_rect().origin();
        let place = element
            .rect
            .intersect(element.clip)
            .translate(-content.x, -content.y);
        let gap = crate::control::px(self.look.size.unit, owner.scale);
        let spec = WindowSpec {
            kind: Kind::Popup {
                parent: owner.spec.key.clone(),
                anchor: element.view.id.clone(),
            },
            size: Extent::Fit,
            min_size: (0.0, 0.0),
            resizable: false,
            ..WindowSpec::new(owner.spec.key.clone(), "", 0.0, 0.0)
        };
        let scale = owner.scale;
        let mut win = self.new_win(spec, Content::Tip(words), Memory::default());
        win.scale = scale;
        win.owner = Some(tip.owner);
        win.parent = Some(tip.owner);
        win.anchor = Rect::new(place.x, place.y, place.width, place.height + gap);
        let id = win.id;
        self.wins.push(win);
        self.tip = Some(Tip {
            win: Some(id),
            ..tip
        });
        self.requests.push(Request::Open(id));
    }

    pub(super) fn shown_tip(&self) -> Option<WinId> {
        self.tip?.win
    }

    /// The window of the tooltip that shows for a control of this window.
    pub(super) fn tip_of(&self, id: WinId) -> Option<&super::Win> {
        let tip = self.tip.filter(|tip| tip.owner == id)?;
        self.win(tip.win?)
    }
}

pub(super) fn tip_view(words: &str, look: &Look) -> View {
    let unit = look.size.unit;
    let text = crate::paragraph(words)
        .role(crate::Role::None)
        .max_width(look.size.search.width / 2.0);
    let mut view = crate::row([text])
        .role(Kit::Tooltip)
        .name(words)
        .surface(Part::Menu)
        .paddings(unit, unit * 2.0, unit, unit * 2.0);
    view.source = None;
    view
}
