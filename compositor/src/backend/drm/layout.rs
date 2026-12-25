//! Which displays are on, in which mode and where. Plain data, without the kernel, so that every case can be tested.
//!
//! What a person wants is a [`Wish`]. It names displays by maker, model and serial number, also ones that are at the office at
//! the moment. [`Wish::resolve`] turns it into a layout for what is plugged in right now. Two promises hold for every wish:
//! a display that nobody has mentioned is on, and as long as anything is plugged in, something is on.

use std::collections::BTreeMap;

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
}

/// What a person wants, for displays that are here and for others.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Wish {
    /// `None` is off.
    known: BTreeMap<String, Option<Display>>,
}

impl Wish {
    /// Exactly these are on, of all that are plugged in now. Others that were known keep their places for later.
    pub fn set(&mut self, plugged: &[Plugged], on: Vec<Display>) {
        for display in plugged {
            self.known.insert(display.name.clone(), None);
        }
        for display in on {
            self.known.insert(display.name.clone(), Some(display));
        }
    }

    /// Forgets everything and starts with this.
    pub fn replace(&mut self, on: Vec<Display>, off: Vec<String>) {
        self.known = off.into_iter().map(|name| (name, None)).collect();
        self.set(&[], on);
    }

    /// Goes back to these, of all that are plugged in now. One that wasn't there then is new again.
    pub fn restore(&mut self, plugged: &[Plugged], on: Vec<Display>, off: Vec<String>) {
        for display in plugged {
            self.known.remove(&display.name);
        }
        self.known.extend(off.into_iter().map(|name| (name, None)));
        self.set(&[], on);
    }

    /// The layout for what is plugged in. `lid_closed` turns the panel of the laptop off if there is another display.
    /// `dark` allows that nothing is on, which only a layout on trial may do.
    pub fn resolve(&self, plugged: &[Plugged], lid_closed: bool, dark: bool) -> Vec<Placed> {
        let usable: Vec<&Plugged> = plugged
            .iter()
            .filter(|display| !display.modes.is_empty())
            .collect();
        let wants = |display: &Plugged| !matches!(self.known.get(&display.name), Some(None));
        let mut on: Vec<&Plugged> = usable
            .iter()
            .copied()
            .filter(|display| wants(display))
            .collect();
        if lid_closed && on.iter().any(|display| !display.built_in) {
            on.retain(|display| !display.built_in);
        }
        if on.is_empty() && !dark {
            // Off is no answer when it is the only one left. An owner who unplugs the other display wants to go on here.
            on = usable;
        }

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
        placed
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

    fn names(placed: &[Placed]) -> Vec<&str> {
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
            vec![wanted(&laptop(), 0, 1440), wanted(&office(), 0, 0)],
        );
        let alone = wish.resolve(&[laptop()], false, false);
        assert_eq!(names(&alone), ["eDP-1"]);
        let back = wish.resolve(&[laptop(), office()], false, false);
        assert_eq!((back[0].display.x, back[0].display.y), (0, 1440));
        assert_eq!((back[1].display.x, back[1].display.y), (0, 0));
    }

    #[test]
    fn what_was_turned_off_stays_off_and_what_is_new_is_on() {
        let mut wish = Wish::default();
        wish.set(&[laptop(), office()], vec![wanted(&office(), 0, 0)]);
        let placed = wish.resolve(&[laptop(), office()], false, false);
        assert_eq!(names(&placed), ["Example Office 27 2"]);
        let placed = wish.resolve(&[laptop(), office(), wide()], false, false);
        assert_eq!(names(&placed), ["Example Office 27 2", "Example Wide 40 1"]);
        assert_eq!(placed[1].display.x, 2560);
    }

    #[test]
    fn something_is_on_as_long_as_anything_is_plugged_in() {
        let mut wish = Wish::default();
        // Only the display at the office is on, and then it is unplugged.
        wish.set(&[laptop(), office()], vec![wanted(&office(), 0, 0)]);
        assert_eq!(names(&wish.resolve(&[laptop()], false, false)), ["eDP-1"]);
        // Nothing is on. Only a trial may do that.
        wish.set(&[laptop()], vec![]);
        assert_eq!(names(&wish.resolve(&[laptop()], false, false)), ["eDP-1"]);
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
            names(&wish.resolve(&both, true, false)),
            ["Example Office 27 2"]
        );
        assert_eq!(names(&wish.resolve(&both, false, false)).len(), 2);
        // Without another one, whatever the lid does, the session has a display.
        assert_eq!(names(&wish.resolve(&[laptop()], true, false)), ["eDP-1"]);
    }

    #[test]
    fn after_a_trial_everything_is_as_before() {
        let mut wish = Wish::default();
        let both = [laptop(), office()];
        wish.set(&both, vec![wanted(&office(), 0, 0)]);
        let before = wish.clone();
        wish.set(&both, vec![]);
        wish.restore(&both, vec![wanted(&office(), 0, 0)], vec!["eDP-1".into()]);
        assert_eq!(wish, before);
        // A display that was plugged in during the trial is on afterwards.
        wish.set(&[laptop(), office(), wide()], vec![]);
        wish.restore(
            &[laptop(), office(), wide()],
            vec![wanted(&office(), 0, 0)],
            vec!["eDP-1".into()],
        );
        let placed = wish.resolve(&[laptop(), office(), wide()], false, false);
        assert_eq!(names(&placed), ["Example Office 27 2", "Example Wide 40 1"]);
    }

    #[test]
    fn a_layout_from_the_profile_replaces_all_others() {
        let mut wish = Wish::default();
        wish.set(&[laptop()], vec![]);
        wish.replace(vec![wanted(&office(), 7, 8)], vec!["Gone".into()]);
        let placed = wish.resolve(&[laptop(), office()], false, false);
        // The laptop wasn't mentioned, so it is on, beside the other one.
        assert_eq!(names(&placed), ["Example Office 27 2", "eDP-1"]);
        assert_eq!((placed[1].display.x, placed[1].display.y), (2567, 8));
    }

    #[test]
    fn a_mode_that_is_gone_becomes_the_usual_one() {
        let mut wish = Wish::default();
        let mut old = wanted(&office(), 0, 0);
        (old.width, old.height) = (3000, 2000);
        assert!(check(&office(), &old).unwrap_err().contains("3000 × 2000"));
        wish.set(&[office()], vec![old]);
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
}
