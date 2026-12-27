//! The hand on the mouse and the keyboard: turns what a step wants into what a person would do.
//!
//! It goes the same way as input from real devices, through [`State::input`], so it can hit and miss like a person.

use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

use doma_screens::{Input, Refusal, protocol::Button};
use smithay::{
    backend::input::{Axis, AxisSource, InputTime},
    input::pointer::{AxisFrame, MotionEvent},
    utils::{Logical, Point, SERIAL_COUNTER},
};

use super::keys::{self, Stroke};
use crate::{
    seat::{BACK, FORWARD, Input as Real, LEFT, MIDDLE, RIGHT},
    state::State,
};

/// An app that says nothing about itself may take this long to draw after it got input.
const THIRD_PARTY: Duration = Duration::from_millis(100);
/// Letters that are typed in one go. An app that gets too much at once would be cut off, because its socket is full.
const AT_ONCE: usize = 500;
/// Two clicks of two steps are this far apart for the apps, in microseconds. Otherwise the second one would make a double-click.
const APART: u64 = 600_000;
/// Farther away from each other, two clicks are never a double-click.
const NEAR: f64 = 16.0;

/// What was sent last.
#[derive(Debug, Clone, Copy)]
pub(super) struct Sent {
    /// The window that got it.
    pub to: Option<u64>,
    pub frame: u64,
    pub at: Instant,
}

impl Sent {
    /// When an app that says nothing about itself has had enough time.
    pub fn enough(&self) -> Instant {
        self.at + THIRD_PARTY
    }
}

#[derive(Debug, Default)]
pub(super) struct Hand {
    /// Held down by a step.
    buttons: Vec<u32>,
    keys: Vec<u32>,
    /// What is still to be typed.
    text: VecDeque<Stroke>,
    pub sent: Option<Sent>,
    /// The time of the last event, in microseconds. Never goes back.
    clock: u64,
    /// The last press: which button, where and when.
    pressed: Option<(u32, Point<f64, Logical>, u64)>,
    /// The next press belongs to another step than the last one.
    another: bool,
    /// A button went down, and nothing has followed. What does comes at once, as from a person, so nobody has to answer yet.
    in_a_press: bool,
}

/// Which window is affected by input.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Gets {
    UnderPointer,
    Keyboard,
}

impl Hand {
    pub fn is_typing(&self) -> bool {
        !self.text.is_empty()
    }

    pub fn is_in_a_press(&self) -> bool {
        self.in_a_press
    }

    /// Whatever hasn't been typed is dropped.
    pub fn stop_typing(&mut self) {
        self.text.clear();
    }

    fn time(&mut self, state: &State) -> InputTime {
        self.clock = self.clock.max(state.now().micros());
        InputTime::from_micros(self.clock)
    }

    /// Does what a step wants. Returns which window gets it, or `None` if nothing was sent.
    pub fn act(&mut self, state: &mut State, input: &Input) -> Result<Option<Gets>, Refusal> {
        // A step begins once the one before it has an answer. If something is left, that step has failed.
        self.stop_typing();
        self.in_a_press = matches!(input, Input::Press { .. });
        match input {
            Input::Move { x, y } => {
                let at = Point::from((*x, *y));
                self.another = true;
                if state.cursor.visible && at == state.seat.pointer_location() {
                    return Ok(None);
                }
                let time = self.time(state);
                state.input(Real::MotionTo { at, time });
                Ok(Some(Gets::UnderPointer))
            }
            Input::Press { button } => {
                self.press(state, code(*button));
                Ok(Some(Gets::UnderPointer))
            }
            Input::Release { button } => {
                let button = code(*button);
                self.buttons.retain(|held| *held != button);
                self.button(state, button, false);
                Ok(Some(Gets::UnderPointer))
            }
            Input::Scroll { dx, dy } => {
                let time = self.time(state);
                // Like a device without notches: exactly this far, and it doesn't glide on.
                let mut frame = AxisFrame::new(time).source(AxisSource::Continuous);
                for (axis, way) in [(Axis::Horizontal, *dx), (Axis::Vertical, *dy)] {
                    if way != 0.0 {
                        frame = frame.value(axis, way);
                    }
                }
                state.input(Real::Scroll(frame));
                Ok(Some(Gets::UnderPointer))
            }
            Input::Keys { chord } => {
                let keys = keys::chord(state, chord)?;
                for key in &keys {
                    self.key(state, *key, true);
                }
                for key in keys.iter().rev() {
                    self.key(state, *key, false);
                }
                Ok(Some(Gets::Keyboard))
            }
            Input::Text { text } => {
                self.text = keys::text(state, text)?.into();
                self.type_on(state);
                Ok(Some(Gets::Keyboard))
            }
            Input::Hold { keys } => {
                for key in keys::modifiers(state, keys)? {
                    self.key(state, key, true);
                    self.keys.push(key);
                }
                Ok(Some(Gets::Keyboard))
            }
            Input::LetGo => {
                self.let_go(state);
                Ok(Some(Gets::Keyboard))
            }
        }
    }

    /// Types the next letters.
    pub fn type_on(&mut self, state: &mut State) {
        let next: Vec<Stroke> = self.text.drain(..self.text.len().min(AT_ONCE)).collect();
        for stroke in next {
            for key in &stroke.with {
                self.key(state, *key, true);
            }
            self.key(state, stroke.key, true);
            self.key(state, stroke.key, false);
            for key in stroke.with.iter().rev() {
                self.key(state, *key, false);
            }
        }
    }

    fn key(&mut self, state: &mut State, key: u32, pressed: bool) {
        let time = self.time(state);
        state.input(Real::Key { key, pressed, time });
    }

    fn button(&mut self, state: &mut State, button: u32, pressed: bool) {
        let time = self.time(state);
        state.input(Real::Button {
            button,
            pressed,
            time,
        });
    }

    fn press(&mut self, state: &mut State, button: u32) {
        let at = state.seat.pointer_location();
        let now = self.time(state).micros();
        if std::mem::take(&mut self.another)
            && let Some((other, before, when)) = self.pressed
            && other == button
            && (at.x - before.x).abs().max((at.y - before.y).abs()) < NEAR
        {
            self.clock = now.max(when + APART);
        }
        self.pressed = Some((button, at, self.clock));
        self.buttons.push(button);
        self.button(state, button, true);
    }

    /// Every key and button up again. What was held by them goes back to where it was.
    fn let_go(&mut self, state: &mut State) {
        if !self.buttons.is_empty() {
            state.cancel_input();
            // An app that follows the pointer by itself would take a release for a drop. It sees the pointer leave instead.
            let pointer = state.seat.pointer().clone();
            let event = MotionEvent {
                location: pointer.current_location(),
                serial: SERIAL_COUNTER.next_serial(),
                time: self.time(state),
            };
            pointer.motion(state, None, &event);
            pointer.frame(state);
            for button in std::mem::take(&mut self.buttons) {
                self.button(state, button, false);
            }
        }
        for key in std::mem::take(&mut self.keys).into_iter().rev() {
            self.key(state, key, false);
        }
    }
}

fn code(button: Button) -> u32 {
    match button {
        Button::Left => LEFT,
        Button::Right => RIGHT,
        Button::Middle => MIDDLE,
        Button::Back => BACK,
        Button::Forward => FORWARD,
    }
}
