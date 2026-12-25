//! From an event of libinput to [`Input`]. Generic over the backend, so that a test can make up its own events.

use smithay::{
    backend::input::{
        AbsolutePositionEvent, Axis, AxisSource, ButtonState, Event, GestureBeginEvent,
        GestureEndEvent, GesturePinchUpdateEvent, GestureSwipeUpdateEvent, InputBackend,
        InputEvent, KeyState, KeyboardKeyEvent, PointerAxisEvent, PointerButtonEvent,
        PointerMotionEvent, ProximityState, TabletToolButtonEvent, TabletToolEvent,
        TabletToolProximityEvent, TabletToolTipEvent, TabletToolTipState, TouchEvent,
    },
    input::{pointer::AxisFrame, tablet::TabletDescriptor},
    utils::{Logical, Point, Rectangle, Size, Transform},
};

use crate::{
    seat::{Gesture, Input},
    thirdparty::tablet::{AxisFrame as AxisFrameOfPen, Pen},
};

/// The part of the desktop that a touchscreen or a pen covers: one display.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Area {
    /// On the desktop.
    pub place: Rectangle<i32, Logical>,
    /// How the picture is turned on the panel. The device is fixed to the panel and doesn't turn with it.
    pub turned: Transform,
}

impl Area {
    /// The panel's own size, before the picture is turned.
    fn panel(&self) -> Size<i32, Logical> {
        self.turned.invert().transform_size(self.place.size)
    }

    /// Where on the desktop this place of the panel is. Counted from the panel's own top left corner, from 0 to 1.
    pub fn find(&self, part: (f64, f64)) -> Point<f64, Logical> {
        let panel = self.panel().to_f64();
        let on_panel = (part.0 * panel.w, part.1 * panel.h).into();
        self.turn(on_panel)
    }

    fn turn(&self, on_panel: Point<f64, Logical>) -> Point<f64, Logical> {
        let turned = self
            .turned
            .transform_point_in(on_panel, &self.panel().to_f64());
        turned + self.place.loc.to_f64()
    }
}

/// How far one notch of a wheel scrolls if the device doesn't say, in logical pixels.
const NOTCH: f64 = 15.0;

/// What a person did. `area` says where on the desktop a device with absolute positions is. Without one, it is ignored.
pub fn translate<B: InputBackend>(
    event: InputEvent<B>,
    area: impl Fn(&B::Device) -> Option<Area>,
) -> Vec<Input> {
    match event {
        InputEvent::Keyboard { event } => vec![Input::Key {
            // Smithay counts like X11, 8 higher than the kernel.
            key: event.key_code().raw().saturating_sub(8),
            pressed: event.state() == KeyState::Pressed,
            time: event.time(),
        }],
        InputEvent::PointerMotion { event } => vec![Input::Motion {
            delta: event.delta(),
            unaccelerated: event.delta_unaccel(),
            time: event.time(),
        }],
        InputEvent::PointerMotionAbsolute { event } => place::<B, _>(&event, area)
            .map(|at| Input::MotionTo {
                at,
                time: event.time(),
            })
            .into_iter()
            .collect(),
        InputEvent::PointerButton { event } => vec![Input::Button {
            button: event.button_code(),
            pressed: event.state() == ButtonState::Pressed,
            time: event.time(),
        }],
        InputEvent::PointerAxis { event } => vec![Input::Scroll(scroll::<B>(&event))],
        InputEvent::TouchDown { event } => place::<B, _>(&event, area)
            .map(|at| Input::FingerDown {
                finger: finger::<B>(&event),
                at,
                time: event.time(),
            })
            .into_iter()
            .collect(),
        InputEvent::TouchMotion { event } => place::<B, _>(&event, area)
            .map(|at| Input::FingerMove {
                finger: finger::<B>(&event),
                at,
                time: event.time(),
            })
            .into_iter()
            .collect(),
        InputEvent::TouchUp { event } => vec![Input::FingerUp {
            finger: finger::<B>(&event),
            time: event.time(),
        }],
        InputEvent::TouchFrame { .. } => vec![Input::FingerFrame],
        InputEvent::TouchCancel { .. } => vec![Input::FingerCancel],

        // A pen. `crate::thirdparty::tablet` makes a pointer of it for apps that don't know pens.
        InputEvent::TabletToolAxis { event } => place::<B, _>(&event, area)
            .map(|at| {
                Input::Pen(Pen::Move {
                    tool: event.tool(),
                    at,
                    axes: axes::<B>(&event),
                    time: event.time(),
                })
            })
            .into_iter()
            .collect(),
        InputEvent::TabletToolProximity { event } => match event.state() {
            ProximityState::In => place::<B, _>(&event, area)
                .map(|at| {
                    Input::Pen(Pen::Near {
                        tablet: TabletDescriptor::from(&event.device()),
                        tool: event.tool(),
                        at,
                        axes: axes::<B>(&event),
                        time: event.time(),
                    })
                })
                .into_iter()
                .collect(),
            ProximityState::Out => vec![Input::Pen(Pen::Away {
                tool: event.tool(),
                time: event.time(),
            })],
        },
        InputEvent::TabletToolTip { event } => {
            // Where it came down, and how hard. The tip itself carries both.
            let mut inputs: Vec<Input> = place::<B, _>(&event, area)
                .map(|at| {
                    Input::Pen(Pen::Move {
                        tool: event.tool(),
                        at,
                        axes: axes::<B>(&event),
                        time: event.time(),
                    })
                })
                .into_iter()
                .collect();
            inputs.push(Input::Pen(Pen::Tip {
                tool: event.tool(),
                down: event.tip_state() == TabletToolTipState::Down,
                time: event.time(),
            }));
            inputs
        }
        InputEvent::TabletToolButton { event } => vec![Input::Pen(Pen::Button {
            tool: event.tool(),
            button: event.button(),
            pressed: event.button_state() == ButtonState::Pressed,
            time: event.time(),
        })],

        InputEvent::GestureSwipeBegin { event } => vec![Input::Gesture(Gesture::SwipeBegin {
            fingers: event.fingers(),
            time: event.time(),
        })],
        InputEvent::GestureSwipeUpdate { event } => vec![Input::Gesture(Gesture::SwipeUpdate {
            delta: event.delta(),
            time: event.time(),
        })],
        InputEvent::GestureSwipeEnd { event } => vec![Input::Gesture(Gesture::SwipeEnd {
            cancelled: event.cancelled(),
            time: event.time(),
        })],
        InputEvent::GesturePinchBegin { event } => vec![Input::Gesture(Gesture::PinchBegin {
            fingers: event.fingers(),
            time: event.time(),
        })],
        InputEvent::GesturePinchUpdate { event } => vec![Input::Gesture(Gesture::PinchUpdate {
            delta: event.delta(),
            scale: event.scale(),
            rotation: event.rotation(),
            time: event.time(),
        })],
        InputEvent::GesturePinchEnd { event } => vec![Input::Gesture(Gesture::PinchEnd {
            cancelled: event.cancelled(),
            time: event.time(),
        })],
        InputEvent::GestureHoldBegin { event } => vec![Input::Gesture(Gesture::HoldBegin {
            fingers: event.fingers(),
            time: event.time(),
        })],
        InputEvent::GestureHoldEnd { event } => vec![Input::Gesture(Gesture::HoldEnd {
            cancelled: event.cancelled(),
            time: event.time(),
        })],
        // Devices and the lid are the backend's business. The pads of drawing tablets have no meaning here.
        _ => Vec::new(),
    }
}

fn finger<B: InputBackend>(event: &impl TouchEvent<B>) -> u32 {
    // A screen that knows only one finger gives it no number.
    i32::from(event.slot()).max(0) as u32
}

/// What has changed about how a pen is held.
fn axes<B: InputBackend>(event: &impl TabletToolEvent<B>) -> AxisFrameOfPen {
    AxisFrameOfPen {
        pressure: event.pressure_has_changed().then(|| event.pressure()),
        distance: event.distance_has_changed().then(|| event.distance()),
        tilt: event.tilt_has_changed().then(|| event.tilt()),
        rotation: event.rotation_has_changed().then(|| event.rotation()),
        slider: event.slider_has_changed().then(|| event.slider_position()),
        wheel: event
            .wheel_has_changed()
            .then(|| (event.wheel_delta(), event.wheel_delta_discrete())),
    }
}

/// Where on the desktop this is.
fn place<B: InputBackend, E: AbsolutePositionEvent<B>>(
    event: &E,
    area: impl Fn(&B::Device) -> Option<Area>,
) -> Option<Point<f64, Logical>> {
    let area = area(&event.device())?;
    Some(area.turn(event.position_transformed(area.panel())))
}

fn scroll<B: InputBackend>(event: &B::PointerAxisEvent) -> AxisFrame {
    let mut frame = AxisFrame::new(event.time()).source(event.source());
    for axis in [Axis::Horizontal, Axis::Vertical] {
        let notches = event.amount_v120(axis);
        let Some(amount) = event
            .amount(axis)
            .or_else(|| notches.map(|notches| notches / 120.0 * NOTCH))
        else {
            continue;
        };
        if amount != 0.0 {
            frame = frame
                .relative_direction(axis, event.relative_direction(axis))
                .value(axis, amount);
            if let Some(notches) = notches {
                frame = frame.v120(axis, notches as i32);
            }
        } else if event.source() == AxisSource::Finger {
            // The fingers were lifted. Apps let the content glide from here.
            frame = frame.stop(axis);
        }
    }
    frame
}

#[cfg(test)]
mod tests {
    use super::*;
    use smithay::{
        backend::input::{
            AxisRelativeDirection, Device, DeviceCapability, InputTime, Keycode,
            PointerMotionAbsoluteEvent, TouchCancelEvent, TouchDownEvent, TouchFrameEvent,
            TouchMotionEvent, TouchSlot, TouchUpEvent, UnusedEvent,
        },
        utils::Raw,
    };

    /// A device that exists only here.
    #[derive(Debug, Clone, PartialEq, Eq, Hash)]
    struct Toy;

    impl Device for Toy {
        fn id(&self) -> String {
            "toy".into()
        }
        fn name(&self) -> String {
            "Toy".into()
        }
        fn has_capability(&self, _: DeviceCapability) -> bool {
            true
        }
        fn usb_id(&self) -> Option<(u32, u32)> {
            None
        }
        fn syspath(&self) -> Option<std::path::PathBuf> {
            None
        }
    }

    /// Any event: each kind reads what it needs.
    #[derive(Debug, Default)]
    struct Toyed {
        key: u32,
        down: bool,
        at: (f64, f64),
        amounts: [Option<f64>; 2],
        notches: [Option<f64>; 2],
        finger: bool,
    }

    struct Toys;

    const TIME: u64 = 1_234_567;

    impl Event<Toys> for Toyed {
        fn time(&self) -> InputTime {
            InputTime::from_micros(TIME)
        }
        fn device(&self) -> Toy {
            Toy
        }
    }

    impl KeyboardKeyEvent<Toys> for Toyed {
        fn key_code(&self) -> Keycode {
            Keycode::new(self.key + 8)
        }
        fn state(&self) -> KeyState {
            match self.down {
                true => KeyState::Pressed,
                false => KeyState::Released,
            }
        }
        fn count(&self) -> u32 {
            1
        }
    }

    fn index(axis: Axis) -> usize {
        usize::from(axis == Axis::Vertical)
    }

    impl PointerAxisEvent<Toys> for Toyed {
        fn amount(&self, axis: Axis) -> Option<f64> {
            self.amounts[index(axis)]
        }
        fn amount_v120(&self, axis: Axis) -> Option<f64> {
            self.notches[index(axis)]
        }
        fn source(&self) -> AxisSource {
            match self.finger {
                true => AxisSource::Finger,
                false => AxisSource::Wheel,
            }
        }
        fn relative_direction(&self, _: Axis) -> AxisRelativeDirection {
            AxisRelativeDirection::Identical
        }
    }

    impl AbsolutePositionEvent<Toys> for Toyed {
        fn position(&self) -> Point<f64, Raw> {
            self.at.into()
        }
        fn x(&self) -> f64 {
            self.at.0
        }
        fn y(&self) -> f64 {
            self.at.1
        }
        fn x_transformed(&self, width: i32) -> f64 {
            self.at.0 * f64::from(width)
        }
        fn y_transformed(&self, height: i32) -> f64 {
            self.at.1 * f64::from(height)
        }
    }

    impl TouchEvent<Toys> for Toyed {
        fn slot(&self) -> TouchSlot {
            TouchSlot::from((self.key > 0).then_some(self.key))
        }
    }

    impl TouchDownEvent<Toys> for Toyed {}
    impl TouchMotionEvent<Toys> for Toyed {}
    impl TouchUpEvent<Toys> for Toyed {}
    impl TouchCancelEvent<Toys> for Toyed {}
    impl TouchFrameEvent<Toys> for Toyed {}
    impl PointerMotionAbsoluteEvent<Toys> for Toyed {}

    impl InputBackend for Toys {
        type Device = Toy;
        type KeyboardKeyEvent = Toyed;
        type PointerAxisEvent = Toyed;
        type PointerButtonEvent = UnusedEvent;
        type PointerMotionEvent = UnusedEvent;
        type PointerMotionAbsoluteEvent = Toyed;
        type GestureSwipeBeginEvent = UnusedEvent;
        type GestureSwipeUpdateEvent = UnusedEvent;
        type GestureSwipeEndEvent = UnusedEvent;
        type GesturePinchBeginEvent = UnusedEvent;
        type GesturePinchUpdateEvent = UnusedEvent;
        type GesturePinchEndEvent = UnusedEvent;
        type GestureHoldBeginEvent = UnusedEvent;
        type GestureHoldEndEvent = UnusedEvent;
        type TouchDownEvent = Toyed;
        type TouchUpEvent = Toyed;
        type TouchMotionEvent = Toyed;
        type TouchCancelEvent = Toyed;
        type TouchFrameEvent = Toyed;
        type TabletToolAxisEvent = UnusedEvent;
        type TabletToolProximityEvent = UnusedEvent;
        type TabletToolTipEvent = UnusedEvent;
        type TabletToolButtonEvent = UnusedEvent;
        type SwitchToggleEvent = UnusedEvent;
        type SpecialEvent = UnusedEvent;
        type TabletPadButtonEvent = UnusedEvent;
        type TabletPadRingEvent = UnusedEvent;
        type TabletPadStripEvent = UnusedEvent;
    }

    fn one(event: InputEvent<Toys>, area: Option<Area>) -> Input {
        let mut inputs = translate(event, |_| area);
        assert_eq!(inputs.len(), 1);
        inputs.remove(0)
    }

    #[test]
    fn keys_are_counted_like_the_kernel_does() {
        let event = Toyed {
            key: 30,
            down: true,
            ..Toyed::default()
        };
        let input = one(InputEvent::Keyboard { event }, None);
        let Input::Key { key, pressed, time } = input else {
            panic!("{input:?}");
        };
        assert_eq!((key, pressed, time.micros()), (30, true, TIME));
    }

    #[test]
    fn a_finger_lands_where_it_touches_however_the_display_is_turned() {
        // The panel is 200 × 100, and the finger is near its top left corner.
        for (turned, size, wanted) in [
            (Transform::Normal, (200, 100), (1020.0, 10.0)),
            (Transform::_180, (200, 100), (1180.0, 90.0)),
            (Transform::_90, (100, 200), (1090.0, 20.0)),
            (Transform::_270, (100, 200), (1010.0, 180.0)),
        ] {
            let area = Area {
                place: Rectangle::new((1000, 0).into(), size.into()),
                turned,
            };
            let event = Toyed {
                at: (0.1, 0.1),
                key: 2,
                ..Toyed::default()
            };
            let input = one(InputEvent::TouchDown { event }, Some(area));
            let Input::FingerDown { finger, at, .. } = input else {
                panic!("{input:?}");
            };
            assert_eq!(finger, 2);
            assert!(
                (at.x - wanted.0).abs() < 1e-9 && (at.y - wanted.1).abs() < 1e-9,
                "{turned:?}: {at:?} instead of {wanted:?}"
            );
        }
    }

    #[test]
    fn a_touchscreen_without_a_display_does_nothing() {
        let event = Toyed::default();
        assert!(translate(InputEvent::<Toys>::TouchDown { event }, |_| None).is_empty());
        let event = Toyed::default();
        assert!(
            translate(InputEvent::<Toys>::PointerMotionAbsolute { event }, |_| {
                None
            })
            .is_empty()
        );
    }

    #[test]
    fn a_wheel_and_two_fingers_scroll_differently() {
        let wheel = Toyed {
            notches: [None, Some(-120.0)],
            ..Toyed::default()
        };
        let Input::Scroll(frame) = one(InputEvent::PointerAxis { event: wheel }, None) else {
            panic!("no scrolling");
        };
        assert_eq!(frame.axis, (0.0, -NOTCH));
        assert_eq!(frame.v120, Some((0, -120)));
        assert_eq!(frame.stop, (false, false));

        let lifted = Toyed {
            amounts: [None, Some(0.0)],
            finger: true,
            ..Toyed::default()
        };
        let Input::Scroll(frame) = one(InputEvent::PointerAxis { event: lifted }, None) else {
            panic!("no scrolling");
        };
        assert_eq!(frame.stop, (false, true));
        assert_eq!(frame.v120, None);
    }
}
