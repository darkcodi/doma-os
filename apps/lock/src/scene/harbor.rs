//! The harbor of the wallpaper by night. The beam of the lighthouse goes on by one step each minute, and what it falls on has
//! its colors for that minute.

use super::Moment;
use super::pen::*;

const SEA: f64 = 432.0;
/// How strong the picture is enlarged, how high somebody stands who looks at it, and how high the lamp is. In meters.
const LENS: f64 = 900.0;
const EYE: f64 = 6.0;
const HIGH: f64 = 31.0;
/// Where the lighthouse stands: to the side, and away.
const TOWER: P = (-66.0, 170.0);

/// Where the shore with your houses begins, from the middle.
const HEADLAND: f64 = 372.0;

struct Harbor<'a> {
    s: Svg,
    now: &'a Moment,
    middle: f64,
    /// Which way the beam goes, once around in an hour: 0 is to the right, a quarter is away, a half is to the left, three quarters is to whoever looks.
    beam: f64,
}

pub(super) fn draw(w: f64, pixel: f64, now: &Moment) -> Svg {
    let mut it = Harbor {
        s: Svg::new(w, pixel),
        now,
        middle: middle(w, pixel, now),
        // At ten past, it goes out over the water at the right.
        beam: (0.965 + now.hour.fract() - 1.0 / 6.0).rem_euclid(1.0),
    };
    it.all();
    it.s
}

fn middle(w: f64, pixel: f64, now: &Moment) -> f64 {
    now.middle(w, pixel, HEADLAND + 78.0 + 58.0)
}

/// Your houses, and how their light lies on the water.
pub(super) fn yours(w: f64, pixel: f64, now: &Moment) -> (f64, f64, f64, f64) {
    let x = middle(w, pixel, now) + HEADLAND + 78.0;
    (x - 26.0, SEA - 90.0, 170.0, 270.0)
}

impl Harbor<'_> {
    fn at(&self, x: f64, up: f64, z: f64) -> P {
        (self.middle + LENS * x / z, SEA - LENS * (up - EYE) / z)
    }

    /// How much of the beam falls on something there, from 0 to 1.
    fn hit(&self, x: f64, z: f64) -> f64 {
        let angle = ((z - TOWER.1).atan2(x - TOWER.0) / std::f64::consts::TAU).rem_euclid(1.0);
        let off = (angle - self.beam + 0.5).rem_euclid(1.0) - 0.5;
        (1.0 - (off.abs() / 0.022).powi(2)).max(0.0)
    }

    fn all(&mut self) {
        let w = self.s.w;
        night_sky(&mut self.s, SEA + 2.0);
        stars(
            &mut self.s,
            31,
            (w / 6.0) as usize,
            400.0,
            self.now.hour * 20.0,
            (0.0, 0.0, 0.0),
            0.0,
        );
        self.hills();
        self.sea();
        self.far_town();
        self.boats(true);
        self.mole();
        self.tower();
        self.headland();
        self.boats(false);
        self.shine();
        self.flare();
    }

    fn hills(&mut self) {
        let w = self.s.w;
        for (base, high, long, shift, color) in [
            (372.0, 44.0, 250.0, 60.0, 0x2c4f8c),
            (400.0, 28.0, 170.0, 500.0, 0x21407a),
            (420.0, 14.0, 110.0, 200.0, 0x173163),
        ] {
            let mut points = vec![(0.0, SEA + 1.0)];
            let mut x = 0.0;
            while x <= w + 8.0 {
                let a = (x - self.middle + 640.0 + shift) / long;
                points.push((
                    x,
                    base - high
                        * (0.55 * a.sin() + 0.3 * (a * 2.3 + 1.0).sin() + 0.15 * (a * 5.1).sin()),
                ));
                x += 6.0;
            }
            points.push((w, SEA + 1.0));
            self.s.poly(&points, &ink(color).css(), 1.0);
        }
    }

    fn sea(&mut self) {
        let w = self.s.w;
        self.s.band(
            SEA,
            720.0,
            &[
                (0.0, ink(0x2d5290)),
                (0.12, ink(0x1b386e)),
                (0.5, ink(0x0e2049)),
                (1.0, ink(0x07112c)),
            ],
        );
        let mut dice = Dice(8);
        let mut y = SEA + 3.0;
        while y < 720.0 {
            let t = (y - SEA) / (720.0 - SEA);
            for _ in 0..(w / (60.0 + 90.0 * t)) as usize {
                let wide = dice.within(14.0, 46.0) * (0.5 + 2.6 * t);
                let light = dice.roll() < 0.6;
                let color = if light { ink(0x6c93cf) } else { ink(0x030a1c) };
                let x = dice.roll() * (w + 100.0) - 50.0;
                self.s.round(
                    x,
                    y + dice.within(-2.0, 2.0),
                    wide,
                    0.8 + 1.7 * t,
                    0.8,
                    &color.css(),
                    dice.within(0.05, 0.20) * (1.1 - 0.5 * t),
                );
            }
            y += 4.0 + 9.0 * t;
        }
    }

    /// A small town on the far shore, asleep but for some windows.
    fn far_town(&mut self) {
        let mut dice = Dice(14);
        let mut x = self.middle + 60.0;
        let end = self.middle + 350.0;
        let base = SEA + 1.0;
        while x < end {
            let (w, h) = (dice.within(7.0, 13.0), dice.within(6.0, 12.0));
            let wall = ink([0x36588f, 0x3f639c, 0x2f4f84][(dice.roll() * 3.0) as usize]);
            let color = wall.css();
            let roof = ink([0x5b4a72, 0x4f4a78, 0x64506f][(dice.roll() * 3.0) as usize]).css();
            self.s.rect(x, base - h, w, h, &color, 1.0);
            self.s.poly(
                &[
                    (x - 0.8, base - h),
                    (x + w / 2.0, base - h - 5.0),
                    (x + w + 0.8, base - h),
                ],
                &roof,
                1.0,
            );
            for n in 0..3 {
                let asleep = dice.roll();
                // The rest of the town stays as it is, whoever goes to bed.
                let high = if asleep < 0.385 {
                    dice.roll()
                } else {
                    (asleep * 7.0).fract()
                };
                if asleep < self.now.awake * 0.7 {
                    let (a, b) = (
                        x + 1.6 + f64::from(n) * w * 0.3,
                        base - h + 1.5 + (h - 5.0) * high,
                    );
                    self.s.rect(a, b, 1.5, 2.0, &LAMP.css(), 0.95);
                    let seed = ((a - self.middle) * 7.0) as u64;
                    shimmer(
                        &mut self.s,
                        seed,
                        a,
                        2.6,
                        base + 3.0,
                        base + 46.0,
                        3.4,
                        ink(0xf5bd55),
                        0.42,
                    );
                }
            }
            x += w + if dice.roll() < 0.3 { 5.0 } else { 0.4 };
        }
        // Its church.
        let c = self.middle + 214.0;
        self.s
            .rect(c - 3.0, base - 24.0, 6.0, 24.0, &ink(0x4a6ca6).css(), 1.0);
        self.s.poly(
            &[
                (c - 4.0, base - 24.0),
                (c, base - 40.0),
                (c + 4.0, base - 24.0),
            ],
            &ink(0x3a6a80).css(),
            1.0,
        );
    }

    fn mole(&mut self) {
        let mut dice = Dice(3);
        let (_, y) = self.at(0.0, 0.0, TOWER.1);
        let end = self.at(TOWER.0, 0.0, TOWER.1).0 + 62.0;
        let mut x = -20.0;
        let mut points = vec![(-20.0, y + 4.0)];
        while x < end {
            let down = ((end - x) / 40.0).min(1.0);
            points.push((x, y - 13.0 * down.powf(0.6) - dice.within(0.0, 4.0) * down));
            x += dice.within(5.0, 10.0);
        }
        points.push((end + 4.0, y + 4.0));
        self.s.poly(&points, &ink(0x0a1631).css(), 1.0);
        let top: Vec<P> = points[1..points.len() - 1]
            .iter()
            .map(|(a, b)| (*a, b + 0.5))
            .collect();
        self.s.line(&top, 0.9, &ink(0x48699f).css(), 0.55);
        self.s
            .rect(-20.0, y + 3.2, end + 22.0, 1.0, &ink(0x5c82bd).css(), 0.3);
        self.s.poly(
            &[
                (-20.0, y + 4.0),
                (end + 4.0, y + 4.0),
                (end - 16.0, y + 11.0),
                (-20.0, y + 13.0),
            ],
            &ink(0x050c20).css(),
            0.6,
        );
    }

    fn tower(&mut self) {
        let (x, foot) = self.at(TOWER.0, 1.6, TOWER.1);
        let lamp = self.at(TOWER.0, HIGH, TOWER.1).1;
        let top = lamp + 11.0;
        let (wide, thin) = (15.5, 10.0);
        let half = |t: f64| thin + (wide - thin) * t;
        let bands = 5;
        for n in 0..bands {
            let (a, b) = (
                f64::from(n) / f64::from(bands),
                f64::from(n + 1) / f64::from(bands),
            );
            let color = if n % 2 == 0 {
                ink(0xe9e6da)
            } else {
                ink(0xb8402a)
            };
            let color = color.to(DUSK, if n % 2 == 0 { 0.50 } else { 0.42 });
            let (ya, yb) = (top + (foot - top) * a, top + (foot - top) * b);
            let fill = self.s.fade_at(
                (x - wide, 0.0),
                (x + wide, 0.0),
                &[
                    (0.0, color.lit(1.3), 1.0),
                    (0.4, color, 1.0),
                    (1.0, color.lit(0.55), 1.0),
                ],
            );
            self.s.poly(
                &[
                    (x - half(a), ya),
                    (x + half(a), ya),
                    (x + half(b), yb + 0.3),
                    (x - half(b), yb + 0.3),
                ],
                &fill,
                1.0,
            );
            // On the water.
            let down = self.at(0.0, 0.0, TOWER.1).1 + 8.0;
            let far = 0.95;
            let (from, to) = (down + (foot - yb) * far, down + (foot - ya) * far);
            let mut dice = Dice(40 + n as u64);
            let mut y = from;
            while y < to {
                let t = (y - down) / 160.0;
                let ww = half(b) * 2.0 * dice.within(0.55, 1.05);
                self.s.round(
                    x - ww / 2.0 + dice.within(-4.0, 4.0) * (0.3 + t),
                    y,
                    ww,
                    2.4,
                    1.2,
                    &color.css(),
                    0.50 * (1.0 - t * 0.7),
                );
                y += 3.6;
            }
        }
        let iron = ink(0x0b142b).css();
        for k in [0.32, 0.62] {
            let y = top + (foot - top) * k;
            self.s
                .round(x - 2.0, y, 4.0, 7.0, 2.0, &ink(0x17243f).css(), 1.0);
        }
        self.s.path(
            &format!("M{} {foot}v-13a3.5 3.5 0 0 1 7 0v13z", x - 3.5),
            &iron,
            1.0,
        );
        self.s.rect(x - 14.0, top - 2.0, 28.0, 3.4, &iron, 1.0);
        for n in 0..7 {
            self.s.rect(
                x - 13.0 + f64::from(n) * 4.2,
                top - 8.0,
                0.8,
                7.0,
                &iron,
                1.0,
            );
        }
        self.s.rect(x - 13.5, top - 8.4, 27.0, 1.0, &iron, 1.0);
        self.s
            .rect(x - 7.0, lamp - 9.0, 14.0, 20.0, &ink(0xffe9a8).css(), 1.0);
        for n in 0..4 {
            self.s.rect(
                x - 7.6 + f64::from(n) * 4.8,
                lamp - 9.0,
                1.0,
                20.0,
                &iron,
                1.0,
            );
        }
        self.s.poly(
            &[
                (x - 10.5, lamp - 9.0),
                (x - 6.0, lamp - 15.0),
                (x, lamp - 20.0),
                (x + 6.0, lamp - 15.0),
                (x + 10.5, lamp - 9.0),
            ],
            &ink(0x5a2a34).css(),
            1.0,
        );
        self.s.rect(x - 0.6, lamp - 29.0, 1.2, 10.0, &iron, 1.0);
        self.s.dot(x, lamp - 21.0, 1.8, &iron, 1.0);
    }

    fn hit_at(&self, place: f64) -> f64 {
        let off = (place - self.beam + 0.5).rem_euclid(1.0) - 0.5;
        (1.0 - (off.abs() / 0.026).powi(2)).max(0.0)
    }

    /// The beam goes away from whoever looks for one half of its turn, and then comes back over their head.
    fn shine(&mut self) {
        let angle = self.beam * std::f64::consts::TAU;
        let (dx, dz) = (angle.cos(), angle.sin());
        let from = self.at(TOWER.0, HIGH, TOWER.1);
        let to = self.at(TOWER.0 + dx, HIGH, TOWER.1 + dz);
        let way = (to.0 - from.0, to.1 - from.1);
        // On the display, a length grows with what is `t / z` in the world.
        let grows = way.0.hypot(way.1) * (TOWER.1 + dz);
        let wide = LENS * 0.036 / grows;
        self.s.beam(from, way, wide, ink(0xfff0c4), move |along| {
            let q = along / grows;
            let left = 1.0 - q * dz;
            if left <= 0.0 {
                return 0.0;
            }
            let t = q * TOWER.1 / left;
            0.80 * (-t / 175.0).exp() * (0.35 + 0.65 * (-t / 24.0).exp())
                + 0.12 * (-t / 360.0).exp()
        });
    }

    fn flare(&mut self) {
        let (x, y) = self.at(TOWER.0, HIGH, TOWER.1);
        // Whoever looks right into it sees more of it.
        let toward = (1.0 - ((self.beam - 0.76).abs() / 0.06).powi(2)).max(0.0);
        glow(&mut self.s, x, y, 54.0 + 90.0 * toward, ink(0xffe9a8), 0.75);
        self.s
            .dot(x, y, 4.2 + 4.0 * toward, &ink(0xfffbe8).css(), 1.0);
        let (wx, wy) = self.at(TOWER.0, 0.0, TOWER.1);
        shimmer(
            &mut self.s,
            71,
            wx,
            11.0,
            wy + 130.0,
            wy + 250.0,
            4.6,
            ink(0xffe9a8),
            0.42,
        );
    }

    fn boats(&mut self, far: bool) {
        for (n, (x, z, size)) in [
            (-24.0, 250.0, 9.0),
            (40.0, 215.0, 10.0),
            (-2.0, 128.0, 9.0),
            (24.5, 88.0, 8.5),
            (-50.0, 96.0, 7.0),
        ]
        .into_iter()
        .enumerate()
        {
            if (z > TOWER.1) != far {
                continue;
            }
            let hit = self.hit(x, z);
            let (px, py) = self.at(x, 0.0, z);
            let k = LENS * size / z / 40.0;
            let c = |dark: u32, day: u32| ink(dark).to(ink(day), hit).css();
            let s = &mut self.s;
            // 40 long, 62 high.
            let p = |a: f64, b: f64| (px + a * k, py - b * k);
            s.oval(
                px,
                py + 0.8 * k,
                22.0 * k,
                1.6 * k,
                &ink(0x040a1c).css(),
                0.7,
            );
            s.poly(
                &[p(-21.0, 7.0), p(21.0, 8.0), p(16.0, 0.0), p(-17.0, 0.0)],
                &c(0x0b1732, 0x2f4257),
                1.0,
            );
            s.line(
                &[p(-20.6, 6.6), p(20.6, 7.6)],
                0.9 * k,
                &c(0x4a6ba3, 0xf5f2e6),
                0.9,
            );
            s.poly(
                &[p(-9.0, 7.4), p(-7.0, 12.0), p(5.0, 12.0), p(9.0, 7.6)],
                &c(0x1b3060, 0xf5f2e6),
                1.0,
            );
            s.line(
                &[p(1.0, 8.0), p(1.0, 62.0)],
                1.0 * k,
                &c(0x0b1732, 0x3a4756),
                1.0,
            );
            s.line(
                &[p(-20.0, 7.0), p(1.0, 61.0), p(20.0, 7.6)],
                0.35 * k,
                &c(0x3a5890, 0x5f6c7c),
                0.8,
            );
            s.line(
                &[p(0.0, 14.5), p(-16.0, 14.0)],
                2.4 * k,
                &c(0x2b4579, 0xffffff),
                1.0,
            );
            if n % 2 == 0 || hit > 0.0 {
                s.rect(
                    px - 5.0 * k,
                    py - 10.8 * k,
                    3.4 * k,
                    2.0 * k,
                    &LAMP.css(),
                    1.0,
                );
            }
            s.dot(
                px + 1.0 * k,
                py - 63.0 * k,
                0.95_f64.max(0.7 * k),
                &ink(0xfff0b8).css(),
                1.0,
            );
            glow(s, px + 1.0 * k, py - 63.0 * k, 9.0 * k, ink(0xffd98a), 0.6);
            let light = if hit > 0.0 {
                ink(0xf5f2e6)
            } else {
                ink(0x050c20)
            };
            shimmer(
                s,
                300 + n as u64,
                px,
                30.0 * k,
                py + 3.0 * k,
                py + 26.0 * k,
                2.6 * k.max(0.8),
                light,
                if hit > 0.0 { 0.30 } else { 0.4 },
            );
            shimmer(
                s,
                320 + n as u64,
                px + 1.0 * k,
                3.0 * k,
                py + 30.0 * k,
                py + 72.0 * k,
                3.2,
                ink(0xffd98a),
                0.4,
            );
        }
    }

    /// The shore at the right, with your three houses.
    fn headland(&mut self) {
        let w = self.s.w;
        let x0 = self.middle + HEADLAND;
        let shore = SEA + 44.0;
        // The beam passes over their roofs on its way out.
        let hit = self.hit_at(0.108);
        let ground = ink(0x0b1a3a).to(ink(0x51684e), hit * 0.8);
        let mut points = vec![(x0 - 70.0, shore + 2.0)];
        let mut x = x0 - 70.0;
        while x < w + 20.0 {
            let t = ((x - x0 + 70.0) / 150.0).min(1.0);
            let t = t * t * (3.0 - 2.0 * t);
            points.push((
                x,
                shore
                    - 24.0 * t
                    - ((x - x0) * 0.03).sin() * 2.4 * t
                    - ((x - x0 - 200.0).max(0.0) / 200.0).powi(2) * 26.0,
            ));
            x += 6.0;
        }
        points.push((w + 20.0, shore + 2.0));
        let fill = self.s.fade(
            (0.0, 1.0),
            &[
                (0.0, ground.lit(1.5), 1.0),
                (0.5, ground, 1.0),
                (1.0, ground.lit(0.6), 1.0),
            ],
        );
        self.s.poly(&points, &fill, 1.0);
        self.s
            .line(&points[1..points.len() - 1], 0.9, &ink(0x5c82bd).css(), 0.4);
        self.s
            .rect(x0 - 70.0, shore + 1.0, w, 1.2, &ink(0x5c82bd).css(), 0.35);
        let k = 5.2;
        let base = shore - 21.0;
        let mut number = 0;
        let left = x0 + 78.0;
        for ((at, wide, wall, gable), (color, edge, dim)) in [
            (0.0, 7.2, 9.2, 4.2),
            (7.2, 7.8, 13.2, 4.6),
            (15.0, 7.2, 9.8, 4.2),
        ]
        .into_iter()
        .zip([
            (0x4a84bd, 0xa9cdec, 0x2b6bb8),
            (0xffc81f, 0xffeeb0, 0xb58c1c),
            (0xd9553a, 0xf5b3a2, 0xa53a2e),
        ]) {
            let (x, wide, wall, gable) = (left + at * k, wide * k, wall * k, gable * k);
            let color = ink(dim).lit(0.86).to(ink(color).lit(0.92), hit);
            let edge = ink(edge).to(DUSK, 0.35 * (1.0 - hit));
            let front = [
                (x, base + 4.0),
                (x, base - wall),
                (x + wide / 2.0, base - wall - gable),
                (x + wide, base - wall),
                (x + wide, base + 4.0),
            ];
            self.s.line(&front[1..4], 2.0, &ink(0x0b1226).css(), 1.0);
            let fill = self.s.fade(
                (0.0, 1.0),
                &[(0.0, color.lit(1.15), 1.0), (1.0, color.lit(0.8), 1.0)],
            );
            self.s.poly(&front, &fill, 1.0);
            self.s.line(
                &[
                    (x + 1.0, base + 2.0),
                    (x + 1.0, base - wall + 0.8),
                    (x + wide / 2.0, base - wall - gable + 2.0),
                ],
                0.9,
                &edge.css(),
                0.9,
            );
            let floors = if wall > 60.0 { 2 } else { 1 };
            for floor in 0..floors {
                for side in 0..2 {
                    let lit = number < self.now.lit;
                    number += 1;
                    let (a, b) = (
                        x + wide * (0.2 + 0.38 * f64::from(side)),
                        base - wall + 7.0 + 21.0 * f64::from(floor),
                    );
                    let pane = if lit { LAMP } else { ink(0x17243f) };
                    self.s.rect(
                        a - 0.8,
                        b - 0.8,
                        1.7 * k + 1.6,
                        2.2 * k + 1.6,
                        &color.lit(1.3).css(),
                        0.7,
                    );
                    self.s.rect(a, b, 1.7 * k, 2.2 * k, &pane.css(), 1.0);
                    self.s
                        .rect(a + 0.85 * k - 0.4, b, 0.8, 2.2 * k, &color.css(), 0.8);
                    if lit {
                        glow(&mut self.s, a + 4.4, b + 5.7, 20.0, ink(0xffc75a), 0.5);
                        shimmer(
                            &mut self.s,
                            500 + number as u64,
                            a + 4.4,
                            9.0,
                            shore + 6.0,
                            shore + 120.0,
                            4.4,
                            ink(0xf5bd55),
                            0.55,
                        );
                    }
                }
            }
            self.s.rect(
                x + wide * 0.36,
                base - 3.6 * k,
                2.4 * k,
                3.6 * k + 3.0,
                &ink(0x10172b).css(),
                1.0,
            );
            if self.now.back && floors == 2 {
                // The lamp over the door of the one in the middle.
                let (x, y) = (x + wide * 0.36 + 1.2 * k, base - 3.6 * k - 3.0);
                self.s.dot(x, y, 1.5, &ink(0xfff0b8).css(), 1.0);
                glow(&mut self.s, x, y + 3.0, 30.0, ink(0xffc75a), 0.55);
            }
        }
        // Trees beside them.
        for (x, r) in [
            (left - 17.0, 12.0),
            (left + 22.2 * k + 16.0, 14.0),
            (left + 22.2 * k + 37.0, 10.0),
        ] {
            let green = ink(0x14304a).to(ink(0x5d8f4b), hit);
            self.s
                .rect(x - 1.0, base - r, 2.0, r + 4.0, &ink(0x0b1226).css(), 1.0);
            self.s.dot(x, base - r * 1.7, r, &green.lit(0.8).css(), 1.0);
            self.s
                .dot(x - r * 0.18, base - r * 1.85, r * 0.78, &green.css(), 1.0);
            self.s.dot(
                x - r * 0.32,
                base - r * 2.05,
                r * 0.45,
                &green.lit(1.25).css(),
                1.0,
            );
        }
        // Their reflection.
        for (n, (at, color)) in [(0.16, 0x2b6bb8), (0.5, 0xb58c1c), (0.84, 0xa53a2e)]
            .into_iter()
            .enumerate()
        {
            let color = ink(color).to(DUSK, 0.3 * (1.0 - hit)).lit(1.0 + 0.5 * hit);
            shimmer(
                &mut self.s,
                90 + n as u64,
                left + 22.2 * k * at,
                26.0,
                shore + 7.0,
                shore + 74.0,
                4.2,
                color,
                0.45,
            );
        }
    }
}
