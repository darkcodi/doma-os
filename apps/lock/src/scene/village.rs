//! The village from above, in the light of the real hour. It is drawn from the same corner as the logo, two to the right for
//! each one down, so that the three houses are exactly those of the logo.

#![expect(
    clippy::too_many_arguments,
    reason = "a shape has a place, a size and a color"
)]

use super::Moment;
use super::pen::*;

/// Units of the picture for one unit of the logo, for the village and for your houses.
const K: f64 = 4.1;
const TILE: f64 = 4.0;

struct Light {
    ambient: Ink,
    sun: Ink,
    /// Where the light comes from, along the ground, and how long the shadow of a thing is that is one high.
    from: P,
    long: f64,
    shadow: f64,
    /// From 0 at day to 1.
    night: f64,
}

/// Hours, the light of the sky, the light of the sun, and how dark it is.
const DAY: [(f64, u32, u32, f64); 11] = [
    (0.0, 0x26365f, 0x1a2a4c, 1.0),
    (5.4, 0x2a3b66, 0x1c2c50, 1.0),
    (6.4, 0x6a76a0, 0x6c4438, 0.55),
    (7.4, 0x949cb8, 0xa87648, 0.0),
    (10.0, 0xa3acba, 0x6e6250, 0.0),
    (13.0, 0xabb3bd, 0x6a6354, 0.0),
    (16.0, 0xa3a9b8, 0x846a48, 0.0),
    (18.4, 0x9088a8, 0xbc7040, 0.0),
    (19.4, 0x6e72a6, 0x7a4648, 0.40),
    (20.6, 0x33467c, 0x22305a, 0.95),
    (24.0, 0x26365f, 0x1a2a4c, 1.0),
];

fn light(hour: f64) -> Light {
    let n = DAY
        .iter()
        .rposition(|key| key.0 <= hour)
        .unwrap()
        .min(DAY.len() - 2);
    let (a, b) = (DAY[n], DAY[n + 1]);
    let t = (hour - a.0) / (b.0 - a.0);
    let night = a.3 + (b.3 - a.3) * t;
    // In the morning from the lower right, at noon from the lower left, in the evening from the upper left. The moon goes the
    // same way.
    let day = (6.0..19.6).contains(&hour);
    let turn = if day {
        (hour - 6.0) / 13.6
    } else {
        (hour - 19.6).rem_euclid(24.0) / 10.4
    };
    let angle = std::f64::consts::PI * (0.06 + 0.88 * turn);
    let high = (std::f64::consts::PI * turn).sin();
    Light {
        ambient: ink(a.1).to(ink(b.1), t),
        sun: ink(a.2).to(ink(b.2), t),
        from: (angle.cos(), -angle.sin()),
        long: (1.0 / (0.22 + 0.95 * high)).min(3.4),
        shadow: if day {
            0.30 * (high * 4.0).min(1.0)
        } else {
            0.22 * (high * 4.0).min(1.0)
        },
        night,
    }
}

/// What time of a day in spring has the same light as this one here today. The colors above are those of such a day: the sun is up from
/// six to twenty to eight.
fn as_in_spring(hour: f64, (rise, set): (f64, f64)) -> f64 {
    const DAY: (f64, f64) = (6.0, 19.6);
    let since = (hour - rise).rem_euclid(24.0);
    let long = set - rise;
    if since < long {
        DAY.0 + since / long * (DAY.1 - DAY.0)
    } else {
        (DAY.1 + (since - long) / (24.0 - long) * (24.0 - DAY.1 + DAY.0)).rem_euclid(24.0)
    }
}

/// A night with a moon: the ground is blue rather than grey.
fn dark(color: Ink) -> Ink {
    color.to(ink(0x12305f), 0.66)
}

impl Light {
    /// The same for your houses, whose colors have to stay blue, yellow and red at night.
    fn on_yours(&self, day: Ink, night: Ink, side: (f64, f64, f64)) -> Ink {
        let sun = Light {
            night: 0.0,
            ..*self
        };
        let shade = if side.1 < -0.5 {
            1.0
        } else if side.2 > 0.1 {
            0.84
        } else {
            0.66
        };
        sun.on(day, side).to(night.lit(shade), self.night)
    }

    /// What a color looks like on a side that looks this way: along u, v and up.
    fn on(&self, color: Ink, (u, v, up): (f64, f64, f64)) -> Ink {
        let sun = 1.0 / (1.0 + self.long * self.long).sqrt();
        let flat = self.long * sun;
        let hit = (u * self.from.0 * flat + v * self.from.1 * flat + up * sun).max(0.0);
        let day = color.times(Ink(
            self.ambient.0 + self.sun.0 * hit,
            self.ambient.1 + self.sun.1 * hit,
            self.ambient.2 + self.sun.2 * hit,
        ));
        day.to(dark(color).lit(0.72 + 0.62 * hit), self.night)
    }
    fn ground(&self, color: Ink) -> Ink {
        // The ground gets about the same all day, or the picture would be dark in the morning.
        let day = color.times(self.ambient.to(
            Ink(
                self.ambient.0 + self.sun.0,
                self.ambient.1 + self.sun.1,
                self.ambient.2 + self.sun.2,
            ),
            0.72,
        ));
        day.to(color.to(ink(0x10305f), 0.76).lit(0.86), self.night)
    }
}

struct Map<'a> {
    s: Svg,
    sun: Light,
    now: &'a Moment,
    o: P,
    winter: bool,
    /// How wide the land is, at least as wide as the picture.
    land: f64,
    /// Windows so far.
    count: u64,
}

const FRONT: (f64, f64, f64) = (0.0, -1.0, 0.0);
const SIDE: (f64, f64, f64) = (1.0, 0.0, 0.0);
const UP: (f64, f64, f64) = (0.0, 0.0, 1.0);

fn wave(x: f64, y: f64) -> f64 {
    ((x * 0.011 + 1.3).sin() * (y * 0.017 + 0.4).cos()
        + 0.5 * (x * 0.027 + y * 0.013).sin()
        + 0.25 * (x * 0.05 - y * 0.06).sin())
        / 1.75
}

enum Thing {
    Home(Home),
    Yours,
    Church,
    Round(f64),
    Fir(f64),
    Boat,
    Lamp,
}

#[derive(Clone, Copy)]
struct Home {
    w: f64,
    d: f64,
    h: f64,
    g: f64,
    wall: Ink,
    roof: Ink,
    /// The gable is at the front, as in the logo. Otherwise at the side.
    gable: bool,
}

pub(super) fn draw(w: f64, pixel: f64, now: &Moment) -> Svg {
    let mut map = Map {
        s: Svg::new(w, pixel),
        sun: light(as_in_spring(now.hour, now.sun)),
        now,
        o: (middle(w, pixel, now), 372.0),
        winter: now.winter,
        // In a narrow picture, the middle of the land isn't that of the picture.
        land: if w < super::WIDE_ENOUGH { w + 600.0 } else { w },
        count: 0,
    };
    map.all();
    map.s
}

fn middle(w: f64, pixel: f64, now: &Moment) -> f64 {
    now.middle(w, pixel, HOME.0 + 75.0 - 640.0)
}

/// Your houses, and the light around their windows.
pub(super) fn yours(w: f64, pixel: f64, now: &Moment) -> (f64, f64, f64, f64) {
    let x = middle(w, pixel, now) + HOME.0 - 640.0;
    (x - 20.0, HOME.1 - 120.0, 190.0, 200.0)
}

impl Map<'_> {
    fn p(&self, u: f64, v: f64, z: f64) -> P {
        (
            self.o.0 + (u + v) * 0.9 * K,
            self.o.1 + (u - v) * 0.45 * K - z * K,
        )
    }
    /// The other way: from the picture to the map, on the ground.
    fn back(&self, x: f64, y: f64) -> P {
        let (a, b) = ((x - 640.0) / (0.9 * K), (y - 372.0) / (0.45 * K));
        ((a + b) / 2.0, (a - b) / 2.0)
    }

    /// 0 is water, 1 the meadow, and more are hills. For a place in the picture without drift, where 640 is the middle.
    fn level(x: f64, y: f64) -> i32 {
        let bend = wave(x, y) * 70.0;
        let lake = ((x - 215.0) / 372.0).powi(2) + ((y - 622.0) / 166.0).powi(2) + bend / 300.0;
        let stream =
            (x - (330.0 + 26.0 * (y * 0.02).sin() + (470.0 - y) * 0.16)).abs() < 17.0 && y < 540.0;
        if lake < 1.0 {
            return 0;
        }
        let hill = (176.0 - y + bend * 0.9) / 44.0;
        if stream {
            return 0;
        }
        1 + (hill.floor() as i32).clamp(0, 6)
    }

    fn all(&mut self) {
        let grass = if self.winter {
            ink(0xe9eef4)
        } else {
            ink(0x9dba6c)
        };
        let wood = if self.winter {
            ink(0xd3dde8)
        } else {
            ink(0x7fa05c)
        };
        let half = (self.land / 2.0 / (TILE * 0.9 * K)) as i32 + 12;
        let mut things: Vec<(f64, f64, f64, f64, Thing)> = vec![];
        let mut dice = Dice(21);
        for b in -58..56 {
            for a in -half..=half {
                if (a + b) % 2 != 0 {
                    continue;
                }
                let (i, j) = (f64::from(a + b) / 2.0, f64::from(a - b) / 2.0);
                let x = 640.0 + f64::from(a) * TILE * 0.9 * K;
                let y = 372.0 + f64::from(b) * TILE * 0.45 * K;
                let level = Self::level(x, y);
                let z = f64::from(level) * 1.7 - 1.7;
                let (u, v) = (i * TILE, j * TILE);
                let c = [
                    self.p(u, v, z),
                    self.p(u + TILE, v, z),
                    self.p(u + TILE, v + TILE, z),
                    self.p(u, v + TILE, z),
                ];
                let deep = (wave(x * 1.7, y * 2.2) * 3.0).round() / 3.0;
                let color = if level == 0 {
                    let shore = [(18.0, 0.0), (-18.0, 0.0), (0.0, 14.0), (0.0, -14.0)]
                        .iter()
                        .any(|d| Self::level(x + d.0 * 1.3, y + d.1 * 1.3) > 0);
                    let water = if self.winter {
                        ink(0x86a9c4)
                    } else {
                        ink(0x5c93b8)
                    };
                    self.sun
                        .ground(water.lit(if shore { 1.16 } else { 1.0 + deep * 0.05 }))
                } else {
                    let base = grass.to(wood, (f64::from(level) - 1.0) / 5.0);
                    let shore = level == 1
                        && [(18.0, 0.0), (-18.0, 0.0), (0.0, 14.0), (0.0, -14.0)]
                            .iter()
                            .any(|d| Self::level(x + d.0, y + d.1) == 0);
                    let base = if shore && !self.winter {
                        ink(0xdcc995)
                    } else {
                        base.lit(1.0 + deep * 0.045)
                    };
                    self.sun.ground(base)
                };
                // A little larger than the tile, so that no line shows between two.
                let o = 0.35;
                let shape = [
                    (c[0].0 - o, c[0].1),
                    (c[1].0, c[1].1 + o),
                    (c[2].0 + o, c[2].1),
                    (c[3].0, c[3].1 - o),
                ];
                if level > 0 {
                    let earth = if self.winter {
                        ink(0xb9c4d2)
                    } else {
                        ink(0x86794f).to(wood, 0.35)
                    };
                    let h = 1.7 * f64::from(level);
                    let front = self.sun.on(earth, FRONT);
                    let side = self.sun.on(earth, SIDE);
                    // Most tiles have one before them that is as high, and then nobody sees their earth.
                    let is_open = |side: f64| {
                        Self::level(x + side * TILE * 0.9 * K, y + TILE * 0.45 * K) < level
                    };
                    if is_open(-1.0) {
                        self.s.poly(
                            &[c[0], c[1], self.p(u + TILE, v, z - h), self.p(u, v, z - h)],
                            &front.css(),
                            1.0,
                        );
                    }
                    if is_open(1.0) {
                        self.s.poly(
                            &[
                                c[1],
                                c[2],
                                self.p(u + TILE, v + TILE, z - h),
                                self.p(u + TILE, v, z - h),
                            ],
                            &side.css(),
                            1.0,
                        );
                    }
                }
                self.s.poly(&shape, &color.css(), 1.0);
                if level == 0
                    && dice.roll()
                        < if (x - 215.0).abs() < 40.0 + (y - 440.0) * 0.35 {
                            0.16 + 0.6 * self.sun.night
                        } else {
                            0.16
                        }
                {
                    let m = self.p(u + 2.0, v + 2.0, z);
                    let wide = dice.within(5.0, 12.0);
                    // At night the moon lies on the water.
                    let moon = (1.0 - ((x - 215.0) / (40.0 + (y - 440.0) * 0.35)).powi(2)).max(0.0)
                        * self.sun.night;
                    let glint = self.sun.ground(ink(0xd9ecf5)).to(ink(0xf3e9bd), moon).css();
                    self.s.round(
                        m.0 - wide / 2.0,
                        m.1,
                        wide,
                        1.1,
                        0.5,
                        &glint,
                        0.4 + 0.4 * moon,
                    );
                }
                // Woods on the hills.
                let trees = wave(x * 2.1 + 400.0, y * 2.3);
                if level >= 2 && trees > -0.05 && dice.roll() < 0.72 {
                    let (du, dv) = (dice.within(0.8, 3.2), dice.within(0.8, 3.2));
                    things.push((u + du, v + dv, z, 0.0, Thing::Fir(dice.within(5.5, 8.6))));
                }
            }
        }
        self.town(&mut things, &mut dice);
        // Shadows first, all of them in one shape, so that two don't make it darker.
        let mut shadows = String::new();
        for (u, v, z, _, thing) in &things {
            self.shadow(*u, *v, *z, thing, &mut shadows);
        }
        let dark = ink(0x101a38).css();
        let strength = self.sun.shadow;
        self.s.raw(&format!(
            r#"<g opacity="{strength:.3}"><path fill="{dark}" d="{shadows}"/></g>"#
        ));
        things.sort_by(|a, b| (a.0 - a.1 + a.3).total_cmp(&(b.0 - b.1 + b.3)));
        for (u, v, z, _, thing) in &things {
            match thing {
                Thing::Home(home) => self.home(*u, *v, *z, *home),
                Thing::Yours => self.yours(*u, *v),
                Thing::Church => self.church(*u, *v),
                Thing::Round(size) => self.round_tree(*u, *v, *z, *size),
                Thing::Fir(size) => self.fir(*u, *v, *z, *size),
                Thing::Boat => self.boat(*u, *v),
                Thing::Lamp => self.lamp(*u, *v),
            }
        }
    }

    fn shadow(&self, u: f64, v: f64, z: f64, thing: &Thing, out: &mut String) {
        let (du, dv) = (
            -self.sun.from.0 * self.sun.long,
            -self.sun.from.1 * self.sun.long,
        );
        let mut add = |points: Vec<P>| {
            let hull = hull(points);
            for (n, (x, y)) in hull.iter().enumerate() {
                out.push_str(&format!("{}{x:.1} {y:.1}", if n == 0 { 'M' } else { 'L' }));
            }
            out.push('Z');
        };
        let cast = |u: f64, v: f64, h: f64| self.p(u + du * h, v + dv * h, z);
        let mut solid = |u: f64, v: f64, w: f64, d: f64, h: f64, g: f64, gable: bool| {
            let mut points = vec![];
            for (a, b) in [(0.0, 0.0), (w, 0.0), (w, d), (0.0, d)] {
                points.push(self.p(u + a, v + b, z));
                points.push(cast(u + a, v + b, h));
            }
            let ridge = if gable {
                [(w / 2.0, 0.0), (w / 2.0, d)]
            } else {
                [(0.0, d / 2.0), (w, d / 2.0)]
            };
            points.extend(ridge.map(|(a, b)| cast(u + a, v + b, h + g)));
            add(points);
        };
        match thing {
            Thing::Home(it) => solid(u, v, it.w, it.d, it.h, it.g, it.gable),
            Thing::Yours => {
                for (at, w, h, g) in YOURS {
                    solid(u + at * BIG, v, w * BIG, 6.4 * BIG, h * BIG, g * BIG, true);
                }
            }
            Thing::Church => {
                solid(u, v, 9.0, 16.0, 8.0, 6.0, true);
                solid(u + 1.5, v - 5.0, 6.0, 6.0, 22.0, 10.0, true);
            }
            Thing::Round(size) | Thing::Fir(size) => {
                let r = size
                    * if matches!(thing, Thing::Fir(_)) {
                        0.24
                    } else {
                        0.36
                    };
                let mut points = vec![];
                for n in 0..12 {
                    let a = f64::from(n) / 12.0 * std::f64::consts::TAU;
                    let (a, b) = (a.cos() * r, a.sin() * r);
                    if matches!(thing, Thing::Fir(_)) {
                        points.push(self.p(u + a, v + b, z));
                    } else {
                        points.push(cast(u + a, v + b, size * 0.6));
                        points.push(cast(u + a * 0.4, v + b * 0.4, size * 0.05));
                    }
                }
                if matches!(thing, Thing::Fir(_)) {
                    points.push(cast(u, v, *size));
                }
                add(points);
            }
            Thing::Boat | Thing::Lamp => {}
        }
    }

    fn strip(&mut self, u: f64, v: f64, w: f64, d: f64, color: Ink) {
        let color = self.sun.ground(color).css();
        let points = [
            self.p(u, v, 0.0),
            self.p(u + w, v, 0.0),
            self.p(u + w, v + d, 0.0),
            self.p(u, v + d, 0.0),
        ];
        self.s.poly(&points, &color, 1.0);
    }

    fn town(&mut self, things: &mut Vec<(f64, f64, f64, f64, Thing)>, dice: &mut Dice) {
        let road = if self.winter {
            ink(0xc9d0db)
        } else {
            ink(0xd8c49a)
        };
        let stone = if self.winter {
            ink(0xd3d9e2)
        } else {
            ink(0xcfc4ad)
        };
        // Everything is measured from the corner of your houses that is the furthest left.
        let (mu, mv) = self.back(HOME.0, HOME.1);
        let (mu, mv) = (mu.round(), mv.round());
        // The high street passes your doors. From the one in the middle, a path goes down to the lake.
        self.strip(mu - 152.0, mv - 9.0, 290.0, 5.0, road);
        // A bridge over the stream.
        let (rail, below) = (
            self.sun.on(ink(0x7a5f42), FRONT).css(),
            self.sun.on(ink(0x8a7350), FRONT).css(),
        );
        let (a, b, c) = (mu - 137.0, mu - 117.0, mv - 9.0);
        self.s.poly(
            &[
                self.p(a, c, 0.0),
                self.p(b, c, 0.0),
                self.p(b, c, -0.9),
                self.p(a, c, -0.9),
            ],
            &below,
            1.0,
        );
        for side in [c + 5.0, c] {
            self.s.line(
                &[self.p(a, side, 1.5), self.p(b, side, 1.5)],
                1.1,
                &rail,
                1.0,
            );
            for n in 0..6 {
                let u = a + (b - a) * f64::from(n) / 5.0;
                self.s.line(
                    &[self.p(u, side, 0.0), self.p(u, side, 1.5)],
                    1.0,
                    &rail,
                    1.0,
                );
            }
        }
        self.strip(mu + 12.6, mv - 100.0, 3.4, 92.0, road);
        self.strip(mu + 33.4, mv - 5.0, 5.0, 150.0, road);
        self.strip(mu + 5.0, mv + 13.0, 48.0, 21.0, stone);
        // The landing stage.
        let (plank, shade) = (
            self.sun.ground(ink(0xb08d62)).css(),
            self.sun.on(ink(0x7a5f42), FRONT).css(),
        );
        let (a, b, c, d) = (mu + 12.8, mu + 15.8, mv - 121.0, mv - 98.0);
        self.s.poly(
            &[
                self.p(a, c, 0.0),
                self.p(b, c, 0.0),
                self.p(b, c, -1.2),
                self.p(a, c, -1.2),
            ],
            &shade,
            1.0,
        );
        self.s.poly(
            &[
                self.p(b, c, 0.0),
                self.p(b, d, 0.0),
                self.p(b, d, -1.2),
                self.p(b, c, -1.2),
            ],
            &shade,
            1.0,
        );
        self.s.poly(
            &[
                self.p(a, c, 0.0),
                self.p(b, c, 0.0),
                self.p(b, d, 0.0),
                self.p(a, d, 0.0),
            ],
            &plank,
            1.0,
        );
        // Fields.
        let field = |map: &mut Self, u: f64, v: f64, w: f64, d: f64, color: u32| {
            let color = if map.winter {
                ink(0xdfe6ee)
            } else {
                ink(color)
            };
            map.strip(u, v, w, d, color);
            let mut n = 1.0;
            while n < d {
                map.strip(u, v + n, w, 0.7, color.lit(0.92));
                n += 2.0;
            }
        };
        let (fu, fv) = self.back(34.0, 306.0);
        field(self, fu, fv, 30.0, 13.0, 0xe2c468);
        field(self, fu, fv + 15.0, 30.0, 13.0, 0xb7c56a);
        field(self, fu + 32.0, fv, 15.0, 28.0, 0xd6b75c);
        let walls = [0xf2ead8, 0xf0dfbd, 0xe8d3c0, 0xe4e6e2, 0xf3e3b2, 0xdfe5ea];
        let roofs = [0xc4603f, 0xb9553c, 0xcd7347, 0xa65140, 0x8c5a4c];
        let mut home = |things: &mut Vec<_>, u: f64, v: f64, gable: bool, high: f64| {
            let (long, short) = (dice.within(9.0, 10.6), dice.within(7.0, 7.8));
            let (w, d) = if gable { (short, long) } else { (long, short) };
            let it = Home {
                w,
                d,
                h: high,
                g: 4.4,
                gable,
                wall: ink(walls[(dice.roll() * 6.0) as usize]),
                roof: ink(roofs[(dice.roll() * 5.0) as usize]),
            };
            things.push((u, v, 0.0, (w - d) / 2.0, Thing::Home(it)));
        };
        for (u, v, gable, high) in [
            // Along the high street, behind it and in front of it.
            (-14.0, 0.0, true, 7.6),
            (-26.0, 0.0, false, 6.8),
            (-37.0, 0.0, true, 7.0),
            (-50.0, 0.5, false, 6.4),
            (-64.0, 0.0, true, 6.4),
            (54.0, -1.0, false, 7.4),
            (66.0, -1.0, true, 8.0),
            (76.0, -1.0, true, 7.0),
            (86.5, -1.0, false, 6.8),
            (100.0, 0.0, true, 6.8),
            (-30.0, -20.0, false, 6.4),
            (-44.0, -20.0, true, 6.2),
            (40.0, -21.0, true, 6.6),
            (51.0, -21.0, false, 6.6),
            (64.0, -21.0, true, 6.2),
            (77.0, -20.0, false, 6.4),
            (91.0, -21.0, true, 6.4),
            // Around the square.
            (4.0, 36.5, true, 8.6),
            (12.4, 36.5, true, 9.6),
            (20.8, 36.5, true, 8.2),
            (-7.0, 15.0, false, 7.4),
            (-7.0, 26.0, false, 7.6),
            (41.0, 37.0, true, 9.0),
            (49.6, 37.0, true, 8.0),
            (60.0, 14.0, false, 7.2),
            (60.0, 25.0, false, 7.6),
            (62.0, 37.0, true, 7.0),
            // Along the lane to the woods.
            (22.0, 52.0, false, 6.6),
            (22.0, 64.0, false, 6.4),
            (41.0, 54.0, true, 6.8),
            (41.0, 70.0, false, 6.4),
            (24.0, 78.0, true, 6.2),
            (41.0, 84.0, true, 6.4),
        ] {
            home(things, mu + u, mv + v, gable, high);
        }
        // A farm at the fields.
        home(things, mu - 166.0, mv - 13.0, true, 6.2);
        home(things, mu - 154.0, mv + 2.0, false, 5.6);
        things.push((mu, mv, 0.0, 8.0, Thing::Yours));
        things.push((mu + 43.0, mv + 17.0, 0.0, 0.0, Thing::Church));
        for (u, v) in [
            (-20.0, -2.6),
            (-60.0, -10.6),
            (32.4, -2.6),
            (52.0, -10.6),
            (84.0, -2.6),
            (17.6, -34.0),
            (11.4, -66.0),
            (6.0, 34.0),
            (32.0, 14.0),
            (40.0, 60.0),
            (110.0, -10.6),
        ] {
            things.push((mu + u, mv + v, 0.0, 0.0, Thing::Lamp));
        }
        // Trees in the gardens, and none in a house or on a road.
        let taken: Vec<(f64, f64, f64, f64)> = things
            .iter()
            .filter_map(|(u, v, _, _, thing)| match thing {
                Thing::Home(it) => Some((*u, *v, it.w, it.d)),
                Thing::Yours => Some((*u - 1.0, *v - 12.0, 36.0, 26.0)),
                _ => None,
            })
            .chain([
                (mu - 154.0, mv - 9.0, 294.0, 5.0),
                (mu + 12.6, mv - 100.0, 3.4, 92.0),
                (mu + 33.0, mv - 5.0, 6.0, 150.0),
                (mu + 5.0, mv + 11.0, 50.0, 25.0),
                (fu, fv, 47.0, 28.0),
            ])
            .collect();
        let w = self.land;
        let mut put = 0;
        for _ in 0..1500 {
            if put > (w / 7.6) as i32 {
                break;
            }
            let (x, y) = (
                dice.within(-60.0 + 640.0 - w / 2.0, 700.0 + w / 2.0),
                dice.within(190.0, 760.0),
            );
            let (u, v) = self.back(x, y);
            let near = |d: f64| {
                taken
                    .iter()
                    .any(|t| u > t.0 - d && u < t.0 + t.2 + d && v > t.1 - d && v < t.1 + t.3 + d)
            };
            let dry = [
                (0.0, 0.0),
                (30.0, 8.0),
                (-30.0, 8.0),
                (0.0, -20.0),
                (0.0, 26.0),
            ]
            .iter()
            .all(|d| Self::level(x + d.0, y + d.1) == 1);
            let dense = wave(x * 1.9 + 90.0, y * 2.0) > -0.22;
            if near(3.0) || !dry || !dense {
                continue;
            }
            things.push((u, v, 0.0, 0.0, Thing::Round(dice.within(5.4, 8.4))));
            put += 1;
        }
        for (x, y) in [(330.0, 560.0), (150.0, 520.0), (452.0, 646.0)] {
            let (u, v) = self.back(x, y);
            things.push((u, v, -1.7, 0.0, Thing::Boat));
        }
    }

    fn is_lit(&mut self) -> bool {
        self.count += 1;
        self.sun.night > 0.3 && self.now.is_lit(self.count, 104_729)
    }

    /// A box on a wall. `along` and `up` are measured on that wall.
    fn on_wall(
        &mut self,
        u: f64,
        v: f64,
        z: f64,
        side: bool,
        along: f64,
        up: f64,
        w: f64,
        h: f64,
        fill: &str,
        a: f64,
    ) {
        let at = |map: &Self, s: f64, t: f64| {
            if side {
                map.p(u, v + s, z + t)
            } else {
                map.p(u + s, v, z + t)
            }
        };
        let points = [
            at(self, along, up),
            at(self, along + w, up),
            at(self, along + w, up + h),
            at(self, along, up + h),
        ];
        self.s.poly(&points, fill, a);
    }

    fn pane(&mut self, u: f64, v: f64, z: f64, side: bool, along: f64, up: f64, w: f64, h: f64) {
        let lit = self.is_lit();
        self.pane_as(u, v, z, side, along, up, w, h, lit);
    }

    fn pane_as(
        &mut self,
        u: f64,
        v: f64,
        z: f64,
        side: bool,
        along: f64,
        up: f64,
        w: f64,
        h: f64,
        lit: bool,
    ) {
        let color = if lit {
            ink(0xffe07a)
        } else {
            self.sun
                .on(ink(0x53688c), if side { SIDE } else { FRONT })
                .to(ink(0x1c2a4a), self.sun.night * 0.6)
        };
        self.on_wall(u, v, z, side, along, up, w, h, &color.css(), 1.0);
        if lit {
            let (x, y) = if side {
                self.p(u, v + along + w / 2.0, z + up + h / 2.0)
            } else {
                self.p(u + along + w / 2.0, v, z + up + h / 2.0)
            };
            spot(&mut self.s, x, y, 13.0, ink(0xffc75a), 0.42);
        }
    }

    fn home(&mut self, u: f64, v: f64, z: f64, it: Home) {
        let Home {
            w,
            d,
            h,
            g,
            wall,
            roof,
            gable,
        } = it;
        let roof = if self.winter { ink(0xf3f6fa) } else { roof };
        let (front, side) = (
            self.sun.on(wall, FRONT).css(),
            self.sun.on(wall, SIDE).css(),
        );
        let e = 0.55;
        let over = 0.5;
        if gable {
            let (a, b) = (w / 2.0, g);
            let n = (a * a + b * b).sqrt();
            let lit = self.sun.on(roof, (b / n, 0.0, a / n)).css();
            let edge = self.sun.on(roof.lit(0.72), FRONT).css();
            self.s.poly(
                &[
                    self.p(u + w, v, z),
                    self.p(u + w, v + d, z),
                    self.p(u + w, v + d, z + h),
                    self.p(u + w, v, z + h),
                ],
                &side,
                1.0,
            );
            self.s.poly(
                &[
                    self.p(u, v, z),
                    self.p(u + w, v, z),
                    self.p(u + w, v, z + h),
                    self.p(u + w / 2.0, v, z + h + g),
                    self.p(u, v, z + h),
                ],
                &front,
                1.0,
            );
            let drop = g / (w / 2.0) * over;
            self.s.poly(
                &[
                    self.p(u + w + over, v - e, z + h - drop),
                    self.p(u + w + over, v + d + e, z + h - drop),
                    self.p(u + w / 2.0, v + d + e, z + h + g),
                    self.p(u + w / 2.0, v - e, z + h + g),
                ],
                &lit,
                1.0,
            );
            self.s.line(
                &[
                    self.p(u - over, v - e, z + h - drop),
                    self.p(u + w / 2.0, v - e, z + h + g),
                    self.p(u + w + over, v - e, z + h - drop),
                ],
                1.8,
                &edge,
                1.0,
            );
            self.pane(u + w / 2.0 - 0.7, v, z, false, 0.0, h + 0.4, 1.4, 1.7);
            let n = 2;
            for k in 0..n {
                let at = w * (k as f64 + 0.5) / n as f64 - 0.8;
                self.pane(u, v, z, false, at, h - 3.2, 1.6, 2.1);
            }
            self.on_wall(
                u,
                v,
                z,
                false,
                w * 0.62,
                0.0,
                1.6,
                2.9,
                &self.sun.on(ink(0x6b4a38), FRONT).css(),
                1.0,
            );
            self.pane(u, v, z, false, w * 0.18, 0.8, 1.6, 1.9);
            for k in 0..3 {
                self.pane(
                    u + w,
                    v,
                    z,
                    true,
                    d * (f64::from(k) + 0.5) / 3.0 - 0.8,
                    h - 3.4,
                    1.6,
                    2.1,
                );
            }
        } else {
            let (a, b) = (d / 2.0, g);
            let n = (a * a + b * b).sqrt();
            let lit = self.sun.on(roof, (0.0, -b / n, a / n)).css();
            let edge = self.sun.on(roof.lit(0.72), SIDE).css();
            self.s.poly(
                &[
                    self.p(u + w, v, z),
                    self.p(u + w, v + d, z),
                    self.p(u + w, v + d, z + h),
                    self.p(u + w, v + d / 2.0, z + h + g),
                    self.p(u + w, v, z + h),
                ],
                &side,
                1.0,
            );
            self.s.poly(
                &[
                    self.p(u, v, z),
                    self.p(u + w, v, z),
                    self.p(u + w, v, z + h),
                    self.p(u, v, z + h),
                ],
                &front,
                1.0,
            );
            let drop = g / (d / 2.0) * over;
            self.s.line(
                &[
                    self.p(u + w + e, v - over, z + h - drop),
                    self.p(u + w + e, v + d / 2.0, z + h + g),
                    self.p(u + w + e, v + d + over, z + h - drop),
                ],
                1.8,
                &edge,
                1.0,
            );
            self.s.poly(
                &[
                    self.p(u - e, v - over, z + h - drop),
                    self.p(u + w + e, v - over, z + h - drop),
                    self.p(u + w + e, v + d / 2.0, z + h + g),
                    self.p(u - e, v + d / 2.0, z + h + g),
                ],
                &lit,
                1.0,
            );
            for k in 0..3 {
                self.pane(
                    u,
                    v,
                    z,
                    false,
                    w * (f64::from(k) + 0.5) / 3.0 - 0.8,
                    h - 3.4,
                    1.6,
                    2.1,
                );
            }
            self.on_wall(
                u,
                v,
                z,
                false,
                w * 0.45,
                0.0,
                1.6,
                2.9,
                &self.sun.on(ink(0x6b4a38), FRONT).css(),
                1.0,
            );
            self.pane(u + w, v, z, true, d * 0.5 - 0.8, h - 1.2, 1.6, 2.1);
            self.pane(u + w, v, z, true, d * 0.22, h - 5.2, 1.6, 2.1);
            self.pane(u + w, v, z, true, d * 0.60, h - 5.2, 1.6, 2.1);
        }
    }

    /// Exactly the logo, three houses that stand wall to wall.
    fn yours(&mut self, u: f64, v: f64) {
        let colors = [
            (0x4a84bd, 0xa9cdec, 0x2a62aa),
            (0xffc81f, 0xffeeb0, 0xa88422),
            (0xd9553a, 0xf5b3a2, 0x9a3a30),
        ];
        let mut number = 0;
        let door = self.sun.on(ink(0x2b2620), FRONT).css();
        for ((at, w, h, g), (color, edge, dim)) in YOURS.into_iter().zip(colors) {
            let (u, w, h, g) = (u + at * BIG, w * BIG, h * BIG, g * BIG);
            let d = 6.4 * BIG;
            let color = ink(color);
            let n = ((w / 2.0).powi(2) + g * g).sqrt();
            let roof = if self.winter {
                ink(0xf3f6fa)
            } else {
                color.lit(0.9)
            };
            let dim = ink(dim);
            let lit = self
                .sun
                .on_yours(
                    roof,
                    if self.winter { ink(0x8d9cba) } else { dim },
                    (g / n, 0.0, w / 2.0 / n),
                )
                .css();
            let (front, side) = (
                self.sun.on_yours(color.lit(1.06), dim, FRONT).css(),
                self.sun.on_yours(color.lit(0.94), dim, SIDE).css(),
            );
            let outline = self.sun.on(ink(0x3a322a), FRONT).css();
            let right = [
                self.p(u + w, v, 0.0),
                self.p(u + w, v + d, 0.0),
                self.p(u + w, v + d, h),
                self.p(u + w, v, h),
            ];
            let top = [
                self.p(u + w, v, h),
                self.p(u + w / 2.0, v, h + g),
                self.p(u + w / 2.0, v + d, h + g),
                self.p(u + w, v + d, h),
            ];
            let face = [
                self.p(u, v, 0.0),
                self.p(u + w, v, 0.0),
                self.p(u + w, v, h),
                self.p(u + w / 2.0, v, h + g),
                self.p(u, v, h),
            ];
            for shape in [&right[..], &top[..], &face[..]] {
                let mut closed = shape.to_vec();
                closed.push(shape[0]);
                self.s.line(&closed, 2.2, &outline, 1.0);
            }
            self.s.poly(&right, &side, 1.0);
            self.s.poly(&top, &lit, 1.0);
            self.s.poly(&face, &front, 1.0);
            let gleam = self.sun.on(ink(edge), FRONT).css();
            self.s.line(
                &[
                    self.p(u + 0.5, v, 0.4),
                    self.p(u + 0.5, v, h - 0.2),
                    self.p(u + w / 2.0, v, h + g - 0.8),
                ],
                1.1,
                &gleam,
                1.0,
            );
            let floors: &[f64] = if h > 11.0 * BIG {
                &[12.6, 8.6]
            } else if h > 9.5 * BIG {
                &[9.2]
            } else {
                &[8.6]
            };
            let (pw, ph) = (1.7 * BIG, 2.4 * BIG);
            for up in floors {
                for along in [1.5 / 7.2, 4.0 / 7.2] {
                    let lit = number < self.now.lit;
                    number += 1;
                    if self.sun.night > 0.3 || lit {
                        self.pane_as(u, v, 0.0, false, w * along, up * BIG - ph, pw, ph, lit);
                    } else {
                        let pane = self.sun.on(ink(0xfff3c4), FRONT).css();
                        self.on_wall(
                            u,
                            v,
                            0.0,
                            false,
                            w * along,
                            up * BIG - ph,
                            pw,
                            ph,
                            &pane,
                            1.0,
                        );
                    }
                }
            }
            self.on_wall(
                u,
                v,
                0.0,
                false,
                w * 0.36,
                0.0,
                2.4 * BIG,
                4.0 * BIG,
                &door,
                1.0,
            );
            if self.now.back && floors.len() == 2 {
                // The lamp over the door of the one in the middle.
                let (x, y) = self.p(u + w * 0.36 + 1.2 * BIG, v, 4.6 * BIG);
                self.s.dot(x, y, 1.6, &ink(0xfff0b8).css(), 1.0);
                spot(&mut self.s, x, y + 2.0, 22.0, ink(0xffc75a), 0.5);
            }
        }
    }

    fn church(&mut self, u: f64, v: f64) {
        let wall = ink(0xf4efe2);
        let nave = Home {
            w: 9.0,
            d: 16.0,
            h: 8.0,
            g: 6.0,
            wall,
            roof: ink(0xb9553c),
            gable: true,
        };
        self.home(u, v, 0.0, nave);
        // The tower, with the clock that shows the real time.
        let (u, v, w, h) = (u + 1.5, v - 5.0, 6.0, 22.0);
        let (front, side) = (self.sun.on(wall, FRONT), self.sun.on(wall, SIDE));
        self.s.poly(
            &[
                self.p(u + w, v, 0.0),
                self.p(u + w, v + w, 0.0),
                self.p(u + w, v + w, h),
                self.p(u + w, v, h),
            ],
            &side.css(),
            1.0,
        );
        self.s.poly(
            &[
                self.p(u, v, 0.0),
                self.p(u + w, v, 0.0),
                self.p(u + w, v, h),
                self.p(u, v, h),
            ],
            &front.css(),
            1.0,
        );
        for z in [9.0, 14.6] {
            self.on_wall(
                u,
                v,
                z,
                false,
                0.0,
                0.0,
                w,
                0.5,
                &front.lit(0.86).css(),
                1.0,
            );
            self.on_wall(
                u + w,
                v,
                z,
                true,
                0.0,
                0.0,
                w,
                0.5,
                &side.lit(0.86).css(),
                1.0,
            );
        }
        self.pane(u, v, 0.0, false, 2.2, 10.4, 1.6, 3.2);
        self.pane(u + w, v, 0.0, true, 2.2, 10.4, 1.6, 3.2);
        self.on_wall(
            u,
            v,
            0.0,
            false,
            1.9,
            0.0,
            2.2,
            4.0,
            &self.sun.on(ink(0x6b4a38), FRONT).css(),
            1.0,
        );
        let copper = if self.winter {
            ink(0xe6eef2)
        } else {
            ink(0x5fa890)
        };
        let tip = self.p(u + w / 2.0, v + w / 2.0, h + 13.0);
        let o = 0.6;
        self.s.poly(
            &[
                self.p(u + w + o, v - o, h),
                self.p(u + w + o, v + w + o, h),
                tip,
            ],
            &self.sun.on(copper, (0.9, 0.0, 0.4)).css(),
            1.0,
        );
        self.s.poly(
            &[self.p(u - o, v - o, h), self.p(u + w + o, v - o, h), tip],
            &self.sun.on(copper, (0.0, -0.9, 0.4)).css(),
            1.0,
        );
        let gold = self.sun.on(ink(0xf0c04a), FRONT).css();
        self.s.line(&[tip, (tip.0, tip.1 - 8.0)], 1.1, &gold, 1.0);
        self.s.dot(tip.0, tip.1 - 3.0, 1.5, &gold, 1.0);
        let hour = self.now.hour;
        let dark = ink(0x27304a).css();
        for (is_side, c) in [
            (false, self.p(u + w / 2.0, v, 18.4)),
            (true, self.p(u + w, v + w / 2.0, 18.4)),
        ] {
            let r = 2.5 * K;
            let tilt = if is_side { -0.45 } else { 0.45 };
            let lit = self.sun.night > 0.3;
            let face = if lit {
                ink(0xffeeb8)
            } else {
                self.sun
                    .on(ink(0xfffdf4), if is_side { SIDE } else { FRONT })
            };
            let hand = |turn: f64, far: f64| {
                let a = turn * std::f64::consts::TAU;
                (a.sin() * far, -a.cos() * far)
            };
            let (a, b) = (hand(hour / 12.0, r * 0.5), hand(hour.fract(), r * 0.78));
            self.s.raw(&format!(
                r#"<g transform="matrix(.9 {tilt} 0 1 {:.2} {:.2})"><circle r="{:.2}" fill="{dark}"/><circle r="{r:.2}" fill="{}"/><path d="M0 0L{:.2} {:.2}" stroke="{dark}" stroke-width="1.9" stroke-linecap="round"/><path d="M0 0L{:.2} {:.2}" stroke="{dark}" stroke-width="1.2" stroke-linecap="round"/></g>"#,
                c.0, c.1, r + 1.1, face.css(), a.0, a.1, b.0, b.1
            ));
            if lit {
                spot(&mut self.s, c.0, c.1, 24.0, ink(0xffc75a), 0.35);
            }
        }
    }

    fn round_tree(&mut self, u: f64, v: f64, z: f64, size: f64) {
        let (x, y) = self.p(u, v, z);
        let r = size * 0.36 * K;
        let trunk = self.sun.on(ink(0x6e553c), FRONT).css();
        self.s.rect(
            x - 0.9,
            y - size * 0.35 * K,
            1.8,
            size * 0.35 * K,
            &trunk,
            1.0,
        );
        let c = y - size * 0.62 * K;
        let green = if self.winter {
            ink(0xb4c3d0)
        } else {
            ink(0x5d8f4b).lit(0.94 + (size * 7.7).fract() * 0.16)
        };
        let left = self.sun.from.0 * 0.9 + self.sun.from.1 * 0.9;
        let base = self.sun.ground(green);
        self.s.dot(x, c, r, &base.lit(0.72).css(), 1.0);
        self.s.dot(
            x + left.signum() * r * 0.12,
            c - r * 0.12,
            r * 0.84,
            &base.css(),
            1.0,
        );
        self.s.dot(
            x + left.signum() * r * 0.28,
            c - r * 0.30,
            r * 0.5,
            &base.lit(1.17).css(),
            1.0,
        );
    }

    fn fir(&mut self, u: f64, v: f64, z: f64, size: f64) {
        let (x, y) = self.p(u, v, z);
        let green = if self.winter {
            ink(0x9fb3c0)
        } else {
            ink(0x3f7356).lit(0.92 + (size * 9.1).fract() * 0.18)
        };
        let (left, right) = (
            self.sun.on(green, (-0.3, -0.6, 0.6)),
            self.sun.on(green, (0.8, 0.1, 0.35)),
        );
        let h = size * K;
        for (from, to, wide) in [(0.06, 0.55, 0.27), (0.32, 0.80, 0.21), (0.58, 1.0, 0.14)] {
            let (a, b, w) = (y - h * from, y - h * to, h * wide);
            self.s
                .poly(&[(x - w, a), (x, a + w * 0.28), (x, b)], &left.css(), 1.0);
            self.s
                .poly(&[(x + w, a), (x, a + w * 0.28), (x, b)], &right.css(), 1.0);
        }
    }

    fn boat(&mut self, u: f64, v: f64) {
        let (x, y) = self.p(u, v, -1.7);
        let c = |color: u32| self.sun.on(ink(color), UP).css();
        let (hull, sail, shade) = (c(0x2f4257), c(0xffffff), c(0xdfe6ec));
        self.s.oval(x, y + 2.5, 17.0, 2.6, &c(0x3a6d90), 0.6);
        self.s.path(
            &format!("M{} {}h28l-5 6h-17z", x - 14.0, y - 3.0),
            &hull,
            1.0,
        );
        self.s.poly(
            &[(x - 1.0, y - 5.0), (x - 1.0, y - 33.0), (x - 13.0, y - 5.0)],
            &shade,
            1.0,
        );
        self.s.poly(
            &[(x + 1.0, y - 5.0), (x + 1.0, y - 31.0), (x + 12.0, y - 5.0)],
            &sail,
            1.0,
        );
        if self.sun.night > 0.3 {
            self.s.dot(x, y - 34.0, 1.2, &LAMP.css(), 1.0);
            spot(&mut self.s, x, y - 34.0, 12.0, ink(0xffc75a), 0.5);
        }
    }

    fn lamp(&mut self, u: f64, v: f64) {
        let (x, y) = self.p(u, v, 0.0);
        let iron = self.sun.on(ink(0x35394a), FRONT).css();
        self.s.rect(x - 0.6, y - 20.0, 1.2, 20.0, &iron, 1.0);
        if self.sun.night > 0.3 {
            let pool = self.s.radial(&[
                (0.0, ink(0xffd070), 0.5),
                (0.5, ink(0xffd070), 0.18),
                (1.0, ink(0xffd070), 0.0),
            ]);
            self.s.oval(x, y, 34.0, 17.0, &pool, 1.0);
            self.s.dot(x, y - 21.0, 2.0, &ink(0xfff0b8).css(), 1.0);
            spot(&mut self.s, x, y - 21.0, 24.0, ink(0xffc75a), 0.6);
        } else {
            self.s.dot(
                x,
                y - 21.0,
                1.8,
                &self.sun.on(ink(0xe9e4cf), FRONT).css(),
                1.0,
            );
        }
    }
}

/// How much larger your houses are than the rest of the village measures.
const BIG: f64 = 1.42;
/// Where they stand in the picture: at the right of the dialog, which is in the middle.
const HOME: P = (860.0, 440.0);
/// Where each house of the logo begins along the front, how wide and high it is, and its gable.
const YOURS: [(f64, f64, f64, f64); 3] = [
    (0.0, 7.2, 9.2, 4.2),
    (7.2, 7.8, 13.2, 4.6),
    (15.0, 7.2, 9.8, 4.2),
];

/// The outline around some points.
fn hull(mut points: Vec<P>) -> Vec<P> {
    points.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
    let half = |points: &mut dyn Iterator<Item = P>| {
        let mut out: Vec<P> = vec![];
        for p in points {
            while out.len() > 1 {
                let (a, b) = (out[out.len() - 2], out[out.len() - 1]);
                if (b.0 - a.0) * (p.1 - a.1) - (b.1 - a.1) * (p.0 - a.0) > 0.0 {
                    break;
                }
                out.pop();
            }
            out.push(p);
        }
        out.pop();
        out
    };
    let mut all = half(&mut points.iter().copied());
    all.extend(half(&mut points.iter().rev().copied()));
    all
}
