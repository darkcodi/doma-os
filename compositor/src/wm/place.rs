//! Where windows go. Only rectangles here, all of them with their frame.

use super::geometry::{Point, Rect, Size};

/// This much of a title bar always stays on a display, so that a person can grab it.
pub(super) const WITHIN_REACH: Size = Size::new(32, 12);

/// Without a title bar to measure by, windows open this far from each other.
const STEP: i32 = 24;

/// So many windows get a spot of their own.
const MANY: usize = 200;

/// Moves it into the room. If it is larger, its top left corner counts, because that is where the title bar begins.
pub(super) fn inside(outer: Rect, room: Rect) -> Rect {
    let side = |at: i32, length: i32, from: i32, to: i32| at.min(to - length).max(from);
    Rect::new(
        side(outer.x, outer.width, room.x, room.right()),
        side(outer.y, outer.height, room.y, room.bottom()),
        outer.width,
        outer.height,
    )
}

/// In the middle of its parent.
pub(super) fn centered(size: Size, over: Rect) -> Rect {
    Rect::new(
        over.x + (over.width - size.width) / 2,
        over.y + (over.height - size.height) / 2,
        size.width,
        size.height,
    )
}

/// The first window on a display: in the middle, and a little higher, where one looks first. Windows whose size is `fixed`,
/// such as dialogs, are a little lower than others.
pub(super) fn alone(size: Size, room: Rect, fixed: bool) -> Rect {
    let free = room.height - size.height;
    inside(
        Rect::new(
            room.x + (room.width - size.width) / 2,
            room.y + if fixed { free * 2 / 5 } else { free / 3 },
            size.width,
            size.height,
        ),
        room,
    )
}

/// One step down and to the right of `near`, so that both title bars can be seen. `taken` are the corners of the other windows: two
/// windows never open on exactly the same spot, unless the room is too small for anything else.
pub(super) fn beside(size: Size, near: Point, title: i32, taken: &[Point], room: Rect) -> Rect {
    let step = if title > 0 { title } else { STEP };
    let mut spot = near;
    let mut row = 0;
    // An app can open thousands of windows, and no display has that many different spots.
    for _ in 0..=taken.len().min(MANY) * 2 {
        spot = spot.plus(Point::new(step, step));
        if spot.y + size.height > room.bottom() || spot.x + size.width > room.right() {
            // At the end of the display, start again at the top, a little farther to the right each time.
            spot = Point::new(room.x + row * step, room.y);
            row += 1;
        }
        let rect = inside(Rect::at(spot, size), room);
        if !taken.contains(&rect.origin()) {
            return rect;
        }
    }
    inside(Rect::at(spot, size), room)
}

/// Where a window goes on another display: as large and as far along as it was, both in proportion to the room there. `fit` makes
/// a size out of one that would be in proportion. All of it is on the display then, as far as there is room.
pub(super) fn carried(outer: Rect, from: Rect, to: Rect, fit: impl Fn(Size) -> Size) -> Rect {
    let part = |of: i32, now: i32, before: i32| {
        let before = f64::from(before.max(1));
        (f64::from(of) * f64::from(now) / before).round() as i32
    };
    let size = fit(Size::new(
        part(outer.width, to.width, from.width),
        part(outer.height, to.height, from.height),
    ));
    // What is at the right edge is there again, and what is in the middle, too, also with a size that is always the same.
    let side =
        |at: i32, now: i32, before: i32, room: i32, was: i32| match (room - now, was - before) {
            (free, had) if had > 0 => part(at, free.max(0), had),
            _ => 0,
        };
    let corner = Point::new(
        to.x + side(
            outer.x - from.x,
            size.width,
            outer.width,
            to.width,
            from.width,
        ),
        to.y + side(
            outer.y - from.y,
            size.height,
            outer.height,
            to.height,
            from.height,
        ),
    );
    inside(Rect::at(corner, size), to)
}

/// How far a window has to move so that enough of its handle is in one of the rooms. The shortest way counts.
pub(super) fn reach(handle: Rect, rooms: impl Iterator<Item = Rect>) -> Point {
    let into = |room: Rect| {
        let width = WITHIN_REACH.width.min(handle.width).min(room.width);
        let height = WITHIN_REACH.height.min(handle.height).min(room.height);
        let x = handle
            .x
            .clamp(room.x + width - handle.width, room.right() - width);
        let y = handle
            .y
            .clamp(room.y + height - handle.height, room.bottom() - height);
        Point::new(x - handle.x, y - handle.y)
    };
    rooms
        .map(into)
        .min_by_key(|way| i64::from(way.x.abs()) + i64::from(way.y.abs()))
        .unwrap_or_default()
}

/// Whether [`reach`] would leave it where it is.
pub(super) fn within_reach(handle: Rect, rooms: impl Iterator<Item = Rect>) -> bool {
    reach(handle, rooms) == Point::default()
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROOM: Rect = Rect::new(0, 0, 1000, 700);

    #[test]
    fn a_window_that_is_too_large_shows_its_corner() {
        assert_eq!(
            inside(Rect::new(500, 500, 2000, 100), ROOM),
            Rect::new(0, 500, 2000, 100)
        );
        assert_eq!(
            inside(Rect::new(-50, 650, 100, 100), ROOM),
            Rect::new(0, 600, 100, 100)
        );
    }

    #[test]
    fn a_window_that_is_alone_is_a_little_above_the_middle() {
        let size = Size::new(400, 200);
        assert_eq!(alone(size, ROOM, false).origin(), Point::new(300, 166));
        assert_eq!(alone(size, ROOM, true).origin(), Point::new(300, 200));
    }

    #[test]
    fn many_windows_open_without_covering_a_title_bar() {
        let size = Size::new(400, 300);
        let mut taken = vec![alone(size, ROOM, false).origin()];
        for _ in 0..60 {
            let near = taken[taken.len() - 1];
            let next = beside(size, near, 20, &taken, ROOM);
            assert!(ROOM.covers(next), "{next:?} is on the display");
            assert!(!taken.contains(&next.origin()), "{next:?} is taken");
            taken.push(next.origin());
        }
    }

    #[test]
    fn a_window_as_large_as_the_display_opens_on_it_all_the_same() {
        let size = Size::new(1000, 700);
        let taken = [Point::new(0, 0), Point::new(0, 0)];
        assert_eq!(
            beside(size, Point::new(0, 0), 20, &taken, ROOM),
            Rect::new(0, 0, 1000, 700)
        );
    }

    #[test]
    fn a_window_keeps_its_part_of_the_room_on_another_display() {
        let large = Rect::new(1000, -100, 2000, 1400);
        let any = |size| size;
        let carry = |outer| carried(outer, ROOM, large, any);
        assert_eq!(carry(ROOM), large);
        assert_eq!(
            carry(Rect::new(500, 0, 500, 700)),
            Rect::new(2000, -100, 1000, 1400),
            "the right half"
        );
        let window = Rect::new(120, 80, 301, 203);
        assert_eq!(carried(carry(window), large, ROOM, any), window);
        // One that always has the same size stays in its corner, and one over the edge comes back.
        let same = |_| Size::new(200, 100);
        let corner = carried(Rect::new(800, 600, 200, 100), ROOM, large, same);
        assert_eq!((corner.right(), corner.bottom()), (3000, 1300));
        assert!(large.covers(carry(Rect::new(-90, 650, 200, 100))));
    }

    #[test]
    fn a_lost_window_comes_back_by_the_shortest_way() {
        let rooms = [ROOM, Rect::new(1000, 0, 500, 300)];
        let way = |handle| reach(handle, rooms.into_iter());
        assert_eq!(way(Rect::new(10, 10, 100, 20)), Point::new(0, 0));
        assert_eq!(way(Rect::new(-90, 10, 100, 20)), Point::new(22, 0));
        assert_eq!(way(Rect::new(10, -15, 100, 20)), Point::new(0, 7));
        assert_eq!(
            way(Rect::new(1490, 400, 100, 20)),
            Point::new(-22, -112),
            "to the small display, not to the large one"
        );
        assert_eq!(
            way(Rect::new(995, 0, 100, 20)),
            Point::new(0, 0),
            "across two displays, one of them shows enough"
        );
    }
}
