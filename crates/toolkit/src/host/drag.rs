//! Things that are dragged from one control to another. On Wayland the compositor says where they are. Without that,
//! such as in tests, the pointer does.

use super::{HeldBy, Host, Mark, Request, WinId};
use crate::{
    collections::Carried,
    control::Input,
    control::{Control, MeasureCx, Space},
    controls::{
        Icon, icon_as, link_icon,
        signs::{self, Sign},
        text,
    },
    draw::DrawCx,
    event::MouseButton,
    geometry::{Point, Size},
    layout::flatten,
    look::Type,
    memory::Memory,
    view::{View, row},
};

/// What is dragged at the moment.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Drag {
    /// If it comes from this program.
    pub carried: Option<Carried>,
    /// The control it came out of, then.
    pub from: Option<(WinId, u64)>,
    /// The forms it has.
    pub kinds: Vec<String>,
    /// The control it is over, if that would take it.
    pub over: Option<(WinId, u64)>,
    /// The form that control would take.
    pub accepted: Option<String>,
    /// What hangs on the pointer beside the icon: whether it is copied, or can't be dropped here.
    pub sign: Option<Sign>,
}

/// A sign as a view.
#[derive(Debug, PartialEq)]
struct Shown(Sign);

impl Control for Shown {
    fn measure(&self, _: &View, _: Space, cx: &mut MeasureCx) -> Size {
        let (width, height) = signs::size(self.0);
        Size::new(cx.px(width), cx.px(height))
    }

    fn draw(&self, cx: &mut DrawCx) {
        let (at, ink) = (cx.inner().origin(), cx.ink());
        cx.pixels(self.0, at, ink);
    }
}

impl Host {
    /// The app says what the person is dragging out. Only while the button is held.
    pub(super) fn carry(&mut self, carried: Carried) {
        let held = self.wins.iter().position(|win| {
            win.held
                .is_some_and(|held| held.by == HeldBy::Button(MouseButton::Left))
        });
        let Some(at) = held.filter(|_| !carried.forms.is_empty()) else {
            return;
        };
        let id = self.wins[at].id;
        self.drag = Some(Drag {
            kinds: carried.forms.iter().map(|(form, _)| form.clone()).collect(),
            carried: Some(carried),
            from: self.wins[at].held.map(|held| (id, held.key)),
            over: None,
            accepted: None,
            sign: None,
        });
        if let Some(held) = self.wins[at].held.take()
            && let Some(element) = self.wins[at].element(held.key)
        {
            self.dispatch_one(at, element, &Input::Lost);
        }
        self.requests.push(Request::Drag(id));
    }

    /// Whoever it is over would copy it, move it, or take nothing. True if the picture is another one now.
    #[cfg_attr(not(feature = "shell"), allow(dead_code))]
    pub fn drag_does(&mut self, copies: bool, refused: bool) -> bool {
        let sign = match (refused, copies) {
            (true, _) => Some(signs::REFUSED),
            (_, true) => Some(signs::COPIES),
            _ => None,
        };
        let drag = self.drag.as_mut().filter(|drag| drag.sign != sign);
        drag.map(|drag| drag.sign = sign).is_some()
    }

    pub fn drag(&self) -> Option<&Drag> {
        self.drag.as_ref()
    }

    /// Something from another program comes in, in one of these forms.
    #[cfg_attr(not(feature = "shell"), allow(dead_code))]
    pub fn drag_enters(&mut self, kinds: Vec<String>) {
        match &mut self.drag {
            // Told anew for each window.
            Some(drag) if drag.carried.is_some() => drag.accepted = None,
            _ => {
                self.drag = Some(Drag {
                    carried: None,
                    from: None,
                    kinds,
                    over: None,
                    accepted: None,
                    sign: None,
                });
            }
        }
    }

    /// It is at this place of a window, in logical pixels.
    pub fn drag_moved(&mut self, id: WinId, x: f64, y: f64) {
        let Some(win) = self.at(id) else { return };
        let at = self.to_canvas(win, x, y);
        self.wins[win].pointer = Some(at);
        self.drag_is_at(id, at);
    }

    /// Finds out who would take it.
    pub(super) fn drag_is_at(&mut self, id: WinId, at: Point) {
        let (Some(win), Some(drag)) = (self.at(id), &mut self.drag) else {
            return;
        };
        let (before, old) = (drag.accepted.take(), drag.over.take());
        let kinds = drag.kinds.clone();
        let chain = self.chain_at(win, at);
        let make = |at| Input::DragOver {
            at,
            kinds: kinds.clone(),
        };
        let now = self.dispatch(win, &chain, make, at).map(|key| (id, key));
        if old != now {
            self.drag_leaves(old);
        }
        if let Some(win) = self.at(id) {
            self.wins[win].needs(Mark::Paint);
        }
        let Some(drag) = &mut self.drag else { return };
        drag.over = now;
        if now.is_none() {
            drag.accepted = None;
        }
        if drag.accepted != before {
            let accepted = drag.accepted.clone();
            self.requests.push(Request::Accept(id, accepted));
        }
    }

    fn drag_leaves(&mut self, over: Option<(WinId, u64)>) {
        if let Some((id, key)) = over
            && let Some(win) = self.at(id)
            && let Some(element) = self.wins[win].element(key)
        {
            self.dispatch_one(win, element, &Input::DragLeave);
            if let Some(win) = self.at(id) {
                self.wins[win].needs(Mark::Paint);
            }
        }
    }

    /// It left the windows of this app. What this app drags itself may come back.
    pub fn drag_left(&mut self) {
        let over = self.drag.as_mut().and_then(|drag| {
            drag.accepted = None;
            drag.over.take()
        });
        self.drag_leaves(over);
        if self
            .drag
            .as_ref()
            .is_some_and(|drag| drag.carried.is_none())
        {
            self.drag = None;
        }
    }

    /// Nothing is dragged any more.
    pub fn drag_ended(&mut self) {
        self.drag_left();
        self.drag = None;
    }

    /// It was let go. Returns who takes it, and in which form.
    pub fn drag_dropped(&mut self) -> Option<Landing> {
        let drag = self.drag.take()?;
        let landing = drag.over.zip(drag.accepted);
        let Some(((win, key), kind)) = landing else {
            self.drag_leaves(drag.over);
            return None;
        };
        let at = self.at(win).and_then(|at| self.wins[at].pointer)?;
        let data = drag.carried.and_then(|carried| carried.data(&kind));
        Some(Landing {
            win,
            key,
            at,
            kind,
            data,
            copy: false,
        })
    }

    /// Hands over what was dropped.
    pub fn land(&mut self, landing: &Landing, data: &[u8]) {
        let Some(win) = self.at(landing.win) else {
            return;
        };
        let Some(element) = self.wins[win].element(landing.key) else {
            return;
        };
        let corner = self.wins[win].elements[element].rect.origin();
        let drop = Input::Drop {
            at: landing.at.offset(-corner.x, -corner.y),
            kind: landing.kind.clone(),
            data: data.to_vec(),
            copy: landing.copy || self.mods.ctrl,
        };
        self.dispatch_one(win, element, &drop);
    }

    /// Lets go of what this app drags, where the pointer is.
    pub(super) fn drop_here(&mut self) {
        if let Some(landing) = self.drag_dropped()
            && let Some(data) = landing.data.clone()
        {
            self.land(&landing, &data);
        }
    }

    /// Draws what hangs on the pointer: an icon and a name. Returns red, green, blue and alpha.
    #[cfg_attr(not(feature = "shell"), allow(dead_code))]
    pub fn drag_picture(&mut self, scale: f32) -> Option<(Size, Vec<u8>)> {
        let carried = self.drag.as_ref()?.carried.as_ref()?;
        let mut parts = Vec::new();
        if let Some(sign) = self.drag.as_ref()?.sign {
            parts.push(View::of("", crate::Role::None, Shown(sign)).rigid());
        }
        if !carried.icon.is_empty() {
            let icon = Icon {
                name: carried.icon.clone(),
                size: self.look.size.icon_small,
                temporary: carried.temporary,
                dims: false,
            };
            parts.push(match carried.link {
                true => link_icon(icon),
                false => icon_as(icon),
            });
        }
        parts.push(
            text(carried.words.as_str())
                .text(Type::Control)
                .paddings(0.0, 3.0, 0.0, 3.0)
                .max_width(240.0),
        );
        let elements = flatten(row(parts).gap(2.0), &self.look);
        let spec = crate::app::WindowSpec::new("", "", 1.0, 1.0);
        let mut win = self.new_win(spec, super::Content::Menu, Memory::default());
        win.scale = scale;
        win.elements = elements;
        let id = win.id;
        self.wins.push(win);
        let at = self.wins.len() - 1;
        let size = self.arrange(at, None, None);
        self.wins[at].size = (
            (size.width.max(1) as f32 / scale).ceil(),
            (size.height.max(1) as f32 / scale).ceil(),
        );
        self.lay_out(at);
        self.draw(at);
        let picture = self.paint_all(id);
        self.wins.retain(|win| win.id != id);
        picture
    }
}

/// Where something was dropped.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Landing {
    win: WinId,
    key: u64,
    at: Point,
    pub kind: String,
    /// If it comes from this app. Otherwise the program it comes from has to be asked.
    pub data: Option<std::sync::Arc<[u8]>>,
    /// The program it comes from keeps it, so nothing may be moved away from there.
    pub copy: bool,
}
