//! Layouts of displays: the ones that were confirmed, and one that is only tried.
//!
//! A layout that nobody can see is never a trap. [`State::try_displays`] shows it for a while, and **the compositor goes back
//! by itself**, whether the program that asked is still there or not. Only [`State::keep_displays`] ends the countdown. This is
//! the same with every backend, so a virtual screen can test it.

use std::{collections::BTreeMap, time::Duration};

use doma_desktop::Screen;
use doma_profile::Projection;
use doma_screens::protocol::Display;
use smithay::{
    output::Output,
    reexports::calloop::{
        RegistrationToken,
        timer::{TimeoutAction, Timer},
    },
};

use super::{Backend, BackendError, drm::layout::Wish};
use crate::{notice::Notice, state::State};

/// A trial that ends before anybody can look is as bad as one that never ends.
const SHORTEST: Duration = Duration::from_secs(1);
const LONGEST: Duration = Duration::from_secs(300);

/// What [`State`] knows about trials.
#[derive(Debug, Default)]
pub struct Trials {
    running: Option<Trial>,
    /// The last one ended without a yes.
    ran_out: bool,
}

#[derive(Debug)]
struct Trial {
    /// What to go back to: the layout before the first trial, if there were several without a yes.
    before: Vec<Display>,
    /// What was plugged in and off then.
    off: Vec<String>,
    /// What somebody had wished for, also for displays that aren't there.
    wish: Wish,
    /// What showed on several displays, if that is what is tried. The taskbar asks about it, and nobody else.
    was: Option<Projection>,
    until: Duration,
    timer: RegistrationToken,
}

impl State {
    /// Shows a layout and goes back to the one before unless [`State::keep_displays`] is called in time. It may leave no
    /// display on at all. While another layout is on trial, the time starts anew, and it still goes back to where the first
    /// trial began.
    pub fn try_displays(
        &mut self,
        displays: Vec<Display>,
        time: Duration,
    ) -> Result<(), BackendError> {
        self.on_trial(time, None, |backend, state| {
            super::check(&displays)?;
            backend.set_displays(state, displays)
        })
    }

    /// Shows something else on several displays, and goes back like [`State::try_displays`]. For whatever makes a display dark: it
    /// can be the only one that somebody sees.
    pub fn try_projection(&mut self, show: Projection, time: Duration) -> Result<(), BackendError> {
        let was = match &self.trials.running {
            // A layout that was moved can't be confirmed any more.
            Some(Trial { was: None, .. }) => {
                self.end_trial();
                self.projection()
            }
            Some(trial) => trial.was,
            None => self.projection(),
        };
        self.on_trial(time, was, |backend, state| backend.project(state, show))
    }

    fn on_trial(
        &mut self,
        time: Duration,
        was: Option<Projection>,
        change: impl FnOnce(&mut dyn Backend, &mut State) -> Result<(), BackendError>,
    ) -> Result<(), BackendError> {
        let (before, off, wish) = match &self.trials.running {
            Some(trial) => (trial.before.clone(), trial.off.clone(), trial.wish.clone()),
            None => {
                let before = self.displays.described();
                let mut off: Vec<String> = self
                    .screens()
                    .into_iter()
                    // Behind a closed lid it isn't off. It comes back with the lid.
                    .filter(|screen| !screen.closed)
                    .map(|screen| screen.name)
                    .collect();
                off.retain(|name| before.iter().all(|display| display.name != *name));
                let copies: Vec<String> = self.displays.copies().map(Output::name).collect();
                off.retain(|name| !copies.contains(name));
                let wish = self.backend.as_ref().map(|backend| backend.wish());
                (before, off, wish.unwrap_or_default())
            }
        };
        let time = time.clamp(SHORTEST, LONGEST);
        // First the way back. A layout without one is not shown at all.
        let timer = self
            .loop_handle
            .insert_source(Timer::from_duration(time), |_, _, state| {
                tracing::info!("Nobody confirmed the new display layout, so the previous one is back");
                state.go_back(true);
                TimeoutAction::Drop
            })
            .map_err(|error| {
                BackendError::Trial(format!(
                    "The new display layout isn't shown, because nothing would bring the old one back: {error}"
                ))
            })?;
        if let Err(error) = self.with_backend(change) {
            // An earlier trial goes on as if nobody had asked.
            self.loop_handle.remove(timer);
            return Err(error);
        }
        let trial = Trial {
            before,
            off,
            wish,
            was,
            until: Duration::from(self.clock.now()) + time,
            timer,
        };
        self.trials.ran_out = false;
        if let Some(earlier) = self.trials.running.replace(trial) {
            self.loop_handle.remove(earlier.timer);
        }
        self.tell(Notice::DisplaysChanged);
        Ok(())
    }

    /// The layout on trial stays.
    pub fn keep_displays(&mut self) -> Result<(), BackendError> {
        self.no_trial()?;
        self.forget_trial();
        self.tell(Notice::DisplaysChanged);
        Ok(())
    }

    /// Goes back to the layout before the trial at once.
    pub fn drop_displays(&mut self) -> Result<(), BackendError> {
        self.no_trial()?;
        self.go_back(false);
        Ok(())
    }

    fn no_trial(&self) -> Result<(), BackendError> {
        match (&self.trials.running, self.trials.ran_out) {
            (Some(_), _) => Ok(()),
            (None, true) => Err(BackendError::Trial(
                "The time was up, so the previous layout is back.".into(),
            )),
            (None, false) => Err(BackendError::Trial(
                "There is no new display layout to confirm.".into(),
            )),
        }
    }

    /// How long a layout is still on trial. `None` if everything is confirmed.
    pub fn displays_on_trial(&self) -> Option<Duration> {
        let trial = self.trials.running.as_ref()?;
        Some(trial.until.saturating_sub(self.clock.now().into()))
    }

    /// What showed on several displays before the trial, if that is what is tried.
    pub fn projection_before_trial(&self) -> Option<Projection> {
        self.trials.running.as_ref()?.was
    }

    /// What is plugged in, whether it is on or not, and what it can show.
    pub fn screens(&self) -> Vec<Screen> {
        let screens = self.backend.as_ref().map(|backend| backend.screens(self));
        let mut screens = screens.unwrap_or_default();
        // As people count them: the first one has the taskbar.
        screens.sort_by_key(|screen| self.displays.turn(&screen.name));
        screens
    }

    /// The layout from the profile. In contrast to [`State::set_displays`], it may name displays that aren't plugged in. Their
    /// places are remembered. A display that nobody has mentioned is on. `together` is what shows on several displays, by
    /// [`Projection::of`] them. Without it, that stays as it is.
    pub fn prefer_displays(
        &mut self,
        displays: Vec<Display>,
        off: Vec<String>,
        together: Option<BTreeMap<String, Projection>>,
    ) -> Result<(), BackendError> {
        if let Some(trial) = &self.trials.running {
            let mut wish = trial.wish.clone();
            wish.change(displays.clone(), off.clone(), together.clone());
            // The profile has got what somebody said yes to a moment ago, and they are trying the next one already.
            if wish == trial.wish {
                return Ok(());
            }
        }
        self.with_backend(|backend, state| {
            super::check(&displays)?;
            backend.prefer_displays(state, displays, off, together)
        })?;
        self.confirmed();
        Ok(())
    }

    /// Makes the displays warmer for the evening. `None` is the ordinary light, and so is everything above 6500 kelvin. Returns
    /// whether all displays can do it.
    pub fn set_warmth(&mut self, kelvin: Option<u32>) -> bool {
        self.displays.warmth = kelvin;
        match &mut self.backend {
            Some(backend) => backend.set_warmth(kelvin),
            None => false,
        }
    }

    /// A layout was set that needs no countdown.
    pub(super) fn confirmed(&mut self) {
        self.trials.ran_out = false;
        if self.forget_trial() {
            self.tell(Notice::DisplaysChanged);
        }
    }

    fn forget_trial(&mut self) -> bool {
        let trial = self.trials.running.take();
        if let Some(trial) = &trial {
            self.loop_handle.remove(trial.timer);
        }
        trial.is_some()
    }

    /// Goes back at once, if there is a trial.
    pub(super) fn end_trial(&mut self) {
        self.go_back(false);
    }

    fn go_back(&mut self, ran_out: bool) {
        let Some(trial) = self.trials.running.take() else {
            return;
        };
        self.loop_handle.remove(trial.timer);
        self.trials.ran_out = ran_out;
        let Trial {
            before, off, wish, ..
        } = trial;
        if let Err(error) =
            self.with_backend(|backend, state| backend.restore_displays(state, before, off, &wish))
        {
            tracing::error!("The previous display layout can't come back: {error}");
        }
        self.tell(Notice::DisplaysChanged);
    }
}
