//! `zwp_tablet_manager_v2`: tablets with a pen that knows how hard it is pressed.
//!
//! Drawing apps get the pen itself. For everything else, such as title bars, the desktop and apps that have never heard of pens, it
//! is a pointer whose tip is the left button.

use smithay::{
    backend::input::{ButtonState, InputTime, TabletToolDescriptor},
    input::{
        Seat,
        tablet::{TabletDescriptor, TabletSeatTrait, tool},
    },
    reexports::wayland_server::{DisplayHandle, Resource, protocol::wl_surface::WlSurface},
    utils::{Logical, Point, SERIAL_COUNTER},
    wayland::tablet_manager::TabletManagerState,
};

use crate::{
    seat::{Input, LEFT, MIDDLE, Owner, RIGHT, Under},
    state::State,
};

pub use tool::AxisFrame;

/// The two buttons on the side of a pen, as in `linux/input-event-codes.h`.
const STYLUS: u32 = 0x14b;
const STYLUS2: u32 = 0x14c;

/// Something that happened on a tablet. Positions are on the whole desktop.
#[derive(Debug, Clone)]
pub enum Pen {
    Plugged(TabletDescriptor),
    Unplugged(TabletDescriptor),
    /// The pen came near enough to be seen.
    Near {
        tablet: TabletDescriptor,
        tool: TabletToolDescriptor,
        at: Point<f64, Logical>,
        axes: AxisFrame,
        time: InputTime,
    },
    Move {
        tool: TabletToolDescriptor,
        at: Point<f64, Logical>,
        /// Only what has changed.
        axes: AxisFrame,
        time: InputTime,
    },
    Away {
        tool: TabletToolDescriptor,
        time: InputTime,
    },
    Tip {
        tool: TabletToolDescriptor,
        down: bool,
        time: InputTime,
    },
    Button {
        tool: TabletToolDescriptor,
        button: u32,
        pressed: bool,
        time: InputTime,
    },
}

#[derive(Debug)]
pub struct Tablets {
    _manager: TabletManagerState,
    /// What is pressed with the pen as a pointer. It is let go as a pointer, too.
    pressed: Vec<u32>,
    /// The tip is down in an app that knows pens, and everything goes there until it comes up.
    drawing: bool,
}

impl Tablets {
    pub(super) fn new(display: &DisplayHandle, seat: &Seat<State>) -> Self {
        // It has to be there before the first app asks for it.
        let _ = seat.tablet_seat();
        Tablets {
            _manager: TabletManagerState::new::<State>(display),
            pressed: Vec::new(),
            drawing: false,
        }
    }
}

type Tool = tool::TabletToolHandle<State>;

/// A surface, and where its corner is on the desktop.
type Focus = (WlSurface, Point<f64, Logical>);

impl State {
    pub(crate) fn pen(&mut self, pen: Pen) {
        let tablets = self.seat.handle().tablet_seat();
        match pen {
            Pen::Plugged(tablet) => {
                tablets.add_wp_tablet(&self.display_handle, &tablet);
            }
            Pen::Unplugged(tablet) => {
                tablets.remove_tablet(&tablet);
                if tablets.count_tablets() == 0 {
                    tablets.clear_tools();
                }
                self.lift_pen(InputTime::now());
            }
            Pen::Near {
                tablet,
                tool,
                at,
                axes,
                time,
            } => {
                let display = self.display_handle.clone();
                let tool = tablets
                    .get_tool(&tool)
                    .unwrap_or_else(|| tablets.add_wp_tool(self, &display, &tool));
                let Some(tablet) = tablets.get_tablet(&tablet) else {
                    return;
                };
                let focus = self.point_with_pen(&tool, at, time);
                tool.proximity_in(
                    self,
                    focus,
                    tablet,
                    &tool::ProximityInEvent {
                        location: at,
                        axis: Some(axes),
                        serial: SERIAL_COUNTER.next_serial(),
                        time,
                    },
                );
                tool.frame(self, time);
            }
            Pen::Move {
                tool,
                at,
                axes,
                time,
            } => {
                let Some(tool) = tablets.get_tool(&tool) else {
                    return;
                };
                let focus = self.point_with_pen(&tool, at, time);
                tool.axis(self, axes);
                tool.motion(
                    self,
                    focus,
                    &tool::MotionEvent {
                        location: at,
                        serial: SERIAL_COUNTER.next_serial(),
                        time,
                    },
                );
                tool.frame(self, time);
            }
            Pen::Away { tool, time } => {
                self.lift_pen(time);
                if let Some(tool) = tablets.get_tool(&tool) {
                    let serial = SERIAL_COUNTER.next_serial();
                    tool.proximity_out(self, &tool::ProximityOutEvent { serial, time });
                    tool.frame(self, time);
                }
            }
            Pen::Tip { tool, down, time } => {
                let Some(tool) = tablets.get_tool(&tool) else {
                    return;
                };
                let serial = SERIAL_COUNTER.next_serial();
                match (down, self.pen_target(&tool)) {
                    (true, Some((_, owner))) => {
                        match owner {
                            Owner::Window(window) => self.activate_window(window),
                            Owner::Layer(root) => self.focus_layer(Some(root)),
                            Owner::Cover => {}
                        }
                        self.thirdparty.tablet.drawing = true;
                        tool.down(self, &tool::DownEvent { serial, time });
                    }
                    (true, None) => self.press_as_pointer(LEFT, true, time),
                    (false, _) => {
                        self.press_as_pointer(LEFT, false, time);
                        if std::mem::take(&mut self.thirdparty.tablet.drawing) {
                            tool.up(self, &tool::UpEvent { serial, time });
                        }
                    }
                }
                tool.frame(self, time);
            }
            Pen::Button {
                tool,
                button,
                pressed,
                time,
            } => {
                let as_pointer = match button {
                    STYLUS => RIGHT,
                    STYLUS2 => MIDDLE,
                    other => other,
                };
                let Some(tool) = tablets.get_tool(&tool) else {
                    return;
                };
                let known = self.thirdparty.tablet.pressed.contains(&as_pointer);
                if known || self.pen_target(&tool).is_none() {
                    return self.press_as_pointer(as_pointer, pressed, time);
                }
                let state = if pressed {
                    ButtonState::Pressed
                } else {
                    ButtonState::Released
                };
                let serial = SERIAL_COUNTER.next_serial();
                tool.button(
                    self,
                    &tool::ButtonEvent {
                        serial,
                        button,
                        state,
                        time,
                    },
                );
                tool.frame(self, time);
            }
        }
    }

    /// The surface under the pen, if its app knows pens.
    fn pen_target(&self, tool: &Tool) -> Option<(Focus, Owner)> {
        if !self.thirdparty.tablet.pressed.is_empty() {
            return None;
        }
        let Under::Surface {
            surface,
            corner,
            of,
        } = self.under(self.seat.pointer_location())
        else {
            return None;
        };
        let client = surface.client()?;
        tool.client_tools(&client).next()?;
        Some(((surface, corner), of))
    }

    /// Moves the pointer along, and returns the surface that gets the pen instead of it.
    fn point_with_pen(
        &mut self,
        tool: &Tool,
        at: Point<f64, Logical>,
        time: InputTime,
    ) -> Option<Focus> {
        if self.thirdparty.tablet.drawing {
            self.hide_pointer_behind_pen(at, time);
            let target = self.under(at);
            return match target {
                Under::Surface {
                    surface, corner, ..
                } => Some((surface, corner)),
                _ => None,
            };
        }
        self.redraw_pointer();
        self.seat.pointer().set_location(at);
        match self.pen_target(tool) {
            Some((focus, _)) => {
                self.hide_pointer_behind_pen(at, time);
                Some(focus)
            }
            None => {
                self.layout_changed();
                self.input(Input::MotionTo { at, time });
                None
            }
        }
    }

    /// The app hears of the pen and not of a pointer as well, or it would do everything twice.
    fn hide_pointer_behind_pen(&mut self, at: Point<f64, Logical>, time: InputTime) {
        let pointer = self.seat.pointer().clone();
        self.redraw_pointer();
        self.cursor.visible = true;
        pointer.motion(
            self,
            None,
            &smithay::input::pointer::MotionEvent {
                location: at,
                serial: SERIAL_COUNTER.next_serial(),
                time,
            },
        );
        pointer.frame(self);
        self.redraw_pointer();
    }

    fn press_as_pointer(&mut self, button: u32, down: bool, time: InputTime) {
        let pressed = &mut self.thirdparty.tablet.pressed;
        if down {
            pressed.push(button);
        } else if let Some(index) = pressed.iter().position(|other| *other == button) {
            pressed.remove(index);
        } else {
            return;
        }
        self.input(Input::Button {
            button,
            pressed: down,
            time,
        });
    }

    /// The pen is out of reach. Nothing stays pressed.
    fn lift_pen(&mut self, time: InputTime) {
        self.thirdparty.tablet.drawing = false;
        for button in self.thirdparty.tablet.pressed.clone() {
            self.press_as_pointer(button, false, time);
        }
    }
}
