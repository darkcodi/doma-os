//! The list at a field: where it goes, and what is in it.

use doma_desktop::Front;
use doma_keys::firefox::{Offer, Place};
use doma_toolkit::*;

/// As the compositor knows it, which gives it the arrows, Enter and Escape.
const NAME: &str = "keys-list";
const ROW: &str = "keys-desk.row.";
/// Of a row, as in a drop-down.
const HIGH: f32 = 18.0;
/// Above and below a line between two parts of the list.
const AROUND: f32 = 3.0;
const NARROWEST: f32 = 240.0;
/// A field can be as wide as the page.
const WIDEST: f32 = 480.0;
/// About so wide is a letter, and what stands beside the words of a row.
const LETTER: f32 = 6.3;
const BESIDE: f32 = 36.0;

#[derive(Debug, Clone, PartialEq)]
pub struct List {
    /// From the left and the top of the display. Or from its bottom, if there is no room below the field.
    left: f32,
    from_edge: f32,
    is_above: bool,
    width: f32,
    /// How many rows were there when it opened. More of them go where no other one has to move.
    first: usize,
    /// The marked one, by its number in the offer.
    pub at: usize,
}

/// White behind a picture, because the fingerprint has the very blue of a marked row.
#[derive(Debug, Clone, PartialEq)]
struct White;

impl Control for White {
    fn draw(&self, cx: &mut DrawCx) {
        let (rect, white) = (cx.rect(), cx.look.color(Paint::Doc));
        cx.fill(rect, white);
    }
}

/// The number of a row in the offer.
pub fn row_of(id: &str) -> Option<usize> {
    id.strip_prefix(ROW)?.parse().ok()
}

/// Whether this process is that one, or was started by it, also over others.
pub fn is_below(mut pid: i32, above: i32) -> bool {
    for _ in 0..16 {
        if pid == above {
            return true;
        }
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default();
        // The name can have anything in it.
        let after = stat.rsplit(')').next().unwrap_or_default();
        let parent = after.split_whitespace().nth(1);
        match parent.and_then(|parent| parent.parse().ok()) {
            Some(parent) if parent > 1 => pid = parent,
            _ => return false,
        }
    }
    false
}

impl List {
    /// `None` for what is a window and no list.
    pub fn at(offer: &Offer, front: &Front) -> Option<List> {
        let display = &front.display;
        let (x, top, bottom, width) = match offer.place {
            Place::Field(place) => {
                let [x, y, width, height] = place.map(|one| one / front.scale.max(0.1));
                let window = front.window.as_ref()?;
                // Firefox counts from the corner of its picture, with a shadow that nobody sees.
                let (left, above) = window.shadow.unwrap_or_default();
                let top = window.bounds.y + y - above;
                (window.bounds.x + x - left, top, top + height, width)
            }
            Place::Pointer => (front.pointer.0, front.pointer.1, front.pointer.1, 0.0),
            Place::Window | Place::Balloon | Place::Other => return None,
        };
        // What tells two passkeys of one account apart is at the end of their rows.
        let words = offer.choices.iter().filter_map(|choice| choice.words());
        let longest = words.map(|words| words.chars().count()).max();
        let needs = longest.unwrap_or_default() as f32 * LETTER + BESIDE;
        let mut list = List {
            left: 0.0,
            from_edge: 0.0,
            is_above: false,
            width: (width as f32).max(needs).clamp(NARROWEST, WIDEST),
            first: offer.choices.len(),
            at: 0,
        };
        let high = f64::from(list.height(offer));
        let (top, bottom) = (top - display.y, bottom - display.y);
        // Below the field, unless there is only room above it. A field that is scrolled half out of sight still has its list on the display.
        list.is_above = bottom + high > display.height && top > high;
        list.from_edge = match list.is_above {
            true => (display.height - top).clamp(0.0, display.height) as f32,
            false => bottom.min(display.height - high).max(0.0) as f32,
        };
        let most = (display.width - f64::from(list.width)).max(0.0);
        // Its words begin where those of the field do.
        list.left = (x - display.x).clamp(0.0, most) as f32;
        list.at = list.rows(offer).first().copied().unwrap_or_default();
        Some(list)
    }

    /// Those that show, from top to bottom.
    fn rows(&self, offer: &Offer) -> Vec<usize> {
        self.parts(offer).concat()
    }

    /// The accounts, what isn't one, and what has come since it opened. There is a line between them.
    fn parts(&self, offer: &Offer) -> [Vec<usize>; 3] {
        let those = |fits: &dyn Fn(usize) -> bool| -> Vec<usize> {
            let shows = |at: &usize| offer.choices[*at].words().is_some();
            let all = (0..offer.choices.len()).filter(shows);
            all.filter(|at| fits(*at)).collect()
        };
        let own = those(&|at| at < self.first && !offer.choices[at].is_below());
        let below = those(&|at| at < self.first && offer.choices[at].is_below());
        let more = those(&|at| at >= self.first);
        // It hangs at its lower edge there, so everything above that would move.
        match self.is_above {
            true => [more, own, below],
            false => [own, below, more],
        }
    }

    fn height(&self, offer: &Offer) -> f32 {
        let parts = self.parts(offer);
        let parts = parts.iter().filter(|part| !part.is_empty());
        let rows: usize = parts.clone().map(Vec::len).sum();
        // The first line, a line between two parts, and the edge.
        (rows + 1) as f32 * HIGH + parts.count() as f32 * (2.0 * AROUND + 1.0) + 2.0
    }

    /// The next row, and after the last one the first.
    pub fn go(&mut self, offer: &Offer, by: isize) {
        let rows = self.rows(offer);
        let Some(count) = isize::try_from(rows.len()).ok().filter(|count| *count > 0) else {
            return;
        };
        let now = rows.iter().position(|at| *at == self.at).unwrap_or(0) as isize;
        self.at = rows[(now + by).rem_euclid(count) as usize];
    }

    pub fn window(&self) -> WindowSpec {
        let edge = self.from_edge.into();
        let (sides, margins) = match self.is_above {
            true => (
                [false, false, true, true],
                [0.0.into(), 0.0.into(), edge, self.left.into()],
            ),
            false => (
                [true, false, false, true],
                [edge, 0.0.into(), 0.0.into(), self.left.into()],
            ),
        };
        let bar = Bar {
            name: NAME.into(),
            layer: Layer::Overlay,
            sides,
            margins,
            // Also over the taskbar.
            keeps_free: -1.0,
            // The field keeps it, so typing goes on.
            keyboard: BarKeyboard::None,
            display: None,
        };
        WindowSpec::bar(NAME, bar, Extent::Fit)
    }

    pub fn view(&self, offer: &Offer) -> View {
        let row_of = |at: &usize| {
            let choice = &offer.choices[*at];
            let picture = match choice.icon() {
                Some(name @ "fingerprint") if *at == self.at => {
                    View::of("", Role::None, White).child(icon(name, 16.0))
                }
                Some(name) => icon(name, 16.0),
                None => gap(16.0),
            };
            let words = choice.words().unwrap_or_default();
            row([picture, text(words.clone()).grow()])
                .role(Kit::ListBoxOption)
                .name(words)
                .gap(5.0)
                .align(Align::Center)
                .paddings(0.0, 4.0, 0.0, 4.0)
                .height(HIGH)
                // Marked in blue although the keyboard belongs to Firefox, as in a menu.
                .surface(Part::MenuItem)
                .selected(*at == self.at)
                .id(format!("{ROW}{at}"))
                .with_hover()
                .clickable()
        };
        let line = || separator().margins(AROUND, 3.0, AROUND, 3.0);
        let head = row([text(offer.head()).soft().grow()])
            .align(Align::Center)
            .paddings(0.0, 4.0, 0.0, 4.0)
            .height(HIGH)
            .role(Kit::Label)
            .name(offer.head())
            .id("keys-desk.site");
        let mut all = vec![head];
        for part in self.parts(offer).iter().filter(|part| !part.is_empty()) {
            all.push(line());
            all.extend(part.iter().map(row_of));
        }
        column(all)
            .align(Align::Stretch)
            .surface(Part::DropList)
            .padding(1.0)
            .width(self.width)
    }
}
