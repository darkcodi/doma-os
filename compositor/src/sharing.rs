//! Local only. The same layout serves the pointer, touch and the display. The portal keeps
//! one connection per session, regardless of how many streams the app selected.
use crate::{
    state::State,
    windows::from_rect,
    wm::{Point, Rect, WindowId},
};
use doma_desktop::ProgramId;
use doma_look::size::SharingSize;
use smithay::utils::{Logical, Point as Spot};

#[derive(Debug)]
pub(crate) struct Session {
    pub app: String,
    pub sources: Vec<String>,
}
pub(crate) struct Strip {
    pub session: ProgramId,
    pub area: Rect,
    pub stop: Rect,
    pub label: String,
    pub action: String,
}
#[derive(Default)]
pub(crate) struct Sharing {
    pub strips: Vec<Strip>,
    pub edges: Vec<(Option<WindowId>, Rect)>,
}

fn action(count: usize) -> String {
    match count {
        1 => "Stop sharing".into(),
        2 => "Stop sharing both".into(),
        n => format!("Stop sharing all {n}"),
    }
}
fn clean(name: &str) -> String {
    name.chars()
        .filter(|c| {
            !c.is_control() && !matches!(*c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
        })
        .take(160)
        .collect()
}

/// Try an exposed stretch of the top, then the bottom. If the window is hidden,
/// keep its name and Stop with the display strips. Never put Stop off screen.
fn place(
    screen: Rect,
    window: Option<Rect>,
    above: &[Rect],
    used: &[Rect],
    width: i32,
    height: i32,
    edge: i32,
) -> Option<Rect> {
    let width = width.min(screen.width);
    let height = height.min(screen.height);
    if width <= 0 || height <= 0 {
        return None;
    }
    let center = |r: Rect| r.x + (r.width - width) / 2;
    let free = |r: Rect| screen.covers(r) && !used.iter().any(|other| other.overlap(r) > 0);
    if let Some(r) = window.filter(|r| !above.iter().any(|other| other.covers(*r))) {
        for y in [r.y - edge - height, r.bottom() + edge] {
            for x in [center(r), r.x - edge, r.right() + edge - width] {
                let area = Rect::new(x.clamp(screen.x, screen.right() - width), y, width, height);
                if free(area) && !above.iter().any(|other| other.overlap(area) > 0) {
                    return Some(area);
                }
            }
        }
    }
    for y in (screen.y..=screen.bottom() - height).step_by(height as usize) {
        let r = Rect::new(center(screen), y, width, height);
        if free(r) {
            return Some(r);
        }
    }
    None // The tray also lists every session, even when there is no more space.
}

pub(crate) fn stop_rect(area: Rect, group: bool, sizes: &SharingSize, control: f32) -> Rect {
    let side = sizes.side as i32;
    let width = (if group { sizes.group_stop } else { sizes.stop } as i32)
        .min((area.width - 2 * side).max(0));
    let h = control as i32;
    Rect::new(
        area.right() - side - width,
        area.y + (area.height - h) / 2,
        width,
        h,
    )
}

impl State {
    pub(crate) fn sharing(&self) -> Sharing {
        let mut result = Sharing::default();
        if self.desktop.sharing.is_empty() || self.is_covered() {
            return result;
        }
        let look = self.decor.sharing_look();
        let sizes = &look.size.sharing;
        let edge = sizes.edge as i32;
        let windows = self.windows.wm.drawn();
        let mut used = Vec::new();
        // Whole displays get the top first. Recipients of the same source stay together.
        let mut sources: Vec<_> = self
            .desktop
            .sharing
            .iter()
            .flat_map(|(id, s)| s.sources.iter().map(move |source| (source, *id, s)))
            .collect();
        sources.sort_by_key(|(source, ..)| *source);
        for group in sources.chunk_by(|a, b| a.0 == b.0) {
            let source = group[0].0;
            let mut above = Vec::new();
            let (output, window, target, label) = if let Some(name) = source.strip_prefix("screen-")
            {
                let Some(output) = self.displays.named(name) else {
                    continue;
                };
                (output, None, None, format!("all of {}", clean(name)))
            } else {
                let Some(id) = source
                    .strip_prefix("window-")
                    .and_then(|s| s.parse().ok())
                    .map(WindowId)
                else {
                    continue;
                };
                let Some(info) = self.windows.info(id) else {
                    continue;
                };
                let window = windows.iter().find(|w| w.window == id).map(|w| w.whole());
                let Some(output) = self
                    .displays
                    .showing(from_rect(window.unwrap_or(info.content)))
                    .or_else(|| self.displays.outputs().next())
                else {
                    continue;
                };
                above.extend(
                    windows
                        .iter()
                        .rev()
                        .take_while(|w| w.window != id)
                        .map(|w| w.whole()),
                );
                let title = if info.title.is_empty() {
                    &info.app
                } else {
                    &info.title
                };
                (output, window, Some(id), clean(title))
            };
            let geo = crate::displays::geometry(output);
            let screen = Rect::new(geo.loc.x, geo.loc.y, geo.size.w, geo.size.h);
            if let Some(r) = window {
                result.edges.push((target, r));
            } else if target.is_none() {
                result.edges.push((None, screen));
            }
            let width = if group.iter().any(|(_, _, s)| s.sources.len() > 1) {
                sizes.group_width
            } else {
                sizes.width
            } as i32;
            let height = sizes.height as i32;
            let total = height.saturating_mul(group.len() as i32);
            let stack = place(screen, window, &above, &used, width, total, edge)
                .filter(|r| r.height == total);
            for (index, (_, id, session)) in group.iter().enumerate() {
                let area = match stack {
                    Some(r) => Rect::new(r.x, r.y + height * index as i32, r.width, height),
                    None => match place(screen, None, &[], &used, width, height, edge) {
                        Some(r) => r,
                        None => break,
                    },
                };
                used.push(area);
                let count = session.sources.len();
                let stop = stop_rect(area, count > 1, sizes, look.size.control);
                result.strips.push(Strip {
                    session: *id,
                    area,
                    stop,
                    label: format!("{} sees {label}", clean(&session.app)),
                    action: action(count),
                });
            }
        }
        result
    }

    pub(crate) fn sharing_at(&self, at: Spot<f64, Logical>) -> Option<Strip> {
        self.sharing()
            .strips
            .into_iter()
            .find(|s| s.area.contains(Point::floor(at.x, at.y)))
    }
    pub(crate) fn click_sharing(&mut self, at: Spot<f64, Logical>, activate: bool) -> bool {
        let Some(strip) = self.sharing_at(at) else {
            return false;
        };
        if activate && strip.stop.contains(Point::floor(at.x, at.y)) {
            self.stop_sharing(strip.session);
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sharing_strip_stays_on_its_display_and_out_of_the_way() {
        assert_eq!(clean("App\n\u{202e}name"), "Appname");
        let screen = Rect::new(-1000, 0, 1000, 700);
        let window = Rect::new(-999, 13, 430, 290);
        let front = Rect::new(-640, 150, 500, 320);
        let row =
            |r, above: &[Rect], used: &[Rect]| place(screen, r, above, used, 337, 34, 3).unwrap();
        let stacked = place(
            screen,
            Some(Rect::new(-800, 150, 420, 200)),
            &[],
            &[],
            337,
            68,
            3,
        )
        .unwrap();
        assert_eq!((stacked.y, stacked.bottom()), (79, 147));
        let first = row(Some(window), &[front], &[]);
        assert_eq!(first.y, 306);
        assert!(screen.covers(first));
        assert_eq!(first.overlap(front), 0);
        let second = row(Some(window), &[front], &[first]);
        assert_eq!(
            second.y, screen.y,
            "An occupied edge docks the strip, never floats it beyond another row."
        );
        assert_eq!(first.overlap(second), 0);
        let fixed = row(None, &[], &[]);
        assert_eq!(fixed.y, 0);
        let hidden = row(Some(window), &[screen], &[fixed]);
        assert_eq!(hidden.y, 34);
        assert_eq!(action(1), "Stop sharing");
        assert_eq!(action(2), "Stop sharing both");
        assert_eq!(action(3), "Stop sharing all 3");
    }
}
