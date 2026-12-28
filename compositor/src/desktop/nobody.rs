//! What happens to the session when nobody is there. Which moment comes when is counted in [`crate::away`].
//!
//! | Moment | What happens | What the next movement or key does |
//! | --- | --- | --- |
//! | The picture | The session is covered, and the lock screen draws its picture | Brings the session back, without a password. After a key, [the rest of what is typed](State::is_typed_blind) goes nowhere |
//! | The password | The session locks, as with `Super+L`. The picture stays | Brings the dialog for the password. A letter is typed into it already |
//! | The dialog for the password isn't used | The picture goes in front of it again. It also is there at once if somebody locks the session, and it isn't after sleep | As above |
//! | The displays go off | They get no signal any more, and nothing is drawn | Switches them on |
//! | Sleep | The session manager hears of it and asks logind. If that fails, [a few times more](crate::away) | Wakes the computer, if it can |
//!
//! **Locking doesn't depend on anything that could fail or be late.** The state of the lock changes in this process, before
//! anything is drawn and before any other program hears of it. The timer isn't trusted either: every touch first looks at the
//! clock, so nobody gets in because they were quicker than a timer. That clock goes on while the computer sleeps, and a computer
//! that wakes up is locked unless the owner has turned the password off, see [`State::notice_sleep`]. And no program can take the
//! picture away. Only [`State::somebody_is_there`] does, which only input and waking up lead to.

use std::{collections::BTreeSet, time::Duration};

use doma_desktop::{LockState, ToProgram, Topic};
use smithay::{
    backend::input::InputTime,
    reexports::calloop::{
        RegistrationToken,
        timer::{TimeoutAction, Timer},
    },
    utils::{Logical, Point},
};

use crate::{
    away::{self, Away, Held, Moment, Times},
    seat::{Gesture, Input},
    state::State,
    thirdparty::tablet::Pen,
};

/// Escape, both Return keys and the space bar, as in `linux/input-event-codes.h`. People wake a screen with them, and hardly any
/// password begins with one. At the picture, they bring the dialog and nothing else.
const ONLY_WAKE: [u32; 4] = [1, 28, 96, 57];

/// Whoever clicks on **Preview** or **Lock** still moves the mouse a little afterwards. The pointer has to go this far before it
/// means that somebody is there.
const NUDGE: f64 = 30.0;

/// Whoever types a password without looking is never this slow. Whoever has seen that no password is needed hardly types again
/// before that.
const IN_ONE_GO: Duration = Duration::from_secs(1);

#[derive(Debug, Default)]
pub(super) struct Nobody {
    away: Away,
    /// What the session manager knows of that keeps the computer awake.
    others: Held,
    /// Another session has the displays and the keyboard. Somebody may be busy there, and nobody here hears of it.
    elsewhere: bool,
    /// The session is locked after every sleep. The session manager says whether there is a lock screen for that, and a password.
    locks_after_sleep: bool,
    /// How long the computer had slept when that was looked at last.
    slept: Duration,
    /// And so much in addition. For tests.
    slept_in_tests: Duration,
    /// When it rings, and the timer.
    timer: Option<(Duration, RegistrationToken)>,
    /// What those who watch have heard last: the picture shows, the displays are off, and nobody uses a dialog that has no picture.
    told: (bool, bool, bool),
    /// What is still held down after it brought the session back. Letting go of it is nobody's business either.
    buttons: BTreeSet<u32>,
    fingers: BTreeSet<u32>,
    gesture: bool,
    /// Somebody has asked for the picture, and so far has the pointer moved since then.
    asked: Option<Point<f64, Logical>>,
    /// The lock screen has no picture, because its owner wants none.
    has_no_picture: bool,
    /// The last key of those that are typed without looking, see [`State::is_typed_blind`].
    typed: Option<InputTime>,
    /// How far this clock is ahead of the real one. Tests let minutes pass in no time.
    ahead: Duration,
    /// The clock only goes when somebody moves it. On a virtual screen nobody is there most of the time, and nothing may happen
    /// because of that.
    stands_still: bool,
}

/// What becomes of something a person did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Touch {
    /// It means what it always means.
    Counts,
    /// It has brought something back, and that was all.
    Wakes,
    /// A key that is typed without looking. No app gets it, but a shortcut works.
    Blind,
}

/// Whether this says that somebody is there. Letting go of a key says nothing new, and neither does a device that comes or goes:
/// a display that goes to sleep can take the keyboard that is plugged into it along.
fn is_touch(input: &Input) -> bool {
    match input {
        Input::Key { pressed, .. } | Input::Button { pressed, .. } => *pressed,
        Input::Motion { .. }
        | Input::MotionTo { .. }
        | Input::Scroll(_)
        | Input::FingerDown { .. }
        | Input::FingerMove { .. }
        | Input::Gesture(_) => true,
        Input::FingerUp { .. } | Input::FingerFrame | Input::FingerCancel => false,
        Input::Pen(pen) => !matches!(pen, Pen::Plugged(_) | Pen::Unplugged(_)),
    }
}

/// Whether somebody does more than to move something.
fn is_press(input: &Input) -> bool {
    match input {
        Input::Key { pressed, .. } | Input::Button { pressed, .. } => *pressed,
        Input::FingerDown { .. } => true,
        _ => false,
    }
}

impl Nobody {
    pub(super) fn new(stands_still: bool) -> Nobody {
        Nobody {
            stands_still,
            slept: if stands_still {
                Duration::ZERO
            } else {
                away::slept()
            },
            ..Nobody::default()
        }
    }

    /// Whether this belongs to a press that has only woken something up. A new press doesn't, even if the end of the one before
    /// never came, because its device is gone.
    fn is_rest(&mut self, input: &Input) -> bool {
        match input {
            Input::Button {
                button, pressed, ..
            } => self.buttons.remove(button) && !pressed,
            Input::FingerDown { finger, .. } => {
                self.fingers.remove(finger);
                false
            }
            Input::FingerCancel => {
                self.fingers.clear();
                false
            }
            Input::FingerMove { finger, .. } => self.fingers.contains(finger),
            Input::FingerUp { finger, .. } => self.fingers.remove(finger),
            Input::Gesture(gesture) if self.gesture => {
                self.gesture = !matches!(
                    gesture,
                    Gesture::SwipeEnd { .. } | Gesture::PinchEnd { .. } | Gesture::HoldEnd { .. }
                );
                true
            }
            _ => false,
        }
    }

    fn remember(&mut self, input: &Input) {
        match input {
            Input::Button { button, .. } => {
                self.buttons.insert(*button);
            }
            Input::FingerDown { finger, .. } | Input::FingerMove { finger, .. } => {
                self.fingers.insert(*finger);
            }
            Input::Gesture(_) => self.gesture = true,
            _ => {}
        }
    }
}

impl State {
    fn away_clock(&self) -> Duration {
        let nobody = &self.desktop.nobody;
        match nobody.stands_still {
            true => nobody.ahead,
            false => away::clock() + nobody.ahead,
        }
    }

    /// Everything counts from the start of the compositor.
    pub(super) fn start_counting(&mut self) {
        let now = self.away_clock();
        self.desktop.nobody.away.touch(now);
        if self.desktop.lock.state != LockState::Open {
            // The compositor before this one has locked it. If somebody is there, one key is enough.
            self.desktop.nobody.away.pass(Moment::PictureAgain);
        }
    }

    /// Somebody wants the picture: with `Super+L`, **Lock**, **Preview**, or `Esc` at the dialog. They are about to go.
    pub(super) fn somebody_leaves(&mut self) {
        let nobody = &mut self.desktop.nobody;
        nobody.away.pass(Moment::PictureAgain);
        nobody.asked = Some(Point::default());
    }

    /// Whether the session is locked and nobody uses the dialog for the password.
    fn leaves_dialog_alone(&self) -> bool {
        let is_time = |moment| self.desktop.nobody.away.has_passed(moment);
        let is_locked = !matches!(
            self.desktop.lock.state,
            LockState::Open | LockState::Picture
        );
        is_locked && (is_time(Moment::Picture) || is_time(Moment::PictureAgain))
    }

    /// Whether the picture is in front of everything, with a dialog behind it or without one.
    fn shows_picture(&self) -> bool {
        self.desktop.lock.state == LockState::Picture
            || !self.desktop.nobody.has_no_picture && self.leaves_dialog_alone()
    }

    /// Shows the picture as if nobody had been there for long enough. For the session manager.
    pub(super) fn preview_picture(&mut self) {
        self.show_picture();
        self.somebody_leaves();
    }

    /// The lock screen wants its picture in front of the dialog, or has none. Others have no say in that.
    pub(super) fn lock_screen_shows(&mut self, pid: Option<u32>, picture: bool) {
        let is_lock_screen = self
            .desktop
            .lock
            .screen
            .is_none_or(|screen| Some(screen) == pid);
        if !is_lock_screen {
            return tracing::warn!("A program that isn't the lock screen says what it shows.");
        }
        self.desktop.nobody.has_no_picture = !picture;
        match picture {
            true => self.somebody_leaves(),
            // The dialog is there at once, and somebody may be typing already. It is left alone after its time and not before.
            false => (self.desktop.nobody.away).take_back(Moment::PictureAgain),
        }
    }

    /// The session is open again. Another lock screen may have a picture.
    pub(super) fn forget_lock_screen(&mut self) {
        self.desktop.nobody.has_no_picture = false;
    }

    /// As if so much time had passed without a touch. For tests and virtual screens.
    pub fn pass_time(&mut self, time: Duration) {
        // Keys carry the real time, and for them these minutes are a pause, too.
        self.sees_what_is_there();
        // One moment after the other, as they would have come.
        let end = self.away_clock() + time;
        while let Some(next) = self.desktop.nobody.away.next().filter(|next| *next < end) {
            self.desktop.nobody.ahead += next.saturating_sub(self.away_clock());
            self.moments_pass();
        }
        self.desktop.nobody.ahead += end.saturating_sub(self.away_clock());
        self.moments_pass();
    }

    /// The same, but the timer hasn't rung yet. For tests.
    pub fn pass_time_unnoticed(&mut self, time: Duration) {
        self.desktop.nobody.ahead += time;
    }

    /// The computer has slept for so long, and nobody has noticed yet. For tests.
    pub fn pass_sleep(&mut self, time: Duration) {
        self.desktop.nobody.ahead += time;
        self.desktop.nobody.slept_in_tests += time;
    }

    /// Whether the session is locked whenever the computer has slept. Not if the owner has turned the password off. For the session
    /// manager, and for tests.
    pub fn lock_after_sleep(&mut self, locks: bool) {
        self.desktop.nobody.locks_after_sleep = locks;
    }

    /// Locks if the computer has slept, whatever happened before that. The session manager does so before every sleep, but
    /// logind doesn't wait for it forever, and a computer can go to sleep without asking anybody. Then this comes first after
    /// waking up: before anything is drawn, and before a key or a movement counts.
    pub(crate) fn notice_sleep(&mut self) {
        let nobody = &mut self.desktop.nobody;
        // It is no business of a virtual screen that the computer slept.
        let real = if nobody.stands_still {
            Duration::ZERO
        } else {
            away::slept()
        };
        let slept = real + nobody.slept_in_tests;
        // The two clocks behind that aren't read in the same moment.
        if slept.saturating_sub(nobody.slept) < Duration::from_millis(100) {
            return;
        }
        nobody.slept = slept;
        // It stood still meanwhile. The end of this turn sets it again.
        if let Some((_, late)) = nobody.timer.take() {
            self.loop_handle.remove(late);
        }
        let now = self.away_clock();
        let nobody = &mut self.desktop.nobody;
        let locks = nobody.locks_after_sleep;
        let is_late = nobody.away.take_due(now).contains(&Moment::Password);
        // Nobody is asked to sleep again because of the hours that it has just slept.
        nobody.away.touch(now);
        let has_password = nobody.away.has(Moment::Password);
        let was_picture = self.desktop.lock.state == LockState::Picture;
        if is_late || locks || was_picture && has_password {
            self.lock_session();
            // Somebody has opened the lid and wants to get in, so there is no picture in front of the dialog.
            let nobody = &mut self.desktop.nobody;
            nobody.away.touch(now);
            nobody.asked = None;
        } else {
            // The owner has turned the password off. Whoever opens the lid wants to go on.
            self.end_picture();
        }
    }

    /// Whether this session has the displays and the keyboard, or another one.
    pub fn is_in_front(&mut self, is_in_front: bool) {
        self.desktop.nobody.elsewhere = !is_in_front;
    }

    /// Other times than before. For the session manager, and for tests.
    pub fn set_away_times(&mut self, times: Times) {
        self.desktop.nobody.away.set_times(times);
        self.moments_pass();
    }

    pub(super) fn keep_awake(&mut self, held: Held) {
        self.desktop.nobody.others = held;
    }

    /// Whether the displays are switched off, because nobody is there.
    pub fn displays_are_off(&self) -> bool {
        self.displays.are_off()
    }

    /// Part of the end of every turn: windows may have come or gone, or a video has ended.
    pub(super) fn settle_nobody(&mut self) {
        self.notice_sleep();
        let now = self.away_clock();
        let covered = self.is_covered();
        let others = self.desktop.nobody.others;
        let watched = !covered && (self.is_kept_awake() || self.is_shared());
        let held = Held {
            everything: watched || others.everything && !covered,
            // Behind the lock screen nobody watches anything. What asked for it still has something to do.
            sleep: others.sleep || others.everything
                // The minutes count again from the moment when somebody comes back to this session.
                || self.desktop.nobody.elsewhere,
        };
        self.desktop.nobody.away.hold(held, now);
        let is_locked = !matches!(
            self.desktop.lock.state,
            LockState::Open | LockState::Picture
        );
        self.desktop.nobody.away.set_locked(is_locked);
        self.moments_pass();
        self.set_away_timer();
        let unused = self.desktop.nobody.has_no_picture && self.leaves_dialog_alone();
        let tells = (self.shows_picture(), self.displays.are_off(), unused);
        let nobody = &mut self.desktop.nobody;
        if std::mem::replace(&mut nobody.told, tells) != tells {
            let line = self.describe_nobody();
            self.desktop.lines.tell(Topic::Away, &line);
        }
    }

    pub(super) fn describe_nobody(&self) -> ToProgram {
        let (picture, displays_off, unused) = self.desktop.nobody.told;
        ToProgram::Away {
            picture,
            displays_off,
            unused,
        }
    }

    fn set_away_timer(&mut self) {
        let nobody = &self.desktop.nobody;
        let next = nobody.away.next().filter(|_| !nobody.stands_still);
        if nobody.timer.as_ref().map(|(due, _)| *due) == next {
            return;
        }
        if let Some((_, old)) = self.desktop.nobody.timer.take() {
            self.loop_handle.remove(old);
        }
        let Some(due) = next else {
            return;
        };
        let timer = Timer::from_duration(due.saturating_sub(self.away_clock()));
        let armed = self.loop_handle.insert_source(timer, |_, _, state| {
            state.desktop.nobody.timer = None;
            state.moments_pass();
            TimeoutAction::Drop
        });
        match armed {
            Ok(timer) => self.desktop.nobody.timer = Some((due, timer)),
            Err(error) => tracing::error!("The session won't lock by itself: {error}"),
        }
    }

    /// Does what is due by now.
    fn moments_pass(&mut self) {
        let now = self.away_clock();
        for moment in self.desktop.nobody.away.take_due(now) {
            tracing::info!("Nobody is there: {moment:?}");
            match moment {
                Moment::Password => {
                    self.lock_session();
                    // It wasn't somebody with the mouse in their hand.
                    self.desktop.nobody.asked = None;
                }
                Moment::Picture => self.show_picture(),
                Moment::DisplaysOff => {
                    self.switch_displays(false);
                    self.desktop.nobody.asked = None;
                }
                // Those who watch hear of it at the end of the turn.
                Moment::PictureAgain => {}
                Moment::Sleep => self.desktop.lines.tell(Topic::Shortcuts, &ToProgram::Sleep),
            }
        }
    }

    /// Something that a person did, before anything else hears of it.
    pub(crate) fn touched(&mut self, input: &Input) -> Touch {
        self.notice_sleep();
        if self.desktop.nobody.is_rest(input) {
            return Touch::Wakes;
        }
        if self.is_typed_blind(input) {
            if is_touch(input) {
                self.somebody_is_there();
            }
            return Touch::Blind;
        }
        if !is_touch(input) {
            return Touch::Counts;
        }
        self.moments_pass();
        if self.is_nudge(input) {
            return Touch::Counts;
        }
        let showed_picture = self.shows_picture();
        let was_away = self.displays.are_off() || self.desktop.lock.state == LockState::Picture;
        self.somebody_is_there();
        if is_press(input) {
            self.ask_lock_screen();
        }
        let only_wakes = matches!(input, Input::Key { key, .. } if ONLY_WAKE.contains(key));
        // A pen that comes near does nothing yet, and what follows needs to know that it is there.
        let wakes = !matches!(input, Input::Pen(_)) && (was_away || showed_picture && only_wakes);
        if !wakes {
            return Touch::Counts;
        }
        self.desktop.nobody.remember(input);
        if let Input::Key { time, .. } = input
            && !self.is_covered()
        {
            self.desktop.nobody.typed = Some(*time);
        }
        Touch::Wakes
    }

    /// Whether this is only the hand that has just asked for the picture, and lets go of the mouse.
    fn is_nudge(&mut self, input: &Input) -> bool {
        let Some(moved) = self.desktop.nobody.asked else {
            return false;
        };
        let by = match input {
            Input::Motion { delta, .. } => *delta,
            Input::MotionTo { at, .. } => *at - self.seat.pointer_location(),
            _ => return false,
        };
        let moved = moved + by;
        self.desktop.nobody.asked = Some(moved);
        moved.x.hypot(moved.y) < NUDGE
    }

    /// Whether this is a key of somebody who types without looking. **The picture looks the same before and after a password is
    /// needed,** so people type theirs, and `Return`. If it wasn't needed, the first key brings the session back, and the rest
    /// would go to whatever window is active, such as a chat.
    ///
    /// So as long as each key follows the one before closely, no app gets any of them. The keys say themselves when they were
    /// pressed, so that a computer that is busy doesn't take them for slow, and there is no timer. A click ends it, and so does
    /// a shortcut: whoever does that has seen what is there.
    fn is_typed_blind(&mut self, input: &Input) -> bool {
        let typed = &mut self.desktop.nobody.typed;
        match input {
            Input::Key { pressed, time, .. } => {
                let since = |last: &InputTime| time.micros().saturating_sub(last.micros());
                // However long a key was held, what comes after it follows closely.
                let goes_on =
                    |last: &InputTime| !pressed || since(last) < IN_ONE_GO.as_micros() as u64;
                *typed = typed.filter(goes_on).map(|_| *time);
                typed.is_some()
            }
            Input::Button { pressed: true, .. } | Input::FingerDown { .. } => {
                *typed = None;
                false
            }
            _ => false,
        }
    }

    /// Keys mean what they always mean from now on.
    pub(crate) fn sees_what_is_there(&mut self) {
        self.desktop.nobody.typed = None;
    }

    /// Everything that only came because nobody was there goes away. A session that is locked stays locked.
    pub(crate) fn somebody_is_there(&mut self) {
        self.notice_sleep();
        self.moments_pass();
        let now = self.away_clock();
        self.desktop.nobody.away.touch(now);
        self.desktop.nobody.asked = None;
        self.end_picture();
        self.switch_displays(true);
    }
}
