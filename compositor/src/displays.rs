//! Displays: which ones there are, when each of them draws, and which surfaces are on them.
//!
//! A backend makes an [`Output`], sets its mode, scale, rotation and place with [`configure`], and hands it over with
//! [`State::add_display`]. From then on the display draws when something asks for it and not otherwise, as described in
//! [`crate::frame`].

use std::time::Duration;

use doma_screens::protocol::Display;
use smithay::{
    backend::renderer::element::RenderElementStates,
    desktop::{
        layer_map_for_output,
        utils::{OutputPresentationFeedback, bbox_from_surface_tree, with_surfaces_surface_tree},
    },
    output::{Mode, Output, Scale},
    reexports::{
        calloop::{
            RegistrationToken,
            timer::{TimeoutAction, Timer},
        },
        wayland_protocols::wp::presentation_time::server::wp_presentation_feedback,
        wayland_server::{backend::GlobalId, protocol::wl_surface::WlSurface},
    },
    utils::{Clock, IsAlive, Logical, Monotonic, Point, Rectangle, Time, Transform},
    wayland::{
        compositor::send_surface_state, fractional_scale::with_fractional_scale,
        presentation::Refresh,
    },
};

use crate::{
    backend::drm::layout::Plugged,
    notice::Notice,
    pace::{Drawn, Pace},
    scene::Item,
    state::State,
};

/// One display and its clock.
#[derive(Debug)]
struct Entry {
    output: Output,
    /// It shows the same as this one. No program knows of it, and it has no place of its own on the desktop.
    same_as: Option<Output>,
    /// `None` for one that no program knows of.
    global: Option<GlobalId>,
    pace: Pace,
    /// Counts what this display has shown.
    sequence: u64,
    timer: Option<RegistrationToken>,
    /// Changes the pointer's picture if it moves by itself.
    animation: Option<RegistrationToken>,
    /// Who wants to know when the last picture was on the screen.
    feedback: Option<OutputPresentationFeedback>,
    /// The last drawing was the cover.
    drew_cover: bool,
    /// And it is on the screen.
    shows_cover: bool,
}

impl Entry {
    fn new(output: Output, same_as: Option<Output>) -> Self {
        let refresh = output.current_mode().map_or(60_000, |mode| mode.refresh);
        Entry {
            output,
            same_as,
            global: None,
            pace: Pace::new(refresh.max(0) as u32),
            sequence: 0,
            timer: None,
            animation: None,
            feedback: None,
            drew_cover: false,
            shows_cover: false,
        }
    }

    /// The display whose part of the desktop it shows.
    fn shows(&self) -> &Output {
        self.same_as.as_ref().unwrap_or(&self.output)
    }
}

/// The far edge of a display already belongs to the next one, and this is just inside.
const INSIDE: f64 = 1.0 / 256.0;

/// Display numbering stays stable even when the owner chooses another one for sign-in.
#[derive(Debug, Default)]
pub struct Displays {
    pub(crate) main: Option<String>,
    /// In the order of `seen`, so that a display that comes back is what it was: closing the lid makes no other one the first.
    entries: Vec<Entry>,
    /// The names of all that were ever there, in the order they came.
    seen: Vec<String>,
    /// The night light in kelvin, see [`State::set_warmth`]. Pictures don't show it, as a photo of a display would.
    pub warmth: Option<u32>,
    /// All of them are switched off, because nobody is there. Nothing is drawn meanwhile, and no app is told to go on.
    off: bool,
}

impl Displays {
    /// Prefer the chosen display if it is on. Never wait for a lid to open or a cable to be plugged in.
    pub(crate) fn password_output(&self) -> Option<&Output> {
        self.main
            .as_deref()
            .and_then(|name| self.named(name))
            .or_else(|| self.outputs().next())
    }

    /// All that are parts of the desktop.
    pub fn outputs(&self) -> impl Iterator<Item = &Output> {
        let parts = self.entries.iter().filter(|entry| entry.same_as.is_none());
        parts.map(|entry| &entry.output)
    }

    /// Those that show the same as another one.
    pub fn copies(&self) -> impl Iterator<Item = &Output> {
        let copies = self.entries.iter().filter(|entry| entry.same_as.is_some());
        copies.map(|entry| &entry.output)
    }

    /// The display whose part of the desktop this one shows: itself, unless it shows the same as another one.
    pub fn shown_on(&self, output: &Output) -> Output {
        self.entry(output)
            .map_or(output, |entry| entry.shows())
            .clone()
    }

    /// Hears of every display that is plugged in, whether it is on or not, and puts them in the order that they have in this
    /// session: as they came, and the panel of a laptop first.
    pub(crate) fn in_order(&mut self, plugged: &mut [Plugged]) {
        for display in plugged.iter() {
            if !self.seen.contains(&display.name) {
                let at = if display.built_in { 0 } else { self.seen.len() };
                self.seen.insert(at, display.name.clone());
            }
        }
        plugged.sort_by_key(|display| self.turn(&display.name));
    }

    /// The place of a display in the order of this session. One that nobody has seen yet comes last.
    pub(crate) fn turn(&self, name: &str) -> usize {
        let at = self.seen.iter().position(|seen| seen == name);
        at.unwrap_or(self.seen.len())
    }

    fn insert(&mut self, entry: Entry) {
        let name = entry.output.name();
        if !self.seen.contains(&name) {
            self.seen.push(name);
        }
        let turn = |entry: &Entry| {
            let name = entry.output.name();
            self.seen.iter().position(|seen| *seen == name)
        };
        let at = self
            .entries
            .partition_point(|other| turn(other) < turn(&entry));
        self.entries.insert(at, entry);
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn named(&self, name: &str) -> Option<&Output> {
        self.outputs().find(|output| output.name() == name)
    }

    /// The display under a spot.
    pub fn at(&self, at: Point<f64, Logical>) -> Option<&Output> {
        self.outputs()
            .find(|output| geometry(output).to_f64().contains(at))
    }

    /// The display under a spot, or the one nearest to it.
    pub fn near(&self, at: Point<f64, Logical>) -> Option<&Output> {
        self.outputs().min_by(|one, other| {
            let distance = |output: &Output| {
                let area = geometry(output).to_f64();
                let (dx, dy) = (
                    (area.loc.x - at.x)
                        .max(at.x - area.loc.x - area.size.w)
                        .max(0.0),
                    (area.loc.y - at.y)
                        .max(at.y - area.loc.y - area.size.h)
                        .max(0.0),
                );
                dx * dx + dy * dy
            };
            distance(one).total_cmp(&distance(other))
        })
    }

    /// The display that shows most of an area.
    pub fn showing(&self, area: Rectangle<i32, Logical>) -> Option<&Output> {
        self.outputs()
            .filter_map(|output| {
                let shared = geometry(output).intersection(area)?;
                Some((i64::from(shared.size.w) * i64::from(shared.size.h), output))
            })
            .max_by_key(|(pixels, _)| *pixels)
            .map(|(_, output)| output)
            .or_else(|| self.near(area.loc.to_f64()))
    }

    /// Puts a spot on the nearest display if it is on none.
    pub fn confine(&self, at: Point<f64, Logical>) -> Point<f64, Logical> {
        if self.at(at).is_some() {
            return at;
        }
        let Some(output) = self.near(at) else {
            return at;
        };
        let area = geometry(output).to_f64();
        (
            at.x.clamp(area.loc.x, area.loc.x + area.size.w - INSIDE),
            at.y.clamp(area.loc.y, area.loc.y + area.size.h - INSIDE),
        )
            .into()
    }

    /// Where the pointer gets to. It goes on to another display where one begins, and slides along the edge everywhere else.
    /// Without that, a quick movement beside a corner would end somewhere on the next display.
    pub fn slide(&self, from: Point<f64, Logical>, to: Point<f64, Logical>) -> Point<f64, Logical> {
        let (mut from, mut to) = (self.confine(from), to);
        if !(to.x.is_finite() && to.y.is_finite()) || self.at(to).is_some() {
            return to;
        }
        // Each display on the way is left once, and each direction ends at most at one edge.
        for _ in 0..self.entries.len() + 2 {
            let Some(output) = self.at(from) else { break };
            let area = geometry(output).to_f64();
            if area.contains(to) {
                return to;
            }
            let way = to - from;
            let part = |way: f64, at: f64, start: f64, end: f64| match way {
                way if way > 0.0 => (end - at) / way,
                way if way < 0.0 => (start - at) / way,
                _ => f64::INFINITY,
            };
            let (right, bottom) = (area.loc.x + area.size.w, area.loc.y + area.size.h);
            let across = part(way.x, from.x, area.loc.x, right);
            let along = part(way.y, from.y, area.loc.y, bottom);
            let sideways = across <= along;
            let edge = from + way.upscale(across.min(along).clamp(0.0, 1.0));
            // Rounded sizes can leave a gap of a pixel.
            let next = [INSIDE, 1.5].into_iter().find_map(|by| {
                let beyond = match sideways {
                    true => Point::from((edge.x + by.copysign(way.x), edge.y)),
                    false => Point::from((edge.x, edge.y + by.copysign(way.y))),
                };
                self.at(beyond).map(|_| beyond)
            });
            if let Some(beyond) = next {
                from = beyond;
                continue;
            }
            from = (
                edge.x.clamp(area.loc.x, right - INSIDE),
                edge.y.clamp(area.loc.y, bottom - INSIDE),
            )
                .into();
            match sideways {
                true => to.x = from.x,
                false => to.y = from.y,
            }
        }
        self.confine(to)
    }

    /// What a new client would hear about each display, in the words of `doma screen` and the profile.
    pub fn described(&self) -> Vec<Display> {
        self.outputs().map(describe).collect()
    }

    /// How many pictures this display has shown.
    pub fn sequence(&self, output: &Output) -> u64 {
        self.entry(output).map_or(0, |entry| entry.sequence)
    }

    /// Whether no display is drawing, about to draw, or waiting for its tick.
    pub fn at_rest(&self) -> bool {
        self.entries
            .iter()
            .all(|entry| entry.pace.phase() == crate::pace::Phase::Rest)
    }

    /// Whether something has changed that no picture shows yet.
    pub(crate) fn are_behind(&self) -> bool {
        use crate::pace::Phase;
        self.entries.iter().any(|entry| {
            matches!(
                entry.pace.phase(),
                Phase::Queued | Phase::Waiting { again: true }
            )
        })
    }

    pub(crate) fn any_queued(&self) -> bool {
        self.entries.iter().any(|entry| entry.pace.is_queued())
    }

    pub(crate) fn forget_cover(&mut self) {
        for entry in &mut self.entries {
            entry.drew_cover = false;
            entry.shows_cover = false;
        }
    }

    pub fn are_off(&self) -> bool {
        self.off
    }

    pub(crate) fn all_show_the_cover(&self) -> bool {
        // What is switched off shows nothing at all, and begins with the cover.
        self.off || self.entries.iter().all(|entry| entry.shows_cover)
    }

    fn entry(&self, output: &Output) -> Option<&Entry> {
        self.entries.iter().find(|entry| entry.output == *output)
    }

    fn entry_mut(&mut self, output: &Output) -> Option<&mut Entry> {
        self.entries
            .iter_mut()
            .find(|entry| entry.output == *output)
    }
}

/// Where a display is on the desktop, in logical pixels.
pub fn geometry(output: &Output) -> Rectangle<i32, Logical> {
    let size = output
        .current_mode()
        .map(|mode| mode.size)
        .unwrap_or_default();
    let size = output
        .current_transform()
        .transform_size(size)
        .to_f64()
        .to_logical(output.current_scale().fractional_scale())
        .to_i32_round();
    Rectangle::new(output.current_location(), size)
}

/// Sets everything a description says about a display. The size is the panel's own, before it is turned.
pub fn configure(output: &Output, display: &Display) {
    let mode = Mode {
        size: (display.width as i32, display.height as i32).into(),
        refresh: display.refresh as i32,
    };
    if let Some(old) = output.current_mode()
        && old != mode
        && output.preferred_mode() != Some(old)
    {
        output.delete_mode(old);
    }
    let scale = if display.scale.fract() == 0.0 {
        Scale::Integer(display.scale as i32)
    } else {
        Scale::Fractional(display.scale)
    };
    output.change_current_state(
        Some(mode),
        Some(rotation(display.rotation)),
        Some(scale),
        Some((display.x, display.y).into()),
    );
}

/// The other way round.
pub fn describe(output: &Output) -> Display {
    let mode = output.current_mode();
    let size = mode.map(|mode| mode.size).unwrap_or_default();
    let at = output.current_location();
    Display {
        name: output.name(),
        width: size.w.max(0) as u32,
        height: size.h.max(0) as u32,
        scale: output.current_scale().fractional_scale(),
        rotation: degrees(output.current_transform()),
        refresh: mode.map_or(0, |mode| mode.refresh.max(0) as u32),
        x: at.x,
        y: at.y,
    }
}

/// The profile turns the picture clockwise. Wayland counts the other way round.
fn rotation(degrees: u16) -> Transform {
    match degrees % 360 {
        90 => Transform::_270,
        180 => Transform::_180,
        270 => Transform::_90,
        _ => Transform::Normal,
    }
}

fn degrees(transform: Transform) -> u16 {
    match transform {
        Transform::Normal | Transform::Flipped => 0,
        Transform::_90 | Transform::Flipped90 => 270,
        Transform::_180 | Transform::Flipped180 => 180,
        Transform::_270 | Transform::Flipped270 => 90,
    }
}

/// How long a display that is gone is still announced to programs that haven't heard of it yet. Asking for something that
/// doesn't exist any more would end them.
const GRACE: Duration = Duration::from_secs(10);

impl State {
    /// A display is there. Its mode, scale, rotation and place have to be set already.
    pub fn add_display(&mut self, output: Output) {
        if self.displays.entry(&output).is_some() {
            return self.display_changed(&output);
        }
        let entry = Entry {
            global: Some(output.create_global::<State>(&self.display_handle)),
            ..Entry::new(output.clone(), None)
        };
        self.displays.insert(entry);
        self.displays_changed();
        self.redraw(&output);
    }

    /// All displays that are on from now on, with the one that each shows a copy of, and whether anything about it has changed.
    pub(crate) fn displays_are(&mut self, now: Vec<(Output, Option<Output>, bool)>) {
        let copies = |state: &State| -> Vec<(Output, Output)> {
            let entries = state.displays.entries.iter();
            entries
                .filter_map(|entry| Some((entry.output.clone(), entry.same_as.clone()?)))
                .collect()
        };
        let before = copies(self);
        let is_new = |output: &Output, same_as: &Option<Output>| match same_as {
            Some(first) => !before.contains(&(output.clone(), first.clone())),
            None => before.iter().any(|(copy, _)| copy == output),
        };
        for (output, _) in &before {
            let stays = |(one, same_as, _): &(Output, Option<Output>, bool)| {
                one == output && !is_new(one, same_as)
            };
            if !now.iter().any(stays) {
                self.remove_display(output);
            }
        }
        for (output, _, changed) in now.iter().filter(|(_, same_as, _)| same_as.is_none()) {
            match self.displays.entry(output) {
                None => self.add_display(output.clone()),
                Some(_) if *changed => self.display_changed(output),
                Some(_) => {}
            }
        }
        // Last, so that windows find the new displays when an old one goes.
        let parts: Vec<Output> = self.displays.outputs().cloned().collect();
        for output in parts {
            let is_part = |(one, same_as, _): &(Output, Option<Output>, bool)| {
                *one == output && same_as.is_none()
            };
            if !now.iter().any(is_part) {
                self.remove_display(&output);
            }
        }
        for (output, same_as, changed) in now {
            let Some(first) = same_as else { continue };
            match self.displays.entry_mut(&output) {
                None => {
                    // No matter where: whoever wants a part of the desktop asks for [`Displays::outputs`].
                    let entry = Entry::new(output.clone(), Some(first));
                    self.displays.insert(entry);
                }
                Some(entry) if changed => {
                    let refresh = output.current_mode().map_or(0, |mode| mode.refresh);
                    entry.pace.set_refresh(refresh.max(0) as u32);
                }
                Some(_) => continue,
            }
            if let Some(entry) = self.displays.entry_mut(&output) {
                entry.pace.ask();
            }
        }
        if copies(self) != before {
            self.tell(Notice::DisplaysChanged);
        }
    }

    /// Something about a display is different: its size, scale, rotation or place.
    pub fn display_changed(&mut self, output: &Output) {
        if let Some(entry) = self.displays.entry_mut(output)
            && let Some(mode) = output.current_mode()
        {
            entry.pace.set_refresh(mode.refresh.max(0) as u32);
        }
        self.displays_changed();
        self.redraw_all();
    }

    /// A display is gone. Its windows go to another one and come back with it.
    pub fn remove_display(&mut self, output: &Output) {
        let Some(index) = self
            .displays
            .entries
            .iter()
            .position(|entry| entry.output == *output)
        else {
            return;
        };
        let mut entry = self.displays.entries.remove(index);
        for token in [entry.timer.take(), entry.animation.take()]
            .into_iter()
            .flatten()
        {
            self.loop_handle.remove(token);
        }
        if let Some(mut feedback) = entry.feedback.take() {
            feedback.discarded();
        }
        let Some(global) = entry.global.take() else {
            // Nobody knew of it.
            return;
        };
        if let Some(cover) = &mut self.cover {
            cover.surfaces.retain(|(other, _)| other != output);
        }
        self.close_layers(output, |_| true);
        output.leave_all();

        let handle = self.display_handle.clone();
        handle.disable_global::<State>(global.clone());
        let timer = Timer::from_duration(GRACE);
        let armed = self.loop_handle.insert_source(timer, move |_, _, state| {
            state.display_handle.remove_global::<State>(global.clone());
            TimeoutAction::Drop
        });
        if let Err(error) = armed {
            tracing::warn!("The old display stays announced: {error}");
        }
        self.displays_changed();
        self.redraw_all();
    }

    fn displays_changed(&mut self) {
        for output in self.displays.outputs() {
            layer_map_for_output(output).arrange();
        }
        self.bring_the_taskbar();
        self.arrange_windows();
        let at = self.displays.confine(self.seat.pointer_location());
        self.seat.pointer().set_location(at);
        self.layout_changed();
        self.tell(Notice::DisplaysChanged);
    }

    /// Switches all displays off or on again. The layout stays as it is, and windows don't notice.
    pub(crate) fn switch_displays(&mut self, on: bool) {
        if self.displays.off != on {
            return;
        }
        self.displays.off = !on;
        if let Some(mut backend) = self.backend.take() {
            backend.switch(self, on);
            self.put_back(backend);
        }
        if on {
            self.redraw_all();
        }
    }

    /// Something on this display looks different. It draws at the end of this turn, or after the tick it waits for.
    pub fn redraw(&mut self, output: &Output) {
        for entry in &mut self.displays.entries {
            if entry.output == *output || entry.same_as.as_ref() == Some(output) {
                entry.pace.ask();
            }
        }
    }

    pub fn redraw_all(&mut self) {
        for entry in &mut self.displays.entries {
            entry.pace.ask();
        }
    }

    /// Asks every display that shows any of this area.
    pub fn redraw_area(&mut self, area: Rectangle<i32, Logical>) {
        for entry in &mut self.displays.entries {
            if geometry(entry.shows()).overlaps(area) {
                entry.pace.ask();
            }
        }
    }

    /// Draws every display that was asked for. Part of [`State::settle`].
    pub(crate) fn draw_queued(&mut self) {
        let queued: Vec<Output> = self
            .displays
            .entries
            .iter()
            .filter(|entry| entry.pace.is_queued())
            .map(|entry| entry.output.clone())
            .collect();
        for output in queued {
            self.draw(&output);
        }
    }

    fn draw(&mut self, output: &Output) {
        if self.displays.off {
            // It is asked again when it is on.
            if let Some(entry) = self.displays.entry_mut(output) {
                entry.pace.reset();
            }
            return;
        }
        let Some(mut backend) = self.backend.take() else {
            // Nobody can draw it. It must not stay in line, or the loop would never sleep.
            if let Some(entry) = self.displays.entry_mut(output) {
                entry.pace.reset();
            }
            return;
        };
        let result = backend.draw(self, output);
        let ticks = backend.ticks();
        self.put_back(backend);

        let covered = self.is_covered();
        let drawn = match result {
            Ok(drawing) => {
                if let Some(entry) = self.displays.entry_mut(output) {
                    entry.drew_cover = covered;
                    // Without a new picture, the old one already looks like the cover.
                    entry.shows_cover = covered && drawing.damaged.is_none();
                }
                match self.displays.entry(output) {
                    Some(entry) if entry.same_as.is_some() => {
                        self.finish_copy(output, drawing.damaged)
                    }
                    _ => self.finish(output, &drawing.states, drawing.damaged),
                }
            }
            Err(error) => {
                tracing::error!("Nothing could be drawn on {}: {error}", output.name());
                Drawn::Failed
            }
        };
        let now = Duration::from(self.clock.now());
        let due = self
            .displays
            .entry_mut(output)
            .and_then(|entry| entry.pace.drawn(drawn, now));
        if let Some(due) = due
            && !(ticks && drawn == Drawn::Picture)
        {
            self.arm(output, due);
        }
        if self.displays.outputs().any(|part| part == output) {
            self.animate_cursor(output);
        }
    }

    /// Programs go by the display that they know, and so do those who share it.
    fn finish_copy(&mut self, output: &Output, damaged: Option<u64>) -> Drawn {
        let Some(pixels) = damaged else {
            return Drawn::Nothing;
        };
        self.stats.frames += 1;
        self.stats.damaged_pixels += pixels;
        if let Some(entry) = self.displays.entry_mut(output) {
            entry.sequence += 1;
        }
        Drawn::Picture
    }

    fn finish(
        &mut self,
        output: &Output,
        states: &RenderElementStates,
        damaged: Option<u64>,
    ) -> Drawn {
        let (told, mut feedback) = self.answer_programs(output, states, damaged.is_some());
        let Some(pixels) = damaged else {
            return if told {
                Drawn::Answered
            } else {
                Drawn::Nothing
            };
        };
        self.stats.frames += 1;
        self.stats.damaged_pixels += pixels;
        if let Some(entry) = self.displays.entry_mut(output) {
            entry.sequence += 1;
            if let Some(mut late) = entry.feedback.replace(feedback) {
                late.discarded();
            }
        } else {
            feedback.discarded();
        }
        self.tell(Notice::Drew {
            display: output.name(),
            frame: self.stats.frames,
        });
        Drawn::Picture
    }

    /// The last picture is on the screen. Displays that know this by themselves call it, for all others a timer does.
    /// `flags` say how well `time` is known.
    pub fn tick(
        &mut self,
        output: &Output,
        time: Time<Monotonic>,
        flags: wp_presentation_feedback::Kind,
    ) {
        let Some(entry) = self.displays.entry_mut(output) else {
            return;
        };
        if let Some(mut feedback) = entry.feedback.take() {
            let refresh = Refresh::fixed(entry.pace.refresh());
            feedback.presented(time, refresh, entry.sequence, flags);
        }
        entry.shows_cover = entry.drew_cover;
        entry.pace.tick();
    }

    /// One wakeup, for the tick.
    fn arm(&mut self, output: &Output, due: Duration) {
        let now = Duration::from(self.clock.now());
        let timer = Timer::from_duration(due.saturating_sub(now));
        let display = output.downgrade();
        let armed = self.loop_handle.insert_source(timer, move |_, _, state| {
            if let Some(output) = display.upgrade() {
                if let Some(entry) = state.displays.entry_mut(&output) {
                    entry.timer = None;
                }
                let now = state.clock.now();
                state.tick(&output, now, wp_presentation_feedback::Kind::empty());
            }
            TimeoutAction::Drop
        });
        match (armed, self.displays.entry_mut(output)) {
            (Ok(token), Some(entry)) => {
                if let Some(old) = entry.timer.replace(token) {
                    self.loop_handle.remove(old);
                }
            }
            (Ok(token), None) => self.loop_handle.remove(token),
            (Err(error), entry) => {
                tracing::error!("A display lost its clock: {error}");
                if let Some(entry) = entry {
                    entry.pace.tick();
                }
            }
        }
    }

    /// A cursor that moves by itself needs the next picture in time, and only while it is there.
    fn animate_cursor(&mut self, output: &Output) {
        let wait = self.cursor_moves_in(output);
        let Some(entry) = self.displays.entry_mut(output) else {
            return;
        };
        if let Some(old) = entry.animation.take() {
            self.loop_handle.remove(old);
        }
        let Some(wait) = wait else { return };
        let display = output.downgrade();
        let armed =
            self.loop_handle
                .insert_source(Timer::from_duration(wait), move |_, _, state| {
                    if let Some(output) = display.upgrade() {
                        if let Some(entry) = state.displays.entry_mut(&output) {
                            entry.animation = None;
                        }
                        state.redraw(&output);
                    }
                    TimeoutAction::Drop
                });
        if let (Ok(token), Some(entry)) = (armed, self.displays.entry_mut(output)) {
            entry.animation = Some(token);
        }
    }

    /// Tells every surface which displays it is on and which scale to draw at. Part of [`State::settle`], after something
    /// moved.
    pub(crate) fn update_surface_displays(&self) {
        let outputs: Vec<Output> = self.displays.outputs().cloned().collect();
        let mut seen = std::collections::HashSet::new();
        for item in self.items() {
            // A menu near the edge can be on another display than most of its window.
            let popups = item.popups().into_iter().map(|(popup, at)| {
                let display = self.display_of_popup(popup.wl_surface(), at);
                (popup.wl_surface().clone(), at, display)
            });
            let main = self.main_display(&item);
            let root = item.root().map(|(surface, at)| (surface, at, main));
            for (surface, at, main) in popups.chain(root) {
                seen.insert(surface.clone());
                for output in &outputs {
                    let area = geometry(output);
                    let overlap = Rectangle::new(area.loc - at, area.size);
                    smithay::desktop::utils::output_update(output, Some(overlap), &surface);
                }
                if let Some(output) = &main {
                    set_scale(&surface, output);
                }
            }
        }
        // What isn't shown is on no display.
        for (root, popups) in self.hidden_surfaces() {
            for surface in popups.into_iter().chain([root]) {
                if seen.contains(&surface) {
                    continue;
                }
                for output in &outputs {
                    smithay::desktop::utils::output_update(output, None, &surface);
                }
            }
        }
        if let smithay::input::pointer::CursorImageStatus::Surface(surface) = &self.cursor.wanted
            && surface.alive()
            && let Some(output) = self.displays.near(self.seat.pointer_location())
        {
            for other in &outputs {
                let area = (other == output)
                    .then(|| Rectangle::new((-512, -512).into(), (1024, 1024).into()));
                smithay::desktop::utils::output_update(other, area, surface);
            }
            set_scale(surface, output);
        }
    }

    pub(crate) fn display_of_popup(
        &self,
        surface: &WlSurface,
        at: Point<i32, Logical>,
    ) -> Option<Output> {
        let area = bbox_from_surface_tree(surface, at);
        self.displays.showing(area).cloned()
    }

    pub(crate) fn main_display(&self, item: &Item) -> Option<Output> {
        match item {
            Item::Cover { output, .. } | Item::Layer { output, .. } => Some(output.clone()),
            Item::Dragged { at, .. } => self.displays.near(at.to_f64()).cloned(),
            Item::Window(shown) => self.displays.showing(shown.content).cloned(),
        }
    }
}

/// Tells a surface and everything below it how large to draw.
pub(crate) fn set_scale(surface: &WlSurface, output: &Output) {
    let scale = output.current_scale();
    let transform = output.current_transform();
    with_surfaces_surface_tree(surface, |surface, data| {
        send_surface_state(surface, data, scale.integer_scale(), transform);
        with_fractional_scale(data, |fraction| {
            fraction.set_preferred_scale(scale.fractional_scale());
        });
    });
}

/// The clock everything is measured with.
pub(crate) fn clock() -> Clock<Monotonic> {
    Clock::new()
}

#[cfg(test)]
mod tests {
    use super::*;
    use smithay::output::{PhysicalProperties, Subpixel};

    fn output(name: &str, display: Display) -> Output {
        let output = Output::new(
            name.into(),
            PhysicalProperties {
                size: (0, 0).into(),
                subpixel: Subpixel::Unknown,
                make: "Doma".into(),
                model: "Test".into(),
                serial_number: String::new(),
            },
        );
        configure(
            &output,
            &Display {
                name: name.into(),
                ..display
            },
        );
        output
    }

    #[test]
    fn main_screen_returns_after_unplug_and_does_not_use_a_copy() {
        let other = output("HDMI-A-1", Display::default());
        let main = output(
            "DP-3",
            Display {
                width: 5120,
                height: 2160,
                scale: 2.0,
                ..Display::default()
            },
        );
        let mut displays = Displays {
            main: Some(main.name()),
            ..Displays::default()
        };
        assert!(displays.password_output().is_none());
        displays.entries.push(Entry::new(other.clone(), None));
        assert_eq!(displays.password_output(), Some(&other));
        displays.entries.push(Entry::new(main.clone(), None));
        assert_eq!(displays.password_output(), Some(&main));
        displays.entries[1].same_as = Some(other.clone());
        assert_eq!(displays.password_output(), Some(&other));
    }

    #[test]
    fn a_description_survives_the_way_there_and_back() {
        for rotation in [0, 90, 180, 270] {
            let display = Display {
                name: "A".into(),
                width: 3000,
                height: 2000,
                scale: 1.25,
                rotation,
                refresh: 119_880,
                x: -10,
                y: 20,
            };
            assert_eq!(describe(&output("A", display.clone())), display);
        }
    }

    #[test]
    fn turning_swaps_the_sides() {
        let upright = Display {
            width: 1000,
            height: 600,
            scale: 2.0,
            rotation: 90,
            ..Display::default()
        };
        assert_eq!(geometry(&output("A", upright)).size, (300, 500).into());
    }

    #[test]
    fn a_new_mode_replaces_the_old_one() {
        let output = output("A", Display::default());
        for width in 1000..1020 {
            configure(
                &output,
                &Display {
                    width,
                    ..Display::default()
                },
            );
        }
        assert_eq!(output.modes().len(), 1);
        assert_eq!(output.current_mode().unwrap().size.w, 1019);
    }
}
