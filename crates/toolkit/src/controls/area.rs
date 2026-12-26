//! A box that reacts, whatever is in it: a wallpaper to choose, a display to drag, a part of the taskbar.

use crate::{
    collections::Dropped,
    control::{Control, Cursor, Input, InputCx},
    draw::DrawCx,
    event::{Key, KeyPress, MouseButton, Phase, What},
    geometry::Point,
    look::Part,
    view::View,
};

/// Makes a [`View`] react. Made with [`View::clickable`], [`View::draggable`], [`View::with_scroll`] and
/// [`View::with_hover`], which can be combined.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Area {
    pub click: bool,
    pub drag: bool,
    pub scroll: bool,
    pub hover: bool,
    pub link: bool,
    /// The forms in which something can be dropped here.
    pub accepts: Vec<String>,
}

impl View {
    /// Tells the app [`What::Activate`] when it is clicked, or used with `Return` or `Space`, and after that
    /// [`What::Open`] for a double-click. Needs an ID, a role and a name. Looks like its surface: [`View::surface`].
    pub fn clickable(self) -> View {
        self.area(|area| area.click = true)
    }

    /// A link in a line of text: clickable, with the pointer of a link.
    pub fn as_link(self) -> View {
        self.area(|area| {
            area.click = true;
            area.link = true;
        })
        .role(accesskit::Role::Link)
    }

    /// Tells the app [`What::Drag`] while it is pulled, and [`What::Key`] for the arrow keys while it has the keyboard.
    /// It doesn't move by itself: put it somewhere else with [`View::at`].
    pub fn draggable(self) -> View {
        self.area(|area| area.drag = true)
    }

    /// Tells the app [`What::Scroll`] when the wheel turns over it.
    pub fn with_scroll(self) -> View {
        self.area(|area| area.scroll = true)
    }

    /// Tells the app [`What::Hover`] when the pointer comes and goes.
    pub fn with_hover(self) -> View {
        self.area(|area| area.hover = true)
    }

    /// Something can be dropped here, if it has one of these forms, the best first. Tells the app
    /// [`What::Drop`]. See [`FILES`](crate::FILES).
    pub fn accepts(self, forms: &[&str]) -> View {
        self.area(|area| area.accepts = forms.iter().map(|form| form.to_string()).collect())
    }

    fn area(mut self, change: impl FnOnce(&mut Area)) -> View {
        let own = self
            .control
            .as_ref()
            .and_then(|control| control.as_any().downcast_ref::<Area>())
            .cloned();
        debug_assert!(
            own.is_some() || self.control.is_none(),
            "this control reacts in its own way already: put it into a row and make that react"
        );
        if own.is_some() || self.control.is_none() {
            let mut area = own.unwrap_or_default();
            change(&mut area);
            self.control = Some(std::rc::Rc::new(area));
        }
        self
    }
}

/// Where the drag began, in pixels of the window, and whether it went far enough to be one.
#[derive(Default)]
struct Pull {
    from: Option<Point>,
    moved: bool,
    over: bool,
}

/// Whether something is dragged over it that it would take.
#[derive(Default)]
struct Landing(bool);

/// A press becomes a drag after this many logical pixels, as for windows.
fn far_enough(cx: &InputCx) -> i32 {
    cx.px(cx.look().size.window.drag_after)
}

impl Area {
    fn tell_drag(phase: Phase, by: Point, cx: &mut InputCx) {
        let scale = cx.scale();
        cx.tell(What::Drag {
            phase,
            dx: by.x as f32 / scale,
            dy: by.y as f32 / scale,
        });
    }

    fn drag(&self, input: &Input, cx: &mut InputCx) -> bool {
        let corner = cx.rect().origin();
        let on_window = |at: Point| at.offset(corner.x, corner.y);
        match input {
            Input::Press {
                button: MouseButton::Left,
                at,
                ..
            } => {
                let pull = cx.state::<Pull>();
                pull.from = Some(on_window(*at));
                pull.moved = false;
                true
            }
            Input::Move { at } => {
                let far = far_enough(cx);
                let pull = cx.state::<Pull>();
                let Some(from) = pull.from else { return false };
                let to = on_window(*at);
                let by = Point::new(to.x - from.x, to.y - from.y);
                if !pull.moved && by.x.abs() + by.y.abs() < far {
                    return true;
                }
                let begins = !std::mem::replace(&mut pull.moved, true);
                if begins {
                    Area::tell_drag(Phase::Start, Point::default(), cx);
                }
                Area::tell_drag(Phase::Move, by, cx);
                true
            }
            Input::Release { at, .. } => {
                let pull = std::mem::take(cx.state::<Pull>());
                if let Some(from) = pull.from.filter(|_| pull.moved) {
                    let to = on_window(*at);
                    Area::tell_drag(Phase::End, Point::new(to.x - from.x, to.y - from.y), cx);
                    return true;
                }
                false
            }
            Input::Lost => {
                self.give_up(cx);
                true
            }
            Input::Key(press) if press.is(Key::Escape) => self.give_up(cx),
            Input::Key(press) if is_arrow(press) => {
                cx.tell(What::Key(press.clone()));
                true
            }
            _ => false,
        }
    }

    /// Something is dragged over it, or let go there. `None` if it is about something else.
    fn dropped(&self, input: &Input, cx: &mut InputCx) -> Option<bool> {
        match input {
            Input::DragOver { kinds, .. } => {
                let kind = self.accepts.iter().find(|kind| kinds.contains(kind));
                cx.state::<Landing>().0 = kind.is_some();
                if let Some(kind) = kind {
                    cx.accept(kind.as_str());
                }
                Some(kind.is_some())
            }
            Input::DragLeave => {
                cx.state::<Landing>().0 = false;
                Some(true)
            }
            Input::Drop { at, kind, data, .. } => {
                cx.state::<Landing>().0 = false;
                let scale = cx.scale();
                let copy = cx.mods().ctrl;
                cx.tell(What::Drop(Dropped {
                    kind: kind.clone(),
                    data: data.clone(),
                    row: None,
                    group: None,
                    at: (at.x as f32 / scale, at.y as f32 / scale),
                    copy,
                }));
                Some(true)
            }
            _ => None,
        }
    }

    fn give_up(&self, cx: &mut InputCx) -> bool {
        let pull = std::mem::take(cx.state::<Pull>());
        if pull.moved {
            Area::tell_drag(Phase::Cancel, Point::default(), cx);
        }
        pull.moved
    }
}

fn is_arrow(press: &KeyPress) -> bool {
    matches!(press.key, Key::Up | Key::Down | Key::Left | Key::Right)
}

impl Control for Area {
    fn input(&self, input: &Input, cx: &mut InputCx) -> bool {
        if self.hover {
            let over = match input {
                Input::Move { .. } => true,
                Input::Leave => false,
                _ => cx.state::<Pull>().over,
            };
            if std::mem::replace(&mut cx.state::<Pull>().over, over) != over {
                cx.tell(What::Hover(over));
            }
        }
        if self.scroll
            && let Input::Wheel { dx, dy, .. } = input
        {
            let scale = cx.scale();
            cx.tell(What::Scroll {
                dx: *dx as f32 / scale,
                dy: *dy as f32 / scale,
            });
            return true;
        }
        if !self.accepts.is_empty()
            && let Some(taken) = self.dropped(input, cx)
        {
            return taken;
        }
        let dragged = self.drag && self.drag(input, cx);
        if !self.click {
            return dragged;
        }
        match input {
            Input::Press {
                button: MouseButton::Left,
                count,
                ..
            } => {
                if *count == 2 {
                    cx.tell(What::Open(0));
                }
                true
            }
            Input::Release {
                button: MouseButton::Left,
                inside,
                ..
            } => {
                if *inside && !dragged {
                    cx.tell(What::Activate);
                }
                true
            }
            Input::Key(press) if press.uses() => {
                if !press.repeat {
                    cx.tell(What::Activate);
                }
                true
            }
            _ => dragged,
        }
    }

    fn draw_over(&self, cx: &mut DrawCx) {
        if !self.accepts.is_empty() && cx.state::<Landing>().0 {
            let place = cx.rect();
            cx.focus_ring(Part::Focus, place);
        }
    }

    fn focusable(&self) -> bool {
        self.click || self.drag
    }

    fn cursor(&self) -> Cursor {
        if self.link {
            Cursor::Pointer
        } else {
            Cursor::Default
        }
    }
}
