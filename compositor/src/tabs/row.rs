//! Where the tabs of a frame go, and what is on them. In logical pixels.

use doma_look::{Look, Type};

use crate::wm::{Insets, Rect, WindowId};

/// What a click on a tab can do besides bringing its window to the front.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Knob {
    Close,
    Zoom,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Place {
    pub window: WindowId,
    /// Counted from the content's top left corner.
    pub area: Rect,
    pub front: bool,
    /// The room for its title, from the left edge of the tab.
    pub title: (i32, i32),
    /// The title doesn't fit.
    pub cut: bool,
    /// A window that can't change its size has none.
    pub zoom: bool,
}

/// The sizes of a tab, as whole logical pixels.
struct Sizes {
    border: i32,
    height: i32,
    behind: i32,
    overlap: i32,
    padding: i32,
    gap: i32,
    title_max: i32,
    /// A tab never gets narrower than with this much of its title.
    title_min: i32,
    close: i32,
    zoom: i32,
}

impl Sizes {
    fn of(look: &Look) -> Sizes {
        let whole = |size: f32| size.round() as i32;
        let tab = &look.size.tab;
        Sizes {
            border: whole(look.size.window.border),
            height: whole(tab.height),
            behind: whole(tab.behind),
            overlap: whole(tab.overlap),
            padding: whole(tab.padding),
            gap: whole(tab.gap),
            title_max: whole(tab.title_max),
            // About two letters and an ellipsis.
            title_min: whole(look.text(Type::Tab).size * 2.0),
            close: whole(tab.close),
            zoom: whole(tab.zoom_width),
        }
    }

    /// From the left edge of a tab to its title.
    fn before(&self) -> i32 {
        self.border + self.padding + self.close + self.gap
    }

    fn after(&self, zoom: bool) -> i32 {
        let zoom = if zoom { self.gap + self.zoom } else { 0 };
        zoom + self.padding + self.border
    }
}

/// One tab that wants a place.
pub(super) struct Wish {
    pub window: WindowId,
    /// How wide its title is.
    pub title: i32,
}

/// Puts the tabs side by side, from the left edge of the frame on, or `slide` pixels farther. They end where the frame ends:
/// first they don't slide as far, then titles are cut, the longest ones first, and if that isn't enough, the tabs farthest
/// from the front one don't show.
pub(super) fn places(
    wishes: &[Wish],
    front: WindowId,
    zoom: bool,
    width: i32,
    slide: i32,
    frame: Insets,
    look: &Look,
) -> Vec<Place> {
    let sizes = Sizes::of(look);
    let boxes = sizes.before() + sizes.after(zoom);
    let room = width + frame.left + frame.right;
    let in_front = wishes
        .iter()
        .position(|wish| wish.window == front)
        .unwrap_or(0);
    // Both ends of what shows, around the one in front.
    let least = |wish: &Wish| boxes + wish.title.min(sizes.title_min) - sizes.overlap;
    let (mut from, mut to) = (in_front, wishes.len().min(in_front + 1));
    let mut taken: i32 = wishes[from..to].iter().map(least).sum::<i32>() + sizes.overlap;
    loop {
        let right = wishes.get(to).map(least).filter(|w| taken + w <= room);
        let left = from.checked_sub(1).map(|at| least(&wishes[at]));
        let left = left.filter(|w| taken + w <= room);
        let (before, after) = (in_front - from, to - in_front);
        match (left, right) {
            (None, None) => break,
            (_, Some(right)) if left.is_none() || before >= after => {
                to += 1;
                taken += right;
            }
            _ => {
                from -= 1;
                taken += left.unwrap_or_default();
            }
        }
    }
    let shown = &wishes[from..to];
    let count = shown.len() as i32;
    let titles: Vec<i32> = shown
        .iter()
        .map(|wish| wish.title.clamp(0, sizes.title_max))
        .collect();
    let free = room - count * boxes + (count - 1) * sizes.overlap;
    let limit = limit(&titles, free);
    let taken: i32 = titles.iter().map(|title| title.min(&limit)).sum();
    // The left edge of the frame.
    let mut x = -frame.left + slide.clamp(0, (free - taken).max(0));
    let bottom = -frame.top + sizes.overlap;
    shown
        .iter()
        .zip(titles)
        .map(|(wish, title)| {
            let title = title.min(limit);
            let front = wish.window == front;
            let height = if front { sizes.height } else { sizes.behind };
            let area = Rect::new(x, bottom - height, boxes + title, height);
            x += area.width - sizes.overlap;
            Place {
                window: wish.window,
                area,
                front,
                title: (sizes.before(), title),
                cut: title < wish.title,
                zoom,
            }
        })
        .collect()
}

/// The longest title there can be, if all of them together have this much room.
fn limit(titles: &[i32], room: i32) -> i32 {
    let mut sorted = titles.to_vec();
    sorted.sort_unstable();
    let mut left = room.max(0);
    for (at, title) in sorted.iter().enumerate() {
        let others = (sorted.len() - at) as i32;
        if title * others > left {
            return left / others;
        }
        left -= title;
    }
    i32::MAX
}

impl Place {
    /// The box of a button, from the top left corner of the tab. Half pixels are possible.
    pub fn knob(&self, knob: Knob, look: &Look) -> Option<(f32, f32, f32, f32)> {
        let tab = &look.size.tab;
        let border = look.size.window.border;
        let (x, width, height) = match knob {
            Knob::Close => (border + tab.padding, tab.close, tab.close),
            Knob::Zoom if self.zoom => (
                self.area.width as f32 - border - tab.padding - tab.zoom_width,
                tab.zoom_width,
                tab.zoom_height,
            ),
            Knob::Zoom => return None,
        };
        Some((x, self.middle(height, look), width, height))
    }

    /// The top of something this high that is in the middle of the tab.
    pub fn middle(&self, height: f32, look: &Look) -> f32 {
        let border = look.size.window.border;
        let inside = self.area.height as f32 - 2.0 * border - look.size.tab.padding_bottom;
        border + (inside - height) / 2.0
    }

    /// The button at this spot of the tab. A little beside it counts, too.
    pub fn knob_at(&self, x: f32, y: f32, look: &Look) -> Option<Knob> {
        let beside = look.size.tab.gap / 2.0;
        [Knob::Close, Knob::Zoom].into_iter().find(|knob| {
            self.knob(*knob, look)
                .is_some_and(|(left, top, width, height)| {
                    x >= left - beside
                        && x < left + width + beside
                        && y >= top - beside
                        && y < top + height + beside
                })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FRAME: Insets = Insets::new(5, 5, 5, 5);

    fn row(titles: &[i32], front: u64, width: i32) -> Vec<Place> {
        slid(titles, front, width, 0)
    }

    fn slid(titles: &[i32], front: u64, width: i32, slide: i32) -> Vec<Place> {
        let wishes: Vec<Wish> = (1..)
            .zip(titles)
            .map(|(id, title)| Wish {
                window: WindowId(id),
                title: *title,
            })
            .collect();
        places(
            &wishes,
            WindowId(front),
            true,
            width,
            slide,
            FRAME,
            Look::built_in(),
        )
    }

    #[test]
    fn tabs_stand_where_the_design_has_them() {
        let row = row(&[51, 50, 55], 2, 350);
        let areas: Vec<Rect> = row.iter().map(|place| place.area).collect();
        // Measured in the design, with the corner of the frame at -5, -5.
        assert_eq!(
            areas,
            [
                Rect::new(-5, -23, 101, 19),
                Rect::new(95, -25, 100, 21),
                Rect::new(194, -23, 105, 19),
            ]
        );
        assert_eq!(row[1].title, (24, 50));
        let look = Look::built_in();
        assert_eq!(row[1].knob(Knob::Close, look), Some((6.0, 4.5, 11.0, 11.0)));
        assert_eq!(row[1].knob(Knob::Zoom, look), Some((81.0, 4.5, 13.0, 11.0)));
        assert_eq!(row[0].knob(Knob::Close, look), Some((6.0, 3.5, 11.0, 11.0)));
    }

    #[test]
    fn a_long_title_is_cut_at_the_width_of_the_design() {
        let row = row(&[500], 1, 1000);
        assert_eq!(row[0].area.width, 280);
        assert!(row[0].cut);
    }

    #[test]
    fn tabs_never_reach_beyond_the_frame() {
        for width in [40, 90, 150, 210, 300, 500] {
            for front in 1..=5 {
                let row = row(&[60, 200, 20, 90, 230], front, width);
                assert!(
                    row.iter()
                        .any(|place| place.window.0 == front && place.front)
                );
                let last = row.last().unwrap().area;
                assert!(
                    last.right() <= width + 5 || row.len() == 1,
                    "{width}: {row:?}"
                );
                for (one, next) in row.iter().zip(&row[1..]) {
                    assert_eq!(one.area.right() - 1, next.area.x);
                    assert_eq!(one.window.0 + 1, next.window.0, "in the same order");
                }
            }
        }
    }

    #[test]
    fn tabs_slide_until_the_frame_ends() {
        let areas = |slide| -> Vec<(i32, i32)> {
            let row = slid(&[51, 50, 55], 2, 350, slide);
            row.iter()
                .map(|place| (place.area.x, place.area.right()))
                .collect()
        };
        assert_eq!(areas(20), [(15, 116), (115, 215), (214, 319)]);
        assert_eq!(areas(9000), [(51, 152), (151, 251), (250, 355)]);
        assert_eq!(areas(-20), areas(0));
        let narrow = slid(&[60, 200, 20], 2, 210, 50);
        assert_eq!(narrow[0].area.x, -5, "titles are cut only without a gap");
    }

    #[test]
    fn long_titles_give_way_first() {
        assert_eq!(limit(&[10, 200, 100], 160), 75);
        assert_eq!(limit(&[10, 20], 30), i32::MAX);
        assert_eq!(limit(&[10, 20], 0), 0);
    }

    #[test]
    fn a_window_that_keeps_its_size_has_no_zoom_button() {
        let wish = [Wish {
            window: WindowId(1),
            title: 116,
        }];
        let look = Look::built_in();
        let row = places(&wish, WindowId(1), false, 350, 0, FRAME, look);
        assert_eq!(row[0].area.width, 146, "measured in the design");
        assert_eq!(row[0].knob(Knob::Zoom, look), None);
    }

    #[test]
    fn buttons_are_found_a_little_beside_them() {
        let place = &row(&[51], 1, 350)[0];
        let look = Look::built_in();
        assert_eq!(place.knob_at(11.0, 10.0, look), Some(Knob::Close));
        assert_eq!(place.knob_at(4.0, 3.0, look), Some(Knob::Close));
        assert_eq!(place.knob_at(40.0, 10.0, look), None);
        assert_eq!(place.knob_at(88.0, 10.0, look), Some(Knob::Zoom));
    }
}
