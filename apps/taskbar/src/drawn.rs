//! Two screens as a small drawing: what each of them shows after a choice in the list behind `Super+P`.

use doma_profile::Projection;
use doma_toolkit::*;
use std::fmt::Write;
use std::rc::Rc;
use std::sync::Arc;

/// Beige cases with a dark glass, as the icons of the look have them.
const DEFS: &str = "<defs>\
<linearGradient id='b' x2='1' y2='1'><stop stop-color='#fff'/><stop offset='.5' stop-color='#F2EFE6'/><stop offset='1' stop-color='#D8D3C4'/></linearGradient>\
<linearGradient id='e' x2='1' y2='1'><stop offset='.46' stop-color='#8B8570'/><stop offset='.54' stop-color='#1F1D17'/></linearGradient>\
<linearGradient id='n' x2='1' y2='1'><stop stop-color='#C9C3B2'/><stop offset='1' stop-color='#8E8876'/></linearGradient>\
<linearGradient id='l' x2='1' y2='1'><stop stop-color='#0A246A'/><stop offset='.5' stop-color='#2F62B8'/><stop offset='1' stop-color='#5AA0E8'/></linearGradient>\
<linearGradient id='w' gradientUnits='userSpaceOnUse' x1='4' y1='0' x2='92' y2='40'><stop stop-color='#0A246A'/><stop offset='.5' stop-color='#2F62B8'/><stop offset='1' stop-color='#5AA0E8'/></linearGradient>\
</defs>";

/// The two screens, 96 x 50.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Screens {
    pub show: Projection,
    /// The first one is a laptop, and not a monitor.
    pub laptop: bool,
    /// There is a second one. Otherwise only its outline shows where it would be.
    pub second: bool,
}

type Place = (f32, f32, f32, f32);

/// What is on a glass.
#[derive(Clone, Copy, PartialEq)]
enum Shows {
    Dark,
    /// A window, in parts of the glass.
    Window(Place),
    /// A part of a window that lies across both screens.
    Across(Place),
}

fn glass(svg: &mut String, (x, y, w, h): Place, id: u32, shows: Shows, bar: bool) {
    let (left, top, wide, high) = (x - 1.0, y - 1.0, w + 2.0, h + 2.0);
    let _ = write!(
        svg,
        "<path d='M{left} {top}h{wide}v{high}h-{wide}z' fill='#33302A'/>"
    );
    let (fill, (wx, wy, ww, wh)) = match shows {
        Shows::Dark => {
            let (far, back, near) = (w * 0.55, w * 0.25, w * 0.3);
            let _ = write!(
                svg,
                "<path d='M{x} {y}h{w}v{h}h-{w}z' fill='#211F1A'/><path d='M{x} {y}h{far}l-{back} {h}h-{near}z' fill='#fff' opacity='.09'/>"
            );
            return;
        }
        Shows::Window((wx, wy, ww, wh)) => ("l", (x + wx * w, y + wy * h, ww * w, wh * h)),
        Shows::Across(place) => ("w", place),
    };
    let _ = write!(
        svg,
        "<clipPath id='c{id}'><rect x='{x}' y='{y}' width='{w}' height='{h}'/></clipPath><rect x='{x}' y='{y}' width='{w}' height='{h}' fill='url(#{fill})'/><g clip-path='url(#c{id})'>\
         <rect x='{}' y='{}' width='{}' height='{}' fill='#1F1D17'/><rect x='{wx}' y='{wy}' width='{ww}' height='{wh}' fill='#fff'/><rect x='{wx}' y='{wy}' width='{ww}' height='3' fill='#F0C24A'/>\
         <path d='M{} {}h{}M{} {}h{}' stroke='#A9A498' stroke-width='1'/>",
        wx - 0.7,
        wy - 0.7,
        ww + 1.4,
        wh + 1.4,
        wx + 2.5,
        wy + 6.0,
        ww - 5.0,
        wx + 2.5,
        wy + 8.5,
        ww * 0.6
    );
    if bar {
        let low = y + h - 2.0;
        let _ = write!(
            svg,
            "<rect x='{x}' y='{low}' width='{w}' height='2' fill='#D4D0C8'/>"
        );
    }
    svg.push_str("</g>");
}

fn monitor(svg: &mut String, (x, y, w, h): Place, id: u32, shows: Shows, bar: bool) {
    let (middle, foot) = (x + w / 2.0, y + h);
    let _ = write!(
        svg,
        "<path d='M{} {foot}h7v3h-7z' fill='url(#n)' stroke='url(#e)'/><path d='M{} {}h17l2 3h-21z' fill='url(#b)' stroke='url(#e)' stroke-linejoin='round'/>\
         <path d='M{x} {y}h{w}v{h}h-{w}z' fill='url(#b)' stroke='url(#e)' stroke-linejoin='round'/>",
        middle - 3.5,
        middle - 8.5,
        foot + 3.0
    );
    glass(svg, (x + 3.5, y + 3.5, w - 7.0, h - 8.0), id, shows, bar);
    let light = if shows == Shows::Dark {
        "#D08A2A"
    } else {
        "#3E9B46"
    };
    let _ = write!(
        svg,
        "<path d='M{} {}h3v1h-3z' fill='{light}'/>",
        x + w - 6.0,
        foot - 2.5
    );
}

fn laptop(svg: &mut String, (x, y, w, h): Place, id: u32, shows: Shows, bar: bool) {
    let _ = write!(
        svg,
        "<path d='M{x} {y}h{w}v{h}h-{w}z' fill='url(#b)' stroke='url(#e)' stroke-linejoin='round'/>"
    );
    glass(svg, (x + 3.5, y + 3.5, w - 7.0, h - 7.0), id, shows, bar);
    let (below, front) = (y + h + 1.0, y + h + 6.0);
    let (left, wide) = (x - 3.0, w + 6.0);
    let _ = write!(
        svg,
        "<path d='M{x} {below}h{w}l3 5h-{wide}z' fill='url(#b)' stroke='url(#e)' stroke-linejoin='round'/><path d='M{left} {front}h{wide}v1.5h-{wide}z' fill='url(#n)' stroke='url(#e)' stroke-linejoin='round'/>\
         <path d='M{} {}h{}' stroke='#6F6A5B' opacity='.8'/>",
        x + 3.0,
        y + h + 3.0,
        w - 6.0
    );
}

impl Screens {
    fn svg(self) -> String {
        const SAME: Shows = Shows::Window((0.2, 0.18, 0.6, 0.55));
        let across = Shows::Across(match self.laptop {
            true => (24.0, 23.0, 38.0, 10.0),
            false => (38.0, 22.0, 38.0, 11.0),
        });
        let (one, two) = match self.show {
            Projection::OnlyFirst => (SAME, Shows::Dark),
            Projection::Duplicate => (SAME, SAME),
            Projection::Extend => (across, across),
            Projection::OnlySecond => (Shows::Dark, SAME),
        };
        // The taskbar is on the first one that is on, and on both if they show the same.
        let bars = (
            self.show != Projection::OnlySecond,
            matches!(self.show, Projection::Duplicate | Projection::OnlySecond),
        );
        let faded = !self.second && self.show != Projection::OnlyFirst;
        let mut svg = format!(
            "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 96 50'>{DEFS}<g opacity='{}'>",
            if faded { 0.4 } else { 1.0 }
        );
        let second = match self.laptop {
            true => {
                laptop(&mut svg, (4.5, 17.5, 34.0, 23.0), 1, one, bars.0);
                (47.5, 5.5, 45.0, 36.0)
            }
            false => {
                monitor(&mut svg, (1.5, 15.5, 54.0, 26.0), 1, one, bars.0);
                (60.5, 17.5, 34.0, 24.0)
            }
        };
        if self.second {
            monitor(&mut svg, second, 2, two, bars.1);
        } else {
            let (x, y, w, h) = second;
            let (middle, foot) = (x + w / 2.0, y + h);
            let _ = write!(
                svg,
                "<path d='M{x} {y}h{w}v{h}h-{w}zM{} {foot}v3h7v-3M{} {}h17l2 3h-21z' fill='none' stroke='#808080' stroke-dasharray='2 2'/>",
                middle - 3.5,
                middle - 8.5,
                foot + 3.0
            );
        }
        svg.push_str("</g></svg>");
        svg
    }
}

/// The picture, as long as its size stays the same.
#[derive(Default)]
struct Kept(Option<(Screens, Size, Arc<Picture>)>);

impl Control for Screens {
    fn draw(&self, cx: &mut DrawCx) {
        let place = cx.rect();
        let size = place.size();
        let kept = cx.state::<Kept>().0.take();
        let kept = kept.filter(|(screens, at, _)| (*screens, *at) == (*self, size));
        let (wide, high) = (size.width.max(1) as u32, size.height.max(1) as u32);
        let picture = kept
            .map(|(.., picture)| picture)
            .or_else(|| Picture::from_svg(&self.svg(), wide, high).map(Arc::new));
        if let Some(picture) = picture {
            cx.state::<Kept>().0 = Some((*self, size, picture.clone()));
            cx.picture(picture, place);
        }
    }
}

/// The words beside it say the same.
pub fn drawn(screens: Screens, [width, height]: [f32; 2]) -> View {
    View {
        control: Some(Rc::new(screens)),
        ..View::new()
    }
    .size(width, height)
    .rigid()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_choice_has_a_drawing_of_its_own() {
        let mut seen: Vec<Arc<Picture>> = Vec::new();
        for (laptop, second) in [(true, true), (true, false), (false, true), (false, false)] {
            for show in Projection::ALL {
                let screens = Screens {
                    show,
                    laptop,
                    second,
                };
                let picture = Picture::from_svg(&screens.svg(), 192, 100);
                let picture = picture.unwrap_or_else(|| panic!("{screens:?} is no drawing"));
                assert!(
                    seen.iter().all(|other| **other != picture),
                    "{screens:?} looks like another one"
                );
                seen.push(Arc::new(picture));
            }
        }
    }
}
