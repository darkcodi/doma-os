//! Shows where the pointer is after `Ctrl` was pressed twice: rings close in on it for half a second.
//!
//! They are drawn on top of everything, below the pointer itself, and go along with it. Before and after that, there is no timer
//! and no picture.

use std::time::Duration;

use smithay::{
    backend::{allocator::Fourcc, renderer::element::memory::MemoryRenderBuffer},
    reexports::calloop::timer::{TimeoutAction, Timer},
    utils::{Physical, Point, Transform},
};

use crate::state::State;

/// How long each step stays. All of them together are half a second.
const STEP: Duration = Duration::from_millis(500 / doma_pointers::STEPS as u64);

#[derive(Default)]
pub struct Rings {
    /// The owner wants them.
    pub on: bool,
    /// How close they are. `None` almost always.
    step: Option<u32>,
    /// This step's picture for each scale that has shown it.
    pictures: Vec<(f64, MemoryRenderBuffer, i32)>,
}

impl Rings {
    pub fn are_shown(&self) -> bool {
        self.step.is_some()
    }

    fn go_to(&mut self, step: Option<u32>) {
        self.step = step;
        self.pictures.clear();
    }

    /// The picture for this moment, and where the pointer is in it.
    pub(crate) fn picture(
        &mut self,
        scale: f64,
    ) -> Option<(&MemoryRenderBuffer, Point<i32, Physical>)> {
        let step = self.step?;
        let at = match self.pictures.iter().position(|(of, ..)| *of == scale) {
            Some(at) => at,
            None => {
                let (side, pixels) = doma_pointers::rings(step, scale);
                let bytes: Vec<u8> = pixels
                    .iter()
                    .flat_map(|(white, opaque)| [*white, *white, *white, *opaque])
                    .collect();
                let side = side as i32;
                let size = (side, side);
                let picture = MemoryRenderBuffer::from_slice(
                    &bytes,
                    Fourcc::Argb8888,
                    size,
                    1,
                    Transform::Normal,
                    None,
                );
                self.pictures.push((scale, picture, side / 2));
                self.pictures.len() - 1
            }
        };
        let (_, picture, middle) = &self.pictures[at];
        Some((picture, (*middle, *middle).into()))
    }
}

impl State {
    /// Shows where the pointer is, if there is one and the owner wants to know.
    pub(crate) fn show_where_the_pointer_is(&mut self) {
        if !self.rings.on || !self.cursor.visible || self.is_covered() || self.greeter {
            return;
        }
        let already = self.rings.are_shown();
        self.rings.go_to(Some(0));
        self.redraw_pointer();
        if already {
            return;
        }
        let timer = Timer::from_duration(STEP);
        let started = self.loop_handle.insert_source(timer, |_, _, state| {
            let next = state.rings.step.map(|step| step + 1);
            let next = next.filter(|step| *step < doma_pointers::STEPS && !state.is_covered());
            state.rings.go_to(next);
            state.redraw_pointer();
            match next {
                Some(_) => TimeoutAction::ToDuration(STEP),
                None => TimeoutAction::Drop,
            }
        });
        if let Err(error) = started {
            self.rings.go_to(None);
            tracing::warn!("where the pointer is can't be shown: {error}");
        }
    }
}
