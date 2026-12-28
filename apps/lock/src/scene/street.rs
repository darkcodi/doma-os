//! The street at night. Everybody is at home except you: your three houses, those of the logo, are dark.

use super::Moment;
use super::pen::*;

const GROUND: f64 = 626.0;

#[derive(Clone, Copy)]
enum Top {
    /// The gable to the street, as in the logo.
    Gable(f64),
    Steps(f64),
    /// Rounded shoulders.
    Bell(f64),
    /// The roof along the street, this high, with so many windows in it.
    Eaves(f64, usize),
}

#[derive(Clone, Copy)]
struct House {
    w: f64,
    wall: f64,
    top: Top,
    color: Ink,
    floors: usize,
    across: usize,
    /// A shop on the ground floor.
    shop: bool,
}

const fn house(
    w: f64,
    wall: f64,
    top: Top,
    color: u32,
    floors: usize,
    across: usize,
    shop: bool,
) -> House {
    House {
        w,
        wall,
        top,
        color: ink(color),
        floors,
        across,
        shop,
    }
}

const CREAM: u32 = 0xd9cdb4;
const OCHRE: u32 = 0xcfa767;
const ROSE: u32 = 0xc48f86;
const SAGE: u32 = 0x93a78c;
const SLATE: u32 = 0x7f95b0;
const CLAY: u32 = 0xb4735c;

const LEFT: [House; 5] = [
    house(66.0, 96.0, Top::Bell(34.0), CREAM, 2, 3, true),
    house(78.0, 82.0, Top::Eaves(34.0, 2), CLAY, 2, 4, false),
    house(56.0, 118.0, Top::Steps(36.0), SAGE, 3, 2, false),
    house(70.0, 100.0, Top::Eaves(30.0, 1), OCHRE, 2, 3, true),
    house(60.0, 108.0, Top::Gable(34.0), SLATE, 3, 3, false),
];
const MIDDLE: [House; 5] = [
    house(64.0, 74.0, Top::Eaves(28.0, 2), ROSE, 2, 3, false),
    house(54.0, 88.0, Top::Gable(30.0), CREAM, 2, 2, true),
    house(82.0, 70.0, Top::Eaves(30.0, 3), SAGE, 2, 4, false),
    house(56.0, 84.0, Top::Bell(30.0), OCHRE, 2, 3, false),
    house(68.0, 76.0, Top::Eaves(28.0, 2), SLATE, 2, 3, true),
];
const RIGHT: [House; 5] = [
    house(62.0, 112.0, Top::Steps(34.0), CLAY, 3, 3, false),
    house(74.0, 90.0, Top::Eaves(32.0, 2), CREAM, 2, 3, true),
    house(58.0, 120.0, Top::Bell(34.0), SLATE, 3, 2, false),
    house(80.0, 84.0, Top::Eaves(32.0, 3), ROSE, 2, 4, false),
    house(60.0, 104.0, Top::Gable(32.0), SAGE, 2, 3, false),
];

struct Street<'a> {
    s: Svg,
    now: &'a Moment,
    /// Windows, counted from the left.
    windows: u64,
    /// Drawn last: the light around windows and lamps.
    lights: Vec<(f64, f64, f64, f64)>,
    wet: Vec<(f64, f64, f64)>,
}

/// How far your houses are from the middle, and how wide they are.
const YOURS: (f64, f64) = (-412.0, 188.0);

pub(super) fn draw(w: f64, pixel: f64, now: &Moment) -> Svg {
    let mut s = Svg::new(w, pixel);
    night_sky(&mut s, 640.0);
    let t = (now.hour / 12.0 + 0.5).fract();
    let (x, y) = moon_path(w, t);
    stars(
        &mut s,
        11,
        (w / 7.5) as usize,
        520.0,
        t * 260.0,
        (x, y, 40.0),
        f64::from(now.aside) * pixel,
    );
    moon(&mut s, x, y, 19.0);
    far(&mut s, w);
    let mut street = Street {
        s,
        now,
        windows: 0,
        lights: vec![],
        wet: vec![],
    };
    street.all(w, middle(w, pixel, now), f64::from(now.aside) * pixel);
    street.s
}

/// The hills behind the town, and its towers.
fn far(s: &mut Svg, w: f64) {
    let hill = |s: &mut Svg, base: f64, high: f64, long: f64, shift: f64, color: u32| {
        let mut points = vec![(0.0, 640.0)];
        let mut x = 0.0;
        while x <= w + 8.0 {
            let a = (x + shift) / long;
            points.push((
                x,
                base - high
                    * (0.55 * a.sin() + 0.3 * (a * 2.3 + 1.0).sin() + 0.15 * (a * 5.1).sin()),
            ));
            x += 8.0;
        }
        points.push((w, 640.0));
        s.poly(&points, &ink(color).css(), 1.0);
    };
    hill(s, 470.0, 34.0, 190.0, 40.0, 0x213f74);
    hill(s, 512.0, 22.0, 130.0, 300.0, 0x162d5a);
    let mut dice = Dice(5);
    for _ in 0..(w / 28.0) as usize {
        let (x, y) = (dice.roll() * w, dice.within(505.0, 560.0));
        s.rect(x, y, 1.6, 1.8, &LAMP.css(), dice.within(0.25, 0.7));
    }
}

fn middle(w: f64, pixel: f64, now: &Moment) -> f64 {
    now.middle(w, pixel, YOURS.0 + YOURS.1 / 2.0)
}

/// Your houses, what falls out of their windows, and how it lies on the water.
pub(super) fn yours(w: f64, pixel: f64, now: &Moment) -> (f64, f64, f64, f64) {
    let x = middle(w, pixel, now) + YOURS.0;
    let top = GROUND - 160.0;
    (x - 30.0, top, YOURS.1 + 60.0, 720.0 - top)
}

impl Street<'_> {
    /// `aside` is how far `middle` is from where it stands at midnight.
    fn all(&mut self, w: f64, middle: f64, aside: f64) {
        // The three houses, and from there outward.
        let your = middle + YOURS.0;
        let mut x = your - 34.0;
        for n in 0.. {
            if x < -20.0 {
                break;
            }
            // One that only comes into view because everything has moved aside doesn't take the numbers of the others.
            let counted = (x - aside < -20.0).then_some(self.windows);
            if counted.is_some() {
                self.windows = 5000 + 100 * n as u64;
            }
            let house = LEFT[n % LEFT.len()];
            x -= house.w;
            self.house(x, house);
            self.windows = counted.unwrap_or(self.windows);
        }
        self.tree(your - 17.0, 62.0);
        self.yours(your);
        let mut x = your + YOURS.1 + 38.0;
        self.tree(x - 19.0, 54.0);
        for house in MIDDLE {
            self.house(x, house);
            x += house.w;
        }
        self.tree(x + 17.0, 58.0);
        x += 36.0;
        self.hall(x);
        x += 176.0 + 34.0;
        self.tree(x - 17.0, 56.0);
        for n in 0.. {
            if x > w + 20.0 {
                break;
            }
            let house = RIGHT[n % RIGHT.len()];
            self.house(x, house);
            x += house.w;
        }
        self.ground(w, aside);
        // None of them stands in front of your houses.
        for x in [
            -640.0, -429.0, -207.0, -12.0, 122.0, 334.0, 470.0, 640.0, 800.0, -800.0, 960.0, -960.0,
        ] {
            self.lamp(middle + x, (middle + x - aside).abs() as u64 * 10);
        }
        for (x, y, r, a) in std::mem::take(&mut self.lights) {
            glow(&mut self.s, x, y, r, ink(0xffc75a), a);
        }
    }

    /// Whether somebody is behind the next window.
    fn is_lit(&mut self) -> bool {
        self.windows += 1;
        self.now.is_lit(self.windows, 7919)
    }

    fn window(&mut self, x: f64, y: f64, w: f64, h: f64, lit: bool, wall: Ink) {
        let s = &mut self.s;
        let frame = wall.lit(1.35).css();
        s.rect(x - 1.1, y - 1.1, w + 2.2, h + 2.2, &frame, 0.75);
        s.rect(
            x - 2.2,
            y + h + 0.9,
            w + 4.4,
            1.5,
            &wall.lit(1.5).css(),
            0.9,
        );
        if lit {
            let pane = s.fade(
                (0.0, 1.0),
                &[
                    (0.0, ink(0xffeeb0), 1.0),
                    (0.55, LAMP, 1.0),
                    (1.0, ink(0xf0b84a), 1.0),
                ],
            );
            s.rect(x, y, w, h, &pane, 1.0);
            let bars = ink(0x8a6426).css();
            s.rect(x + w / 2.0 - 0.45, y, 0.9, h, &bars, 0.9);
            s.rect(x, y + h * 0.36, w, 0.9, &bars, 0.9);
            self.lights.push((x + w / 2.0, y + h / 2.0, 20.0, 0.30));
            self.wet.push((x + w / 2.0, w * 0.9, y));
        } else {
            let pane = s.fade(
                (1.0, 1.0),
                &[
                    (0.0, ink(0x2c4170), 1.0),
                    (0.5, ink(0x17243f), 1.0),
                    (1.0, ink(0x101a30), 1.0),
                ],
            );
            s.rect(x, y, w, h, &pane, 1.0);
            let bars = wall.lit(1.05).css();
            s.rect(x + w / 2.0 - 0.45, y, 0.9, h, &bars, 0.8);
            s.rect(x, y + h * 0.36, w, 0.9, &bars, 0.8);
        }
    }

    /// The outline of a front, from the lower left corner on.
    fn front(x: f64, w: f64, wall: f64, top: Top) -> Vec<P> {
        let (left, right, eave) = (x, x + w, GROUND - wall);
        let mut points = vec![(left, GROUND), (left, eave)];
        match top {
            Top::Gable(high) => points.push((x + w / 2.0, eave - high)),
            Top::Steps(high) => {
                let (steps, half) = (4, w / 2.0 - 6.0);
                let (sx, sy) = (half / steps as f64, high / (steps + 1) as f64);
                let mut side = vec![];
                for n in 0..steps {
                    side.push((n as f64 * sx, (n + 1) as f64 * sy));
                    side.push(((n + 1) as f64 * sx, (n + 1) as f64 * sy));
                }
                side.push((half, high));
                points.extend(side.iter().map(|(a, b)| (left + a, eave - b)));
                points.extend(side.iter().rev().map(|(a, b)| (right - a, eave - b)));
            }
            Top::Bell(high) => {
                let curve = |t: f64| {
                    // From the eave in, up a hollow, over a shoulder to a flat top.
                    let across =
                        0.07 + 0.30 * t.powf(0.55) + 0.05 * (t * std::f64::consts::PI).sin();
                    (across * w, high * (0.06 + 0.86 * t.powf(1.5)))
                };
                let side: Vec<P> = (0..=16).map(|n| curve(n as f64 / 16.0)).collect();
                points.extend(side.iter().map(|(a, b)| (left + a, eave - b)));
                points.push((x + w / 2.0, eave - high * 1.08));
                points.extend(side.iter().rev().map(|(a, b)| (right - a, eave - b)));
            }
            Top::Eaves(..) => {}
        }
        points.extend([(right, eave), (right, GROUND)]);
        points
    }

    fn wall(&mut self, points: &[P], color: Ink, high: f64) {
        let fill = self.s.fade_at(
            (0.0, GROUND - high),
            (0.0, GROUND),
            &[
                (0.0, color.lit(1.18), 1.0),
                (0.6, color, 1.0),
                (1.0, color.lit(0.82), 1.0),
            ],
        );
        self.s.poly(points, &fill, 1.0);
    }

    fn roof(&mut self, x: f64, w: f64, eave: f64, high: f64, dormers: usize) {
        let color = night(ink(0x8e4a3c));
        let fill = self.s.fade_at(
            (0.0, eave - high),
            (0.0, eave),
            &[(0.0, color.lit(1.35), 1.0), (1.0, color.lit(0.85), 1.0)],
        );
        let slant = high * 0.28;
        self.s.poly(
            &[
                (x - 2.5, eave),
                (x + slant, eave - high),
                (x + w - slant, eave - high),
                (x + w + 2.5, eave),
            ],
            &fill,
            1.0,
        );
        for n in 1..5 {
            let y = eave - high * n as f64 / 5.0;
            let a = slant * n as f64 / 5.0;
            self.s
                .rect(x + a, y, w - 2.0 * a, 0.7, &color.lit(0.55).css(), 0.5);
        }
        // The moon is on the ridge.
        self.s.rect(
            x + slant,
            eave - high - 0.5,
            w - 2.0 * slant,
            1.2,
            &ink(0x9db6df).css(),
            0.75,
        );
        for n in 0..dormers {
            let cx = x + w * (n as f64 + 0.5) / dormers as f64;
            let (dw, dh) = (11.0, 12.0);
            let y = eave - 7.0 - dh;
            let front = color.lit(1.5).to(night(ink(CREAM)), 0.55);
            self.s.poly(
                &[
                    (cx - dw / 2.0, y + dh),
                    (cx - dw / 2.0, y),
                    (cx, y - 5.5),
                    (cx + dw / 2.0, y),
                    (cx + dw / 2.0, y + dh),
                ],
                &front.css(),
                1.0,
            );
            self.s.line(
                &[
                    (cx - dw / 2.0 - 1.5, y + 1.0),
                    (cx, y - 6.0),
                    (cx + dw / 2.0 + 1.5, y + 1.0),
                ],
                1.5,
                &color.lit(0.7).css(),
                1.0,
            );
            let lit = self.is_lit();
            self.window(cx - 2.8, y + 1.6, 5.6, 7.6, lit, front);
        }
        self.s.rect(
            x - 2.5,
            eave - 0.6,
            w + 5.0,
            2.4,
            &color.lit(0.6).css(),
            1.0,
        );
    }

    fn chimney(&mut self, x: f64, y: f64) {
        let color = night(ink(0x9a5b4a));
        self.s.rect(x, y, 7.0, 20.0, &color.css(), 1.0);
        self.s
            .rect(x - 1.0, y - 2.2, 9.0, 2.6, &color.lit(1.4).css(), 1.0);
        self.s.rect(x, y, 1.0, 20.0, &ink(0x9db6df).css(), 0.5);
    }

    fn house(&mut self, x: f64, it: House) {
        let color = night(it.color);
        let eave = GROUND - it.wall;
        if let Top::Eaves(high, dormers) = it.top {
            self.chimney(x + it.w * 0.72, eave - high - 8.0);
            self.roof(x, it.w, eave, high, dormers);
        }
        let front = Self::front(x, it.w, it.wall, it.top);
        self.wall(&front, color, it.wall + 34.0);
        let edge = color.lit(1.75).css();
        if !matches!(it.top, Top::Eaves(..)) {
            // Stone along the gable, and the moon on its left side.
            let gable = &front[1..front.len() - 1];
            self.s.line(gable, 1.6, &color.lit(0.62).css(), 1.0);
            let half = gable.len() / 2 + 1;
            let lit: Vec<P> = gable[..half]
                .iter()
                .map(|(a, b)| (a + 0.6, b - 0.9))
                .collect();
            self.s.line(&lit, 0.9, &ink(0xa9c4ee).css(), 0.8);
            let (cx, r) = (x + it.w / 2.0, 3.6);
            let cy = eave - 6.0;
            self.s.dot(cx, cy, r + 1.0, &color.lit(1.35).css(), 0.8);
            self.s.dot(cx, cy, r, &ink(0x17243f).css(), 1.0);
        }
        self.s
            .rect(x + 0.4, eave + 1.0, 0.9, it.wall - 1.0, &edge, 0.55);
        self.s.rect(
            x + it.w - 1.0,
            eave,
            1.0,
            it.wall,
            &color.lit(0.55).css(),
            0.8,
        );
        // Floors.
        let low = 30.0;
        let upper = (it.wall - low - 4.0) / it.floors as f64;
        self.s
            .rect(x, GROUND - low, it.w, 1.4, &color.lit(1.35).css(), 0.7);
        let (ww, wh) = (8.4, (upper * 0.56).min(14.0));
        for floor in 0..it.floors {
            let y = eave + 5.0 + upper * floor as f64 + (upper - wh) * 0.42;
            for n in 0..it.across {
                let cx = x + it.w * (n as f64 + 0.5) / it.across as f64;
                let lit = self.is_lit();
                self.window(cx - ww / 2.0, y, ww, wh, lit, color);
            }
        }
        // The ground floor: a door, and a shop or windows.
        let door = x + it.w * 0.16;
        self.door(door, 11.0, 21.0, color);
        if it.shop {
            let (sx, sw) = (x + it.w * 0.42, it.w * 0.48);
            let open = self.now.awake > 0.5;
            let pane = if open {
                ink(0xe8b75c).css()
            } else {
                ink(0x1b2947).css()
            };
            self.s.rect(
                sx - 1.4,
                GROUND - 21.4,
                sw + 2.8,
                18.0,
                &color.lit(0.5).css(),
                1.0,
            );
            self.s.rect(
                sx,
                GROUND - 20.0,
                sw,
                15.0,
                &pane,
                if open { 0.85 } else { 1.0 },
            );
            for n in 1..3 {
                self.s.rect(
                    sx + sw * n as f64 / 3.0 - 0.5,
                    GROUND - 20.0,
                    1.0,
                    15.0,
                    &color.lit(0.5).css(),
                    1.0,
                );
            }
            let stripes = 6;
            for n in 0..stripes {
                let a = sx - 3.0 + (sw + 6.0) * n as f64 / stripes as f64;
                let b = (sw + 6.0) / stripes as f64;
                let c = if n % 2 == 0 {
                    night(ink(0xf2ead8)).lit(1.2)
                } else {
                    night(ink(0xb8402a)).lit(1.2)
                };
                self.s.poly(
                    &[
                        (a + 0.6, GROUND - 26.0),
                        (a + b, GROUND - 26.0),
                        (a + b, GROUND - 20.0),
                        (a, GROUND - 20.0),
                    ],
                    &c.css(),
                    1.0,
                );
            }
            if open {
                self.lights.push((sx + sw / 2.0, GROUND - 12.0, 34.0, 0.25));
                self.wet.push((sx + sw / 2.0, sw * 0.9, GROUND - 20.0));
            }
        } else {
            for n in 0..2 {
                let cx = x + it.w * (0.55 + 0.27 * n as f64);
                let lit = self.is_lit();
                self.window(cx - 4.2, GROUND - 22.0, 8.4, 12.0, lit, color);
            }
        }
        self.s
            .rect(x, GROUND - 3.0, it.w, 3.0, &color.lit(0.55).css(), 1.0);
    }

    fn door(&mut self, x: f64, w: f64, h: f64, wall: Ink) {
        let d = |x: f64, w: f64, h: f64| {
            let r = w / 2.0;
            format!(
                "M{:.2} {GROUND}V{:.2}a{r} {r} 0 0 1 {w} 0V{GROUND}z",
                x,
                GROUND - h + r
            )
        };
        self.s
            .path(&d(x - 1.3, w + 2.6, h + 1.3), &wall.lit(1.35).css(), 0.8);
        self.s.path(&d(x, w, h), &ink(0x151a2c).css(), 1.0);
        self.s.rect(
            x + w / 2.0 - 0.3,
            GROUND - h + 3.0,
            0.6,
            h - 3.0,
            &ink(0x33415f).css(),
            1.0,
        );
    }

    /// The houses of the logo. With each letter of the password, a light goes on, as it does when the disk is unlocked.
    fn yours(&mut self, x: f64) {
        let home = self.now.lit;
        let all = [
            (0.0, 61.0, 80.0, 36.0, 0x2862a8, 0xa9cdec, 1),
            (61.0, 66.0, 116.0, 39.0, 0xa27e1e, 0xffeeb0, 2),
            (127.0, 61.0, 86.0, 36.0, 0x95362c, 0xf5b3a2, 1),
        ];
        let mut number = 0;
        for (at, w, wall, gable, color, edge, floors) in all {
            let x = x + at;
            let color = ink(color);
            let edge = ink(edge).to(DUSK, 0.18);
            let eave = GROUND - wall;
            let front = Self::front(x, w, wall, Top::Gable(gable));
            self.wall(&front, color, wall + gable);
            let line = ink(0x2b2620).to(DUSK, 0.6).css();
            self.s.line(&front[1..4], 2.6, &line, 1.0);
            self.s.line(
                &[
                    (x + 1.8, GROUND - 3.0),
                    (x + 1.8, eave + 1.2),
                    (x + w / 2.0, eave - gable + 3.4),
                ],
                1.4,
                &edge.css(),
                0.9,
            );
            self.s.rect(
                x + w - 1.2,
                eave + 1.0,
                1.2,
                wall - 1.0,
                &color.lit(0.5).css(),
                1.0,
            );
            self.s
                .rect(x, GROUND - 3.0, w, 3.0, &color.lit(0.55).css(), 1.0);
            for floor in 0..floors {
                let y = eave + 13.0 + 35.0 * floor as f64;
                for side in 0..2 {
                    let lit = number < home;
                    number += 1;
                    self.window(
                        x + w * (0.22 + 0.36 * side as f64),
                        y,
                        13.0,
                        18.0,
                        lit,
                        color,
                    );
                }
            }
            let door = x + w * 0.5 - 8.0;
            self.s.rect(
                door - 1.4,
                GROUND - 27.4,
                18.8,
                27.4,
                &color.lit(1.4).css(),
                0.8,
            );
            self.s
                .rect(door, GROUND - 26.0, 16.0, 26.0, &ink(0x151a2c).css(), 1.0);
            self.s
                .dot(door + 12.6, GROUND - 12.0, 0.9, &ink(0xd8b56a).css(), 0.9);
        }
        if self.now.back {
            // The light over the door of the one in the middle.
            let (lx, ly) = (x + 94.0, GROUND - 33.0);
            self.s.dot(lx, ly, 2.4, &ink(0xfff0b8).css(), 1.0);
            self.lights.push((lx, ly + 6.0, 60.0, 0.55));
            self.wet.push((lx, 22.0, ly));
        }
    }

    fn hall(&mut self, x: f64) {
        let w = 176.0;
        let color = night(ink(0xdccfae)).lit(1.05);
        let wall = 104.0;
        let eave = GROUND - wall;
        self.roof(x, w, eave, 38.0, 0);
        self.wall(&Self::front(x, w, wall, Top::Eaves(0.0, 0)), color, wall);
        self.s.rect(
            x - 2.0,
            eave - 1.0,
            w + 4.0,
            3.4,
            &color.lit(1.3).css(),
            1.0,
        );
        for floor in 0..2 {
            let y = eave + 11.0 + 28.0 * floor as f64;
            for n in 0..8 {
                if n == 3 || n == 4 {
                    continue;
                }
                let cx = x + w * (n as f64 + 0.5) / 8.0;
                let lit = floor == 0 && n > 4 && self.now.awake > 0.2;
                self.window(cx - 4.6, y, 9.2, 16.0, lit, color);
            }
        }
        self.s
            .rect(x, GROUND - 40.0, w, 1.8, &color.lit(1.35).css(), 0.9);
        // Arches.
        for n in 0..7 {
            let cx = x + w * (n as f64 + 0.5) / 7.0;
            let r = 8.4;
            let d = |r: f64, up: f64| {
                format!(
                    "M{:.2} {GROUND}V{:.2}a{r} {r} 0 0 1 {} 0V{GROUND}z",
                    cx - r,
                    GROUND - up,
                    2.0 * r
                )
            };
            self.s.path(&d(r + 1.5, 20.0), &color.lit(1.32).css(), 0.9);
            let warm = self.s.fade_at(
                (0.0, GROUND - 30.0),
                (0.0, GROUND),
                &[(0.0, ink(0xb98238), 1.0), (1.0, ink(0x4a3a30), 1.0)],
            );
            self.s.path(&d(r, 20.0), &warm, 1.0);
        }
        self.lights.push((x + w / 2.0, GROUND - 16.0, 88.0, 0.22));
        self.wet.push((x + w * 0.3, 40.0, GROUND));
        self.wet.push((x + w * 0.7, 40.0, GROUND));
        // The tower.
        let (tw, tx) = (54.0, x + w / 2.0 - 27.0);
        let top = GROUND - 252.0;
        let stone = color.lit(1.08);
        let fill = self.s.fade(
            (1.0, 0.0),
            &[
                (0.0, stone.lit(1.25), 1.0),
                (0.35, stone, 1.0),
                (1.0, stone.lit(0.68), 1.0),
            ],
        );
        self.s.rect(tx, top, tw, 252.0 - 40.0, &fill, 1.0);
        for y in [top + 66.0, top + 118.0, top + 168.0] {
            self.s
                .rect(tx - 2.0, y, tw + 4.0, 2.2, &color.lit(1.4).css(), 0.9);
        }
        for (y, n) in [(top + 80.0, 2), (top + 130.0, 2), (top + 182.0, 1)] {
            for k in 0..n {
                let cx = tx + tw * (k as f64 + 0.5) / n as f64;
                let lit = y > top + 180.0;
                self.window(cx - 3.8, y, 7.6, 22.0, lit, stone);
            }
        }
        // Its roof: a skirt, an open lantern and a spire, in green copper.
        let copper = night(ink(0x6fb39a));
        let green = |s: &mut Svg| {
            s.fade(
                (1.0, 0.0),
                &[
                    (0.0, copper.lit(1.6), 1.0),
                    (0.4, copper, 1.0),
                    (1.0, copper.lit(0.6), 1.0),
                ],
            )
        };
        let c = tx + tw / 2.0;
        let g = green(&mut self.s);
        self.s.rect(
            tx - 4.0,
            top - 4.0,
            tw + 8.0,
            5.0,
            &color.lit(1.4).css(),
            1.0,
        );
        self.s.path(
            &format!(
                "M{} {}C{} {} {} {} {} {}H{}C{} {} {} {} {} {}z",
                tx - 3.0,
                top - 4.0,
                tx + 8.0,
                top - 12.0,
                c - 13.0,
                top - 18.0,
                c - 12.0,
                top - 32.0,
                c + 12.0,
                c + 13.0,
                top - 18.0,
                tx + tw - 8.0,
                top - 12.0,
                tx + tw + 3.0,
                top - 4.0
            ),
            &g,
            1.0,
        );
        self.s
            .rect(c - 10.0, top - 48.0, 20.0, 17.0, &ink(0xc98f3c).css(), 0.9);
        for k in 0..4 {
            self.s.rect(
                c - 11.0 + k as f64 * 6.6,
                top - 49.0,
                2.2,
                18.0,
                &color.lit(1.2).css(),
                1.0,
            );
        }
        self.s
            .rect(c - 13.0, top - 51.0, 26.0, 3.0, &color.lit(1.4).css(), 1.0);
        let g = green(&mut self.s);
        self.s.path(
            &format!(
                "M{} {}C{} {} {} {} {c} {}C{} {} {} {} {} {}z",
                c - 12.0,
                top - 51.0,
                c - 11.0,
                top - 64.0,
                c - 2.0,
                top - 66.0,
                top - 104.0,
                c + 2.0,
                top - 66.0,
                c + 11.0,
                top - 64.0,
                c + 12.0,
                top - 51.0
            ),
            &g,
            1.0,
        );
        self.s.dot(c, top - 104.0, 2.2, &ink(0xd8b56a).css(), 1.0);
        self.s
            .rect(c - 0.5, top - 116.0, 1.0, 12.0, &ink(0xd8b56a).css(), 1.0);
        self.lights.push((c, top - 40.0, 34.0, 0.4));
        self.clock(c, top + 33.0, 23.0);
    }

    fn clock(&mut self, x: f64, y: f64, r: f64) {
        spot(&mut self.s, x, y, r * 2.7, ink(0xffc75a), 0.55);
        self.s.dot(x, y, r + 2.6, &ink(0x1a2440).css(), 1.0);
        self.s.dot(x, y, r + 1.4, &ink(0xb98f43).css(), 1.0);
        let face = self.s.radial(&[
            (0.0, ink(0xfff1c4), 1.0),
            (0.75, ink(0xf6dc94), 1.0),
            (1.0, ink(0xdcb463), 1.0),
        ]);
        self.s.dot(x, y, r, &face, 1.0);
        let dark = ink(0x1b2340).css();
        let at = |turn: f64, far: f64| {
            let a = turn * std::f64::consts::TAU;
            (x + a.sin() * far, y - a.cos() * far)
        };
        for n in 0..12 {
            let long = if n % 3 == 0 { 0.74 } else { 0.82 };
            let wide = if n % 3 == 0 { 1.9 } else { 1.1 };
            self.s.line(
                &[at(n as f64 / 12.0, r * long), at(n as f64 / 12.0, r * 0.91)],
                wide,
                &dark,
                1.0,
            );
        }
        let hour = self.now.hour;
        self.s.line(
            &[at(hour / 12.0 + 0.5, 3.0), at(hour / 12.0, r * 0.52)],
            2.7,
            &dark,
            1.0,
        );
        self.s.line(
            &[at(hour.fract() + 0.5, 4.0), at(hour.fract(), r * 0.80)],
            1.7,
            &dark,
            1.0,
        );
        self.s.dot(x, y, 2.1, &dark, 1.0);
    }

    fn tree(&mut self, x: f64, high: f64) {
        let color = ink(0x1d4450);
        let r = high * 0.36;
        let y = GROUND - high * 0.68;
        self.s
            .rect(x - 1.5, y, 3.0, GROUND - y, &ink(0x101829).css(), 1.0);
        self.s.dot(x, y, r, &color.lit(0.72).css(), 1.0);
        self.s
            .dot(x - r * 0.13, y - r * 0.13, r * 0.84, &color.css(), 1.0);
        self.s.dot(
            x - r * 0.30,
            y - r * 0.32,
            r * 0.48,
            &color.lit(1.22).css(),
            1.0,
        );
    }

    fn lamp(&mut self, x: f64, seed: u64) {
        let iron = ink(0x0d1428).css();
        let base = GROUND + 9.0;
        self.s.rect(x - 1.1, base - 62.0, 2.2, 62.0, &iron, 1.0);
        self.s.rect(x - 2.2, base - 14.0, 4.4, 14.0, &iron, 1.0);
        self.s.rect(x - 3.4, base - 2.0, 6.8, 2.6, &iron, 1.0);
        let y = base - 62.0;
        self.s.poly(
            &[
                (x - 3.0, y),
                (x - 5.0, y - 11.0),
                (x + 5.0, y - 11.0),
                (x + 3.0, y),
            ],
            &ink(0xffe9a8).css(),
            1.0,
        );
        self.s.poly(
            &[(x - 6.2, y - 11.0), (x, y - 17.0), (x + 6.2, y - 11.0)],
            &iron,
            1.0,
        );
        self.s.rect(x - 4.0, y - 0.4, 8.0, 1.6, &iron, 1.0);
        glow(&mut self.s, x, y - 5.0, 74.0, ink(0xffc75a), 0.55);
        let pool = self.s.radial(&[
            (0.0, ink(0xffcf70), 0.42),
            (0.5, ink(0xffcf70), 0.12),
            (1.0, ink(0xffcf70), 0.0),
        ]);
        self.s.oval(x, base + 1.0, 78.0, 9.0, &pool, 1.0);
        shimmer(
            &mut self.s,
            seed,
            x,
            9.0,
            GROUND + 20.0,
            716.0,
            4.4,
            ink(0xffd98a),
            0.75,
        );
    }

    fn ground(&mut self, w: f64, aside: f64) {
        let s = &mut self.s;
        s.rect(0.0, GROUND, w, 13.0, &ink(0x26365c).css(), 1.0);
        s.rect(0.0, GROUND, w, 1.0, &ink(0x12203f).css(), 1.0);
        s.rect(0.0, GROUND + 11.0, w, 2.2, &ink(0x4a618f).css(), 1.0);
        s.rect(0.0, GROUND + 13.2, w, 2.4, &ink(0x0a1229).css(), 1.0);
        s.band(
            GROUND + 14.0,
            720.0,
            &[
                (0.0, ink(0x1c2f5c)),
                (0.5, ink(0x11204a)),
                (1.0, ink(0x0a1432)),
            ],
        );
        // Stones.
        let mut dice = Dice(77);
        let mut y = GROUND + 20.0;
        let mut row = 0.0;
        while y < 720.0 {
            let long = 9.0 + row * 1.5;
            let mut x = -dice.roll() * long;
            while x < w {
                let light = dice.roll();
                if light > 0.45 {
                    s.round(
                        x,
                        y,
                        long * dice.within(0.6, 0.86),
                        1.0 + row * 0.16,
                        0.6,
                        &ink(0x4a6494).css(),
                        0.06 + 0.24 * (light - 0.45),
                    );
                }
                x += long;
            }
            y += 4.0 + row * 0.55;
            row += 1.0;
        }
        for (x, wide, y) in std::mem::take(&mut self.wet) {
            let down = (720.0 - GROUND) * (0.55 + 0.45 * ((GROUND - y) / 140.0).clamp(0.0, 1.0));
            // The same below the same window, whatever is lit beside it.
            let seed = 900 + (x - aside + 2000.0).round() as u64 * 7 + y.max(0.0) as u64;
            shimmer(
                &mut self.s,
                seed,
                x,
                wide,
                GROUND + 19.0,
                GROUND + down,
                4.6,
                ink(0xf5bd55),
                0.34,
            );
        }
    }
}
