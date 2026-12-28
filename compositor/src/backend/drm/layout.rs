//! Which displays are on, in which mode and where. Plain data, without the kernel, so that every case can be tested.
//!
//! What a person wants is a [`Wish`]. It names displays by maker, model and serial number, also ones that are at the office at
//! the moment. [`Wish::resolve`] turns it into a layout for what is plugged in right now. Two promises hold for every wish:
//! a display that nobody has mentioned is on, and as long as anything is plugged in, something is on.
//!
//! What shows on several displays is a [`Projection`]. It belongs to exactly those that are plugged in together, and comes back with
//! them. It never turns on what somebody has turned off, unless too few would be left for it. Behind a closed
//! lid, the panel is off as long as there is another display, whatever is chosen:
//!
//! | | With two displays | With more |
//! | --- | --- | --- |
//! | `OnlyFirst` | The first one, which on a laptop is its own | The same |
//! | `Duplicate` | The first one, and its picture on the other | Its picture on all others |
//! | `Extend` | Each one is a part of the desktop | The same |
//! | `OnlySecond` | The other one | All but the first |

use std::collections::BTreeMap;

use doma_profile::Projection;
use doma_screens::protocol::Display;

/// The highest refresh rate that is chosen without being asked for. A faster one only costs power.
const FASTEST: u32 = 121_000;
/// Two rates this close are the same for a person. 59.94 and 60 Hz are.
const SAME_RATE: u32 = 1_000;

/// A mode of a display, in the words of the profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Mode {
    pub width: u32,
    pub height: u32,
    /// Millihertz.
    pub refresh: u32,
    /// The maker recommends it.
    pub preferred: bool,
    /// Every other line at a time. Never chosen without being asked for.
    pub interlaced: bool,
}

/// A display that is plugged in.
#[derive(Debug, Clone, PartialEq)]
pub struct Plugged {
    pub name: String,
    /// The panel of a laptop.
    pub built_in: bool,
    /// Width and height in millimeters, 0 if the display doesn't know.
    pub size: (u32, u32),
    pub modes: Vec<Mode>,
}

/// One display that will be on.
#[derive(Debug, Clone, PartialEq)]
pub struct Placed {
    /// What it will be like. The mode is one that the display has.
    pub display: Display,
    /// Which one of [`Plugged::modes`].
    pub mode: usize,
    /// It shows the same as this one, and is no part of the desktop of its own.
    pub same_as: Option<String>,
}

/// What a person wants, for displays that are here and for others.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Wish {
    /// `None` is off.
    known: BTreeMap<String, Option<Display>>,
    /// By [`Projection::of`] the displays that are plugged in together.
    together: BTreeMap<String, Projection>,
}

impl Wish {
    /// Exactly these are parts of the desktop, of all that are plugged in now. Others that were known keep their places for later.
    pub fn set(&mut self, plugged: &[Plugged], lid_closed: bool, on: Vec<Display>) {
        let together = Projection::of(names(&self.meant(plugged, lid_closed)));
        if self.together.contains_key(&together) {
            let mut now = self.resolve(plugged, lid_closed, false);
            now.retain(|placed| placed.same_as.is_none());
            let same =
                now.len() == on.len() && on.iter().all(|display| known_in(&now, &display.name));
            if same {
                // They are only larger or somewhere else. The rest shows what it has shown.
                self.known
                    .extend(on.into_iter().map(|one| (one.name.clone(), Some(one))));
                return;
            }
            self.together.remove(&together);
        }
        // The panel behind a closed lid isn't off. It comes back with the lid.
        for display in plugged
            .iter()
            .filter(|one| !is_behind_the_lid(one, plugged, lid_closed))
        {
            self.known.insert(display.name.clone(), None);
        }
        for display in on {
            self.known.insert(display.name.clone(), Some(display));
        }
    }

    /// Forgets where displays were and starts with this. Without a word about `together`, that stays.
    pub fn replace(
        &mut self,
        on: Vec<Display>,
        off: Vec<String>,
        together: Option<BTreeMap<String, Projection>>,
    ) {
        self.known.clear();
        self.change(on, off, together);
    }

    /// The same for the displays that are named, and all others stay as they are.
    pub fn change(
        &mut self,
        on: Vec<Display>,
        off: Vec<String>,
        together: Option<BTreeMap<String, Projection>>,
    ) {
        self.known.extend(off.into_iter().map(|name| (name, None)));
        self.known
            .extend(on.into_iter().map(|one| (one.name.clone(), Some(one))));
        if let Some(together) = together {
            let written = together.into_iter();
            self.together = written
                .map(|(names, show)| (Projection::of([&*names]), show))
                .collect();
        }
    }

    /// Goes back to these, of all that are plugged in now, and to what else was wished for `before`. A display that wasn't there
    /// then is new again.
    pub fn restore(
        &mut self,
        plugged: &[Plugged],
        on: Vec<Display>,
        off: Vec<String>,
        before: &Wish,
    ) {
        for Plugged { name, .. } in plugged {
            match before.known.get(name) {
                Some(known) => self.known.insert(name.clone(), known.clone()),
                None => self.known.remove(name),
            };
        }
        self.together = before.together.clone();
        let chosen = [false, true].iter().any(|closed| {
            let meant = Projection::of(names(&self.meant(plugged, *closed)));
            self.together.contains_key(&meant)
        });
        if !chosen {
            self.known.extend(off.into_iter().map(|name| (name, None)));
        }
        self.known
            .extend(on.into_iter().map(|one| (one.name.clone(), Some(one))));
    }

    /// Where somebody wants this display, and in which mode.
    pub fn known(&self, name: &str) -> Option<&Display> {
        self.known.get(name)?.as_ref()
    }

    /// Shows this on the displays that are plugged in, now and whenever they are again. Returns whether there are enough of them.
    pub fn project(&mut self, plugged: &[Plugged], lid_closed: bool, show: Projection) -> bool {
        let open = open(plugged, lid_closed);
        if open.len() < 2 {
            return false;
        }
        self.together.insert(Projection::of(names(&open)), show);
        true
    }

    /// The displays that this is about: all of them, or those beside a closed laptop if somebody has chosen something for them. Until
    /// then, what was chosen with the lid open goes on to count.
    fn meant<'a>(&self, plugged: &'a [Plugged], lid_closed: bool) -> Vec<&'a Plugged> {
        let open = open(plugged, lid_closed);
        match open.len() > 1 && self.together.contains_key(&Projection::of(names(&open))) {
            true => open,
            false => usable(plugged),
        }
    }

    /// What shows on the displays that are plugged in. `None` if there are fewer than two. A laptop with its lid closed is like a
    /// computer without a panel.
    pub fn projection(&self, plugged: &[Plugged], lid_closed: bool) -> Option<Projection> {
        let open = open(plugged, lid_closed);
        let first = open.first().filter(|_| open.len() > 1)?;
        if let Some(show) = self.together.get(&Projection::of(names(&open))) {
            return Some(*show);
        }
        // Nobody has chosen one for these, but somebody may have turned some of them off, or chosen one with the lid open.
        let on = self.resolve(plugged, lid_closed, false);
        let twice = on.iter().any(|placed| placed.same_as.is_some());
        Some(match known_in(&on, &first.name) {
            true if twice => Projection::Duplicate,
            true if on.len() == 1 => Projection::OnlyFirst,
            true => Projection::Extend,
            false => Projection::OnlySecond,
        })
    }

    /// The layout for what is plugged in, the first display first. `lid_closed` turns the panel of the laptop off if there is
    /// another display, also one that was off. `dark` allows that nothing is on, which only a layout on trial may do.
    pub fn resolve(&self, plugged: &[Plugged], lid_closed: bool, dark: bool) -> Vec<Placed> {
        self.resolve_for(plugged, lid_closed, dark, None)
    }

    /// Duplicate uses Main as its source, so the password can stay there while copies are covered.
    pub fn resolve_for(
        &self,
        plugged: &[Plugged],
        lid_closed: bool,
        dark: bool,
        main: Option<&str>,
    ) -> Vec<Placed> {
        let usable = self.meant(plugged, lid_closed);
        let wants = |display: &&Plugged| !matches!(self.known.get(&display.name), Some(None));
        let mut on: Vec<&Plugged> = usable.iter().copied().filter(wants).collect();
        let show = self.together.get(&Projection::of(names(&usable)));
        let show = show.filter(|_| usable.len() > 1);
        match show {
            None => {}
            Some(Projection::OnlyFirst) => on = usable[..1].to_vec(),
            Some(Projection::Duplicate | Projection::Extend) => {
                if on.len() < 2 {
                    on = usable.clone();
                }
            }
            Some(Projection::OnlySecond) => {
                on.retain(|display| display.name != usable[0].name);
                if on.is_empty() {
                    on = usable[1..].to_vec();
                }
            }
        }
        let others = usable.iter().copied().filter(|display| !display.built_in);
        if lid_closed && others.clone().next().is_some() {
            on.retain(|display| !display.built_in);
            if on.is_empty() && !dark {
                // Only the panel was asked for, and nobody can see that now.
                on = others.collect();
            }
        }
        if on.is_empty() && !dark {
            // Off is no answer when it is the only one left. An owner who unplugs the other display wants to go on here.
            on = usable;
        }
        let copies = match show {
            Some(Projection::Duplicate) if on.len() > 1 => {
                if let Some(index) = on.iter().position(|d| Some(d.name.as_str()) == main) {
                    on.swap(0, index);
                }
                on.split_off(1)
            }
            _ => Vec::new(),
        };

        let mut placed: Vec<Placed> = Vec::new();
        let mut unplaced = Vec::new();
        for display in on {
            match self.known.get(&display.name) {
                Some(Some(wanted)) => placed.push(fit(display, wanted)),
                _ => unplaced.push(display),
            }
        }
        // New ones stand to the right of everything, so that nothing that is there moves.
        for display in unplaced {
            let mut new = usual(display);
            if let Some((x, y)) = right_of(&placed) {
                (new.display.x, new.display.y) = (x, y);
            }
            placed.push(new);
        }
        if let Some(first) = placed.first().cloned() {
            for display in copies {
                let known = self.known.get(&display.name).and_then(Option::as_ref);
                placed.push(copy(&first, display, known));
            }
        }
        placed
    }
}

/// A display without a mode can show nothing.
fn usable(plugged: &[Plugged]) -> Vec<&Plugged> {
    let shows = |display: &&Plugged| !display.modes.is_empty();
    plugged.iter().filter(shows).collect()
}

/// Whether nobody means this display: it is the panel of a laptop whose lid is closed, and there is another one.
pub fn is_behind_the_lid(display: &Plugged, plugged: &[Plugged], lid_closed: bool) -> bool {
    lid_closed && display.built_in && usable(plugged).iter().any(|other| !other.built_in)
}

/// All that a person can look at.
fn open(plugged: &[Plugged], lid_closed: bool) -> Vec<&Plugged> {
    let mut open = usable(plugged);
    open.retain(|display| !is_behind_the_lid(display, plugged, lid_closed));
    open
}

fn names<'a>(displays: &[&'a Plugged]) -> Vec<&'a str> {
    displays.iter().map(|display| &*display.name).collect()
}

fn known_in(placed: &[Placed], name: &str) -> bool {
    placed.iter().any(|placed| placed.display.name == name)
}

/// A display that shows the same as the first one. If it can have just as many pixels, it has them: every one is as sharp as on the
/// first, and nothing has to be drawn in another size. Otherwise it stays as it is best, and the picture is made to fit.
fn copy(first: &Placed, display: &Plugged, known: Option<&Display>) -> Placed {
    let rotation = known.map_or(0, |known| known.rotation);
    let Display {
        mut width,
        mut height,
        refresh,
        ..
    } = first.display;
    if first.display.rotation % 180 != rotation % 180 {
        std::mem::swap(&mut width, &mut height);
    }
    let modes = display.modes.iter().enumerate();
    let same = modes
        .filter(|(_, mode)| (mode.width, mode.height, mode.interlaced) == (width, height, false))
        .min_by_key(|(_, mode)| (mode.refresh > FASTEST, mode.refresh.abs_diff(refresh)))
        .map(|(index, _)| index);
    Placed {
        same_as: Some(first.display.name.clone()),
        ..placed(
            display,
            same.unwrap_or_else(|| usual_mode(display)),
            Display {
                scale: first.display.scale,
                rotation,
                x: first.display.x,
                y: first.display.y,
                ..Display::default()
            },
        )
    }
}

/// A display the way it was set, in the nearest mode it has.
fn fit(display: &Plugged, wanted: &Display) -> Placed {
    let mode = find(display, wanted).unwrap_or_else(|| usual_mode(display));
    placed(display, mode, wanted.clone())
}

/// The mode with this size and rate. `None` if the display hasn't got the size.
pub fn find(display: &Plugged, wanted: &Display) -> Option<usize> {
    display
        .modes
        .iter()
        .enumerate()
        .filter(|(_, mode)| (mode.width, mode.height) == (wanted.width, wanted.height))
        .min_by_key(|(_, mode)| (mode.interlaced, mode.refresh.abs_diff(wanted.refresh)))
        .map(|(index, _)| index)
}

/// Why a display can't be the way somebody asked for. For a layout that is tried now, where the nearest mode would be a
/// surprise.
pub fn check(display: &Plugged, wanted: &Display) -> Result<(), String> {
    let Some(mode) = find(display, wanted).map(|index| display.modes[index]) else {
        return Err(format!(
            "it can't show {} × {} pixels. Choose one of the sizes it has",
            wanted.width, wanted.height
        ));
    };
    if mode.refresh.abs_diff(wanted.refresh) > SAME_RATE {
        return Err(format!(
            "it can't show {} × {} pixels at {} Hz, only at {} Hz",
            wanted.width,
            wanted.height,
            wanted.refresh.div_ceil(1000),
            mode.refresh.div_ceil(1000)
        ));
    }
    Ok(())
}

/// A display that nobody has set up yet.
fn usual(display: &Plugged) -> Placed {
    let index = usual_mode(display);
    let mode = display.modes[index];
    let scale = scale(display, mode);
    placed(
        display,
        index,
        Display {
            scale,
            rotation: 0,
            x: 0,
            y: 0,
            ..Display::default()
        },
    )
}

fn placed(plugged: &Plugged, mode: usize, wanted: Display) -> Placed {
    let Mode {
        width,
        height,
        refresh,
        ..
    } = plugged.modes[mode];
    Placed {
        display: Display {
            name: plugged.name.clone(),
            width,
            height,
            refresh,
            ..wanted
        },
        mode,
        same_as: None,
    }
}

/// The size the maker recommends, or the largest, as fast as is any good.
fn usual_mode(display: &Plugged) -> usize {
    let modes = || display.modes.iter().enumerate();
    let area = |mode: &Mode| u64::from(mode.width) * u64::from(mode.height);
    let Some((_, best)) =
        modes().max_by_key(|(_, mode)| (mode.preferred, !mode.interlaced, area(mode)))
    else {
        return 0;
    };
    let same = |mode: &Mode| {
        (mode.width, mode.height, mode.interlaced) == (best.width, best.height, best.interlaced)
    };
    modes()
        .filter(|(_, mode)| same(mode) && mode.refresh <= FASTEST)
        .max_by_key(|(_, mode)| mode.refresh)
        .or_else(|| {
            modes()
                .filter(|(_, mode)| same(mode))
                .min_by_key(|(_, mode)| mode.refresh)
        })
        .map_or(0, |(index, _)| index)
}

/// Other modes to try, in this order, when the graphics card or the cable can't do what was chosen: slower, then smaller.
pub fn fallbacks(display: &Plugged, chosen: usize) -> Vec<usize> {
    let Some(first) = display.modes.get(chosen) else {
        return Vec::new();
    };
    let area = |mode: &Mode| u64::from(mode.width) * u64::from(mode.height);
    let mut others: Vec<usize> = (0..display.modes.len())
        .filter(|index| *index != chosen)
        .filter(|index| {
            let mode = &display.modes[*index];
            let same_size = (mode.width, mode.height) == (first.width, first.height);
            !mode.interlaced
                && (area(mode) < area(first) || same_size && mode.refresh < first.refresh)
        })
        .collect();
    others.sort_by_key(|index| {
        let mode = &display.modes[*index];
        std::cmp::Reverse((area(mode), mode.refresh))
    });
    // The next slower rates, then one rate for each smaller size: a try takes the display a moment.
    let mut sizes = Vec::new();
    others.retain(|index| {
        let mode = &display.modes[*index];
        let size = (mode.width, mode.height);
        let same_size = size == (first.width, first.height);
        same_size
            || !sizes.contains(&size) && {
                sizes.push(size);
                true
            }
    });
    others.truncate(8);
    others
}

/// How large things have to be to have the same size everywhere, in quarters.
fn scale(display: &Plugged, mode: Mode) -> f64 {
    let (width, height) = display.size;
    // A projector or a television often claims a size that is only the shape of its picture.
    if width < 100 || height < 60 || (width, height) == (160, 90) || (width, height) == (160, 100) {
        return 1.0;
    }
    let diagonal = |width: u32, height: u32| f64::from(width).hypot(f64::from(height));
    let dots = diagonal(mode.width, mode.height) / (diagonal(width, height) / 25.4);
    // Laptops are nearer to the eyes than displays on a desk.
    let ordinary = if display.built_in { 135.0 } else { 110.0 };
    let wanted = (dots / ordinary * 4.0).round() / 4.0;
    // Enough room for a window has to be left.
    let most = (f64::from(mode.width) / 960.0).min(f64::from(mode.height) / 540.0);
    let most = (most * 4.0).floor() / 4.0;
    wanted.min(most).clamp(1.0, 3.0)
}

/// The top right corner of a layout.
fn right_of(placed: &[Placed]) -> Option<(i32, i32)> {
    placed
        .iter()
        .map(|placed| {
            let display = &placed.display;
            let width = match display.rotation % 180 {
                0 => display.width,
                _ => display.height,
            };
            let width = (f64::from(width) / display.scale).ceil() as i32;
            (display.x.saturating_add(width), display.y)
        })
        .max_by_key(|(x, _)| *x)
}

/// Gives every display one of the pipes of the graphics card (a CRTC). `possible` lists which ones each display can use, and
/// `now` the one it has. Whoever has one keeps it if that is possible at all, because changing it makes the display go dark for
/// a moment. `None` if there aren't enough.
pub fn share_pipes<T: Copy + PartialEq>(possible: &[(Vec<T>, Option<T>)]) -> Option<Vec<T>> {
    fn next<T: Copy + PartialEq>(
        possible: &[(Vec<T>, Option<T>)],
        keep: bool,
        taken: &mut Vec<T>,
    ) -> bool {
        let Some((pipes, now)) = possible.get(taken.len()) else {
            return true;
        };
        // What another display has is the last choice.
        let others: Vec<T> = possible.iter().filter_map(|(_, now)| *now).collect();
        let mut order: Vec<T> = match (keep, now) {
            (true, Some(now)) => vec![*now],
            _ => pipes.clone(),
        };
        order.sort_by_key(|pipe| (Some(*pipe) != *now, others.contains(pipe)));
        for pipe in order {
            if !pipes.contains(&pipe) || taken.contains(&pipe) {
                continue;
            }
            taken.push(pipe);
            if next(possible, keep, taken) {
                return true;
            }
            taken.pop();
        }
        false
    }
    // At most a handful of displays and pipes, so trying everything is no work.
    [true, false].into_iter().find_map(|keep| {
        let mut taken = Vec::new();
        next(possible, keep, &mut taken).then_some(taken)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mode(width: u32, height: u32, hertz: f64) -> Mode {
        Mode {
            width,
            height,
            refresh: (hertz * 1000.0) as u32,
            preferred: false,
            interlaced: false,
        }
    }

    fn preferred(width: u32, height: u32, hertz: f64) -> Mode {
        Mode {
            preferred: true,
            ..mode(width, height, hertz)
        }
    }

    /// The displays of the first computers.
    fn wide() -> Plugged {
        Plugged {
            name: "Example Wide 40 1".into(),
            built_in: false,
            size: (930, 392),
            modes: vec![
                preferred(5120, 2160, 59.978),
                mode(5120, 2160, 119.99),
                mode(5120, 2160, 165.0),
                mode(3840, 2160, 60.0),
                mode(1920, 1080, 60.0),
            ],
        }
    }

    fn office() -> Plugged {
        Plugged {
            name: "Example Office 27 2".into(),
            built_in: false,
            size: (597, 336),
            modes: vec![mode(1920, 1080, 60.0), preferred(2560, 1440, 59.95)],
        }
    }

    fn laptop() -> Plugged {
        Plugged {
            name: "eDP-1".into(),
            built_in: true,
            size: (309, 174),
            modes: vec![preferred(1920, 1080, 60.0), mode(1920, 1080, 48.0)],
        }
    }

    fn shown(placed: &[Placed]) -> Vec<&str> {
        placed
            .iter()
            .map(|placed| placed.display.name.as_str())
            .collect()
    }

    fn wanted(plugged: &Plugged, x: i32, y: i32) -> Display {
        Display {
            x,
            y,
            ..usual(plugged).display
        }
    }

    #[test]
    fn a_new_computer_shows_something_sensible() {
        let placed = Wish::default().resolve(&[wide(), office()], false, false);
        let [first, second] = &placed[..] else {
            panic!("{placed:?}");
        };
        // The size that the maker recommends, and fast, but not faster than is any good.
        assert_eq!(
            (
                first.display.width,
                first.display.height,
                first.display.refresh
            ),
            (5120, 2160, 119_990)
        );
        assert_eq!(first.display.scale, 1.25);
        assert_eq!((first.display.x, first.display.y), (0, 0));
        assert_eq!((second.display.width, second.display.scale), (2560, 1.0));
        assert_eq!((second.display.x, second.display.y), (4096, 0));
        assert_eq!(office().modes[second.mode].width, 2560);
    }

    #[test]
    fn displays_that_dont_know_their_size_are_not_scaled() {
        for size in [(0, 0), (160, 90)] {
            let projector = Plugged {
                size,
                modes: vec![mode(3840, 2160, 60.0)],
                ..office()
            };
            assert_eq!(usual(&projector).display.scale, 1.0);
        }
        // A phone's panel is dense, and still leaves room for a window.
        let small = Plugged {
            size: (110, 62),
            modes: vec![mode(1920, 1080, 60.0)],
            ..office()
        };
        assert_eq!(usual(&small).display.scale, 2.0);
    }

    #[test]
    fn a_wish_survives_unplugging() {
        let mut wish = Wish::default();
        wish.set(
            &[laptop(), office()],
            false,
            vec![wanted(&laptop(), 0, 1440), wanted(&office(), 0, 0)],
        );
        let alone = wish.resolve(&[laptop()], false, false);
        assert_eq!(shown(&alone), ["eDP-1"]);
        let back = wish.resolve(&[laptop(), office()], false, false);
        assert_eq!((back[0].display.x, back[0].display.y), (0, 1440));
        assert_eq!((back[1].display.x, back[1].display.y), (0, 0));
    }

    #[test]
    fn what_was_turned_off_stays_off_and_what_is_new_is_on() {
        let mut wish = Wish::default();
        wish.set(&[laptop(), office()], false, vec![wanted(&office(), 0, 0)]);
        let placed = wish.resolve(&[laptop(), office()], false, false);
        assert_eq!(shown(&placed), ["Example Office 27 2"]);
        let placed = wish.resolve(&[laptop(), office(), wide()], false, false);
        assert_eq!(shown(&placed), ["Example Office 27 2", "Example Wide 40 1"]);
        assert_eq!(placed[1].display.x, 2560);
    }

    #[test]
    fn something_is_on_as_long_as_anything_is_plugged_in() {
        let mut wish = Wish::default();
        // Only the display at the office is on, and then it is unplugged.
        wish.set(&[laptop(), office()], false, vec![wanted(&office(), 0, 0)]);
        assert_eq!(shown(&wish.resolve(&[laptop()], false, false)), ["eDP-1"]);
        // Nothing is on. Only a trial may do that.
        wish.set(&[laptop()], false, vec![]);
        assert_eq!(shown(&wish.resolve(&[laptop()], false, false)), ["eDP-1"]);
        assert!(wish.resolve(&[laptop()], false, true).is_empty());
        assert!(wish.resolve(&[], false, false).is_empty());
        // A display that reports no mode can't be used.
        let broken = Plugged {
            modes: vec![],
            ..office()
        };
        assert!(wish.resolve(&[broken], false, false).is_empty());
    }

    #[test]
    fn closing_the_lid_moves_everything_to_the_other_display() {
        let wish = Wish::default();
        let both = [laptop(), office()];
        assert_eq!(
            shown(&wish.resolve(&both, true, false)),
            ["Example Office 27 2"]
        );
        assert_eq!(shown(&wish.resolve(&both, false, false)).len(), 2);
        // Without another one, whatever the lid does, the session has a display.
        assert_eq!(shown(&wish.resolve(&[laptop()], true, false)), ["eDP-1"]);
        // Neither does a display that somebody has turned off leave them in the dark.
        let mut wish = Wish::default();
        wish.set(&both, false, vec![wanted(&laptop(), 0, 0)]);
        assert_eq!(shown(&wish.resolve(&both, false, false)), ["eDP-1"]);
        assert_eq!(shown(&wish.resolve(&both, true, false)), [OFFICE]);
        assert!(wish.resolve(&both, true, true).is_empty());
    }

    #[test]
    fn after_a_trial_everything_is_as_before() {
        let mut wish = Wish::default();
        let both = [laptop(), office()];
        wish.set(&both, false, vec![wanted(&office(), 0, 0)]);
        let before = wish.clone();
        wish.set(&both, false, vec![]);
        wish.restore(
            &both,
            vec![wanted(&office(), 0, 0)],
            vec!["eDP-1".into()],
            &before,
        );
        assert_eq!(wish, before);
        // A display that was plugged in during the trial is on afterwards.
        wish.set(&[laptop(), office(), wide()], false, vec![]);
        wish.restore(
            &[laptop(), office(), wide()],
            vec![wanted(&office(), 0, 0)],
            vec!["eDP-1".into()],
            &before,
        );
        let placed = wish.resolve(&[laptop(), office(), wide()], false, false);
        assert_eq!(shown(&placed), ["Example Office 27 2", "Example Wide 40 1"]);
    }

    #[test]
    fn a_layout_from_the_profile_replaces_all_others() {
        let mut wish = Wish::default();
        wish.set(&[laptop()], false, vec![]);
        wish.replace(vec![wanted(&office(), 7, 8)], vec!["Gone".into()], None);
        let placed = wish.resolve(&[laptop(), office()], false, false);
        // The laptop wasn't mentioned, so it is on, beside the other one.
        assert_eq!(shown(&placed), ["Example Office 27 2", "eDP-1"]);
        assert_eq!((placed[1].display.x, placed[1].display.y), (2567, 8));
    }

    #[test]
    fn a_mode_that_is_gone_becomes_the_usual_one() {
        let mut wish = Wish::default();
        let mut old = wanted(&office(), 0, 0);
        (old.width, old.height) = (3000, 2000);
        assert!(check(&office(), &old).unwrap_err().contains("3000 × 2000"));
        wish.set(&[office()], false, vec![old]);
        let placed = wish.resolve(&[office()], false, false);
        assert_eq!((placed[0].display.width, placed[0].mode), (2560, 1));
    }

    #[test]
    fn a_rate_is_the_nearest_one() {
        let mut display = wanted(&wide(), 0, 0);
        display.refresh = 60_000;
        assert_eq!(find(&wide(), &display), Some(0));
        assert_eq!(check(&wide(), &display), Ok(()));
        display.refresh = 144_000;
        let why = check(&wide(), &display).unwrap_err();
        assert!(why.contains("144 Hz, only at 165 Hz"), "{why}");
    }

    #[test]
    fn when_the_cable_is_too_slow_the_picture_gets_slower_first_and_then_smaller() {
        let display = wide();
        let tries: Vec<_> = fallbacks(&display, 1)
            .into_iter()
            .map(|index| (display.modes[index].width, display.modes[index].refresh))
            .collect();
        assert_eq!(tries, [(5120, 59_978), (3840, 60_000), (1920, 60_000)]);
        assert!(fallbacks(&display, 99).is_empty());
    }

    #[test]
    fn pipes_are_kept_and_shared_out() {
        // Nobody has one yet.
        let new = [(vec![1, 2, 3], None), (vec![1], None), (vec![1, 2], None)];
        assert_eq!(share_pipes(&new), Some(vec![3, 1, 2]));
        // Who has one keeps it.
        let kept = [(vec![1, 2], Some(2)), (vec![1, 2], None)];
        assert_eq!(share_pipes(&kept), Some(vec![2, 1]));
        // Unless another display can't do without it.
        let moved = [(vec![1, 2], Some(1)), (vec![1], None)];
        assert_eq!(share_pipes(&moved), Some(vec![2, 1]));
        assert_eq!(share_pipes(&[(vec![1], None), (vec![1], None)]), None);
        assert_eq!(share_pipes::<u32>(&[]), Some(vec![]));
    }

    /// A projector that knows the size of the laptop, and one that is older.
    fn projector(modes: Vec<Mode>) -> Plugged {
        Plugged {
            name: "Example Beam 3".into(),
            built_in: false,
            size: (160, 90),
            modes,
        }
    }

    /// Everything that is on, and what each shows a copy of.
    fn copies(placed: &[Placed]) -> Vec<(&str, Option<&str>)> {
        placed
            .iter()
            .map(|placed| (&*placed.display.name, placed.same_as.as_deref()))
            .collect()
    }

    fn projected(plugged: &[Plugged], show: Projection) -> Wish {
        let mut wish = Wish::default();
        assert!(wish.project(plugged, false, show));
        wish
    }

    const OFFICE: &str = "Example Office 27 2";
    const WIDE: &str = "Example Wide 40 1";

    #[test]
    fn main_screen_is_the_source_of_a_duplicate() {
        let mut wish = Wish::default();
        let desk = [office(), wide()];
        assert!(wish.project(&desk, false, Projection::Duplicate));
        let main = desk[1].name.as_str();
        let placed = wish.resolve_for(&desk, false, false, Some(main));
        assert_eq!(placed[0].display.name, main);
        assert_eq!(placed[1].same_as.as_deref(), Some(main));
    }

    #[test]
    fn four_things_can_show_on_several_displays() {
        use Projection::*;
        let two = [laptop(), office()];
        let three = [laptop(), office(), wide()];
        let shows = |plugged: &[Plugged], show, closed| -> Vec<(String, Option<String>)> {
            let wish = projected(plugged, show);
            assert_eq!(wish.projection(plugged, false), Some(show));
            let placed = wish.resolve(plugged, closed, false);
            let owned = copies(&placed).into_iter();
            owned
                .map(|(name, same)| (name.into(), same.map(Into::into)))
                .collect()
        };
        let part = |name: &str| (name.to_owned(), None);
        let copy = |name: &str, of: &str| (name.to_owned(), Some(of.to_owned()));
        for (show, closed, on_two, on_three) in [
            (OnlyFirst, false, vec![part("eDP-1")], vec![part("eDP-1")]),
            // Nobody sees the panel now. All others go on, so that nobody sits in the dark.
            (
                OnlyFirst,
                true,
                vec![part(OFFICE)],
                vec![part(OFFICE), part(WIDE)],
            ),
            (
                Duplicate,
                false,
                vec![part("eDP-1"), copy(OFFICE, "eDP-1")],
                vec![part("eDP-1"), copy(OFFICE, "eDP-1"), copy(WIDE, "eDP-1")],
            ),
            (
                Duplicate,
                true,
                vec![part(OFFICE)],
                vec![part(OFFICE), copy(WIDE, OFFICE)],
            ),
            (
                Extend,
                false,
                vec![part("eDP-1"), part(OFFICE)],
                vec![part("eDP-1"), part(OFFICE), part(WIDE)],
            ),
            (
                Extend,
                true,
                vec![part(OFFICE)],
                vec![part(OFFICE), part(WIDE)],
            ),
            (
                OnlySecond,
                false,
                vec![part(OFFICE)],
                vec![part(OFFICE), part(WIDE)],
            ),
            (
                OnlySecond,
                true,
                vec![part(OFFICE)],
                vec![part(OFFICE), part(WIDE)],
            ),
        ] {
            assert_eq!(shows(&two, show, closed), on_two, "{show:?} {closed}");
            assert_eq!(shows(&three, show, closed), on_three, "{show:?} {closed}");
        }
        // One display has no choice.
        let mut wish = Wish::default();
        assert!(!wish.project(&[laptop()], false, Duplicate));
        assert_eq!(wish.projection(&[laptop()], false), None);
    }

    #[test]
    fn what_shows_belongs_to_the_displays_that_are_plugged_in_together() {
        let home = [laptop(), office()];
        let mut wish = projected(&home, Projection::OnlySecond);
        assert!(wish.project(&[laptop(), wide()], false, Projection::Duplicate));
        // The only one that was on is unplugged. The other one goes on by itself.
        assert_eq!(shown(&wish.resolve(&[laptop()], false, false)), ["eDP-1"]);
        assert_eq!(shown(&wish.resolve(&home, false, false)), [OFFICE]);
        let work = wish.resolve(&[laptop(), wide()], false, false);
        assert_eq!(copies(&work), [("eDP-1", None), (WIDE, Some("eDP-1"))]);
        // Nobody has said anything about these two.
        let new = [office(), wide()];
        assert_eq!(wish.projection(&new, false), Some(Projection::Extend));
        // The profile can have the names in any order, and one that says nothing changes nothing.
        let written = [(format!("eDP-1 + {OFFICE}"), Projection::Extend)];
        wish.replace(vec![], vec![], Some(written.into()));
        assert_eq!(wish.projection(&home, false), Some(Projection::Extend));
        wish.replace(vec![], vec!["eDP-1".into()], None);
        assert_eq!(wish.resolve(&home, false, false).len(), 2);
    }

    #[test]
    fn a_copy_has_the_same_pixels_if_it_can() {
        let shows = |first: Plugged, other: Plugged, known: Option<Display>| {
            let both = [first, other];
            let mut wish = projected(&both, Projection::Duplicate);
            wish.known
                .extend(known.map(|one| (one.name.clone(), Some(one))));
            let copy = wish.resolve(&both, false, false).remove(1).display;
            (copy.width, copy.height, copy.refresh, copy.scale)
        };
        let beam = projector(vec![
            preferred(3840, 2160, 30.0),
            mode(1920, 1080, 50.0),
            mode(1920, 1080, 59.94),
            Mode {
                interlaced: true,
                ..mode(1920, 1080, 60.0)
            },
        ]);
        let scaled = Display {
            scale: 1.5,
            ..wanted(&laptop(), 0, 0)
        };
        assert_eq!(
            shows(laptop(), beam, Some(scaled)),
            (1920, 1080, 59_940, 1.5)
        );
        // Another shape and size. Whoever draws makes the picture fit, in pixels of its own.
        let old = projector(vec![preferred(1024, 768, 60.0), mode(800, 600, 60.0)]);
        assert_eq!(shows(laptop(), old, None), (1024, 768, 60_000, 1.25));
        // One that stands upright shows the pixels of one that lies, turned.
        let upright = Display {
            rotation: 90,
            ..wanted(&office(), 0, 0)
        };
        assert_eq!(shows(laptop(), office(), Some(upright)).0, 2560);
    }

    #[test]
    fn a_new_place_changes_nothing_about_what_shows() {
        let both = [laptop(), office()];
        let mut wish = projected(&both, Projection::Duplicate);
        wish.known
            .insert(OFFICE.into(), Some(wanted(&office(), -2560, 0)));
        let before = wish.clone();
        let larger = Display {
            scale: 2.0,
            ..wanted(&laptop(), 0, 0)
        };
        wish.set(&both, false, vec![larger]);
        let placed = wish.resolve(&both, false, false);
        assert_eq!(copies(&placed), [("eDP-1", None), (OFFICE, Some("eDP-1"))]);
        assert_eq!(placed[0].display.scale, 2.0);
        // Whoever turns the other one on for itself wants it for itself.
        let two = vec![wanted(&laptop(), 0, 0), wanted(&office(), 1920, 0)];
        wish.set(&both, false, two);
        assert_eq!(wish.projection(&both, false), Some(Projection::Extend));
        assert!(
            wish.resolve(&both, false, false)
                .iter()
                .all(|one| one.same_as.is_none())
        );
        // And if that was only a trial, both show the same again, and the place at home isn't forgotten.
        wish.restore(&both, vec![wanted(&laptop(), 0, 0)], vec![], &before);
        assert_eq!(wish.projection(&both, false), Some(Projection::Duplicate));
        assert_eq!(wish.known[OFFICE].as_ref().unwrap().x, -2560);
        // Turned off by hand, it is off, and that has a name, too.
        wish.set(&both, false, vec![]);
        wish.set(&both, false, vec![wanted(&laptop(), 0, 0)]);
        assert_eq!(wish.projection(&both, false), Some(Projection::OnlyFirst));
        assert!(wish.project(&both, false, Projection::Extend));
        assert_eq!(wish.resolve(&both, false, false).len(), 2);
    }

    #[test]
    fn a_display_that_was_turned_off_stays_off_if_enough_are_left() {
        let three = [laptop(), office(), wide()];
        let mut wish = Wish::default();
        let on = vec![wanted(&laptop(), 0, 0), wanted(&office(), 1920, 0)];
        wish.set(&three, false, on);
        assert_eq!(wish.projection(&three, false), Some(Projection::Extend));
        for (show, on) in [
            (Projection::Duplicate, vec!["eDP-1", OFFICE]),
            (Projection::Extend, vec!["eDP-1", OFFICE]),
            (Projection::OnlySecond, vec![OFFICE]),
        ] {
            wish.project(&three, false, show);
            assert_eq!(shown(&wish.resolve(&three, false, false)), on);
        }
    }

    #[test]
    fn whatever_is_chosen_somebody_can_see_something() {
        let all = [laptop(), office(), wide()];
        let some = |bits: usize| -> Vec<Plugged> {
            let these = all.iter().enumerate();
            these
                .filter(|(at, _)| bits >> at & 1 == 1)
                .map(|(_, one)| one.clone())
                .collect()
        };
        let mut shows = vec![None];
        shows.extend(Projection::ALL.map(Some));
        for (show, on) in shows
            .iter()
            .flat_map(|show| (0..8).map(move |on| (show, on)))
        {
            for (together, plugged) in (1..8).flat_map(|one| (1..8).map(move |two| (one, two))) {
                let mut wish = Wish::default();
                let left_on = some(on).iter().map(|one| wanted(one, 0, 0)).collect();
                wish.set(&all, false, left_on);
                if let Some(show) = show {
                    let together = Projection::of(names(&usable(&some(together))));
                    wish.together.insert(together, *show);
                }
                let plugged = some(plugged);
                for closed in [false, true] {
                    let placed = wish.resolve(&plugged, closed, false);
                    let seen =
                        |one: &Placed| !closed || one.display.name != "eDP-1" || plugged.len() == 1;
                    let why =
                        format!("{show:?}, {on:b}, closed: {closed}, {plugged:?}: {placed:?}");
                    assert!(!placed.is_empty() && placed.iter().all(seen), "{why}");
                    assert!(placed[0].same_as.is_none(), "{why}");
                }
            }
        }
    }

    #[test]
    fn with_its_lid_closed_a_laptop_is_like_a_computer_without_a_panel() {
        use Projection::*;
        let all = [laptop(), wide(), office()];
        let mut wish = projected(&all, Extend);
        assert_eq!(wish.projection(&all, true), Some(Extend));
        // The first one that somebody can look at is meant, and not the panel.
        assert!(wish.project(&all, true, OnlyFirst));
        assert_eq!(shown(&wish.resolve(&all, true, false)), [&*wide().name]);
        assert_eq!(wish.projection(&all, true), Some(OnlyFirst));
        assert!(wish.project(&all, true, Duplicate));
        let placed = wish.resolve(&all, true, false);
        assert_eq!(placed.len(), 2);
        assert_eq!(placed[1].same_as.as_ref(), Some(&wide().name));
        // With the lid open, what was chosen for that counts.
        assert_eq!(wish.projection(&all, false), Some(Extend));
        assert_eq!(shown(&wish.resolve(&all, false, false)).len(), 3);
        // Moving a display with the lid closed doesn't turn the panel off.
        assert!(wish.project(&all, true, Extend));
        wish.set(&all, true, vec![wanted(&wide(), 0, 0)]);
        assert_eq!(shown(&wish.resolve(&all, true, false)), [&*wide().name]);
        wish.together.clear();
        assert!(shown(&wish.resolve(&all, false, false)).contains(&&*laptop().name));

        // With a single one beside it, there is nothing to choose, and that one is on.
        let mut wish = projected(&all[..2], OnlyFirst);
        assert_eq!(wish.projection(&all[..2], true), None);
        assert!(!wish.project(&all[..2], true, Extend));
        assert_eq!(
            shown(&wish.resolve(&all[..2], true, false)),
            [&*wide().name]
        );
    }
}
