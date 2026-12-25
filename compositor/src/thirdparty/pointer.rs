//! `zwp_pointer_constraints_v1`, `zwp_relative_pointer_v1` and `zwp_pointer_gestures_v1`: games and 3D apps that hold the
//! pointer in place and only want to know how the mouse moves, and touchpads.
//!
//! An app holds the pointer only while its window has the keyboard. Opening Search or going to another window sets the pointer
//! free, so nobody is ever caught.

use smithay::{
    backend::renderer::utils::with_renderer_surface_state,
    input::pointer::PointerHandle,
    reexports::wayland_server::{DisplayHandle, Resource, protocol::wl_surface::WlSurface},
    utils::{Logical, Point, Rectangle},
    wayland::{
        compositor::{RectangleKind, RegionAttributes},
        pointer_constraints::{
            ConstraintRemove, PointerConstraint, PointerConstraintsHandler,
            PointerConstraintsState, with_pointer_constraint,
        },
        pointer_gestures::PointerGesturesState,
        relative_pointer::RelativePointerManagerState,
    },
};

use crate::{seat::Under, state::State};

#[derive(Debug)]
pub struct Held {
    _constraints: PointerConstraintsState,
    _relative: RelativePointerManagerState,
    _gestures: PointerGesturesState,
    /// The surface that has a constraint, so that nobody has to look for one with every movement.
    surface: Option<WlSurface>,
}

impl Held {
    pub(super) fn new(display: &DisplayHandle) -> Self {
        Held {
            _constraints: PointerConstraintsState::new::<State>(display),
            _relative: RelativePointerManagerState::new::<State>(display),
            _gestures: PointerGesturesState::new::<State>(display),
            surface: None,
        }
    }
}

/// What an app asked for.
struct Wish {
    active: bool,
    /// Stays in place. Otherwise it may move inside the region.
    locked: bool,
    region: Option<RegionAttributes>,
}

fn wish(surface: &WlSurface, pointer: &PointerHandle<State>) -> Option<Wish> {
    with_pointer_constraint(surface, pointer, |constraint| {
        constraint.map(|constraint| Wish {
            active: constraint.is_active(),
            locked: matches!(&*constraint, PointerConstraint::Locked(_)),
            region: constraint.region().cloned(),
        })
    })
}

fn is_inside(region: Option<&RegionAttributes>, at: Point<f64, Logical>) -> bool {
    region.is_none_or(|region| region.contains(at.to_i32_floor::<i32>()))
}

/// The nearest spot in the region and on the surface, both counted from its corner. `None` if there is none that can be found
/// by going straight up, down or sideways, and then the pointer stays.
fn nearest(
    to: Point<f64, Logical>,
    surface: Rectangle<i32, Logical>,
    region: Option<&RegionAttributes>,
) -> Option<Point<f64, Logical>> {
    let everything = [(RectangleKind::Add, surface)];
    let areas = region.map_or(everything.as_slice(), |region| region.rects.as_slice());
    let far = |spot: &Point<f64, Logical>| (spot.x - to.x).powi(2) + (spot.y - to.y).powi(2);
    areas
        .iter()
        .filter(|(kind, _)| matches!(kind, RectangleKind::Add))
        .filter_map(|(_, area)| area.intersection(surface))
        .filter(|area| !area.is_empty())
        .map(|area| {
            // The last pixel still belongs to it, what comes after doesn't.
            let last = |start: i32, length: i32| f64::from(start + length) - 1.0 / 256.0;
            Point::from((
                to.x.clamp(area.loc.x.into(), last(area.loc.x, area.size.w)),
                to.y.clamp(area.loc.y.into(), last(area.loc.y, area.size.h)),
            ))
        })
        .filter(|spot| is_inside(region, *spot))
        .min_by(|one, other| far(one).total_cmp(&far(other)))
}

impl State {
    /// Where the pointer ends up instead of `to`. `None` keeps it in place.
    pub(super) fn held_pointer(&mut self, to: Point<f64, Logical>) -> Option<Point<f64, Logical>> {
        let pointer = self.seat.pointer().clone();
        let Some(surface) = self.thirdparty.pointer.surface.clone() else {
            return Some(to);
        };
        if pointer.current_focus().as_ref() != Some(&surface) {
            return Some(to);
        }
        let Some(wish) = wish(&surface, &pointer) else {
            self.thirdparty.pointer.surface = None;
            return Some(to);
        };
        if !self.review_held_pointer() {
            return Some(to);
        }
        if wish.locked {
            return None;
        }
        let at = self.seat.pointer_location();
        let Under::Surface { corner, .. } = self.under(at) else {
            return Some(to);
        };
        let size = with_renderer_surface_state(&surface, |state| state.surface_size()).flatten()?;
        let area = Rectangle::from_size(size);
        let to = nearest(to - corner, area, wish.region.as_ref())? + corner;
        // Another window can lie over a part of it. The pointer stays out of there.
        let free =
            matches!(self.under(to), Under::Surface { surface: other, .. } if other == surface);
        (free && to != at).then_some(to)
    }

    /// Begins or ends to hold the pointer, as the situation is now. Returns whether it is held.
    pub(super) fn review_held_pointer(&mut self) -> bool {
        let Some(surface) = self.thirdparty.pointer.surface.clone() else {
            return false;
        };
        let pointer = self.seat.pointer().clone();
        let Some(wish) = wish(&surface, &pointer) else {
            return false;
        };
        let has_keys = self
            .seat
            .keyboard()
            .current_focus()
            .is_some_and(|focus| focus.id().same_client_as(&surface.id()));
        let mut held = has_keys && pointer.current_focus().as_ref() == Some(&surface);
        if held && !wish.active {
            let at = self.seat.pointer_location();
            held = matches!(self.under(at), Under::Surface { surface: other, corner, .. }
                if other == surface && is_inside(wish.region.as_ref(), at - corner));
        }
        if held != wish.active {
            with_pointer_constraint(&surface, &pointer, |constraint| match constraint {
                Some(constraint) if held => constraint.activate(),
                Some(constraint) => constraint.deactivate(),
                None => {}
            });
        }
        held
    }
}

impl PointerConstraintsHandler for State {
    fn new_constraint(&mut self, surface: &WlSurface, _: &PointerHandle<Self>) {
        self.thirdparty.pointer.surface = Some(surface.clone());
        self.review_held_pointer();
    }

    fn remove_constraint(
        &mut self,
        surface: &WlSurface,
        pointer: &PointerHandle<Self>,
        removed: ConstraintRemove,
    ) {
        // Smithay holds the pointer's lock if it left. Then nothing has to be done.
        let ConstraintRemove::Destroyed(constraint) = removed else {
            return;
        };
        let was_held = constraint.is_active();
        if let PointerConstraint::Locked(locked) = constraint
            && was_held
            && let Some(hint) = locked.cursor_position_hint()
            && pointer.current_focus().as_ref() == Some(surface)
            && let Under::Surface { corner, .. } = self.under(pointer.current_location())
            && matches!(self.under(corner + hint), Under::Surface { surface: other, .. } if other == *surface)
        {
            // The app has drawn a pointer of its own there. The real one appears in the same place.
            self.redraw_pointer();
            pointer.set_location(corner + hint);
            self.redraw_pointer();
            self.layout_changed();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Its corner and its two sides.
    type Area = (i32, i32, i32, i32);

    fn region(rects: &[(RectangleKind, Area)]) -> RegionAttributes {
        RegionAttributes {
            rects: rects
                .iter()
                .map(|(kind, (x, y, w, h))| {
                    (*kind, Rectangle::new((*x, *y).into(), (*w, *h).into()))
                })
                .collect(),
        }
    }

    #[test]
    fn the_pointer_slides_along_the_edge() {
        let window = Rectangle::from_size((100, 50).into());
        let at = |x, y| nearest((x, y).into(), window, None).map(|spot| (spot.x, spot.y));
        assert_eq!(at(20.0, 30.0), Some((20.0, 30.0)));
        assert_eq!(at(-5.0, 30.0), Some((0.0, 30.0)));
        let (x, y) = at(500.0, 20.5).unwrap();
        assert!((99.0..100.0).contains(&x) && y == 20.5);
    }

    #[test]
    fn it_stays_in_its_region_and_on_the_window() {
        use RectangleKind::{Add, Subtract};
        let window = Rectangle::from_size((100, 50).into());
        let two = region(&[(Add, (0, 0, 10, 10)), (Add, (50, 0, 500, 500))]);
        let at = |x, y, region: &RegionAttributes| {
            nearest((x, y).into(), window, Some(region)).map(|spot| (spot.x, spot.y))
        };
        assert_eq!(
            at(40.0, 5.0, &two),
            Some((50.0, 5.0)),
            "the nearer of the two"
        );
        assert!(
            at(70.0, 90.0, &two).unwrap().1 < 50.0,
            "not below the window"
        );
        let hole = region(&[(Add, (0, 0, 100, 50)), (Subtract, (40, 0, 20, 50))]);
        assert_eq!(at(50.0, 10.0, &hole), None);
        assert_eq!(
            at(5.0, 5.0, &region(&[])),
            None,
            "an empty region has no spot"
        );
        assert_eq!(at(5.0, 5.0, &region(&[(Add, (500, 500, 9, 9))])), None);
    }
}
