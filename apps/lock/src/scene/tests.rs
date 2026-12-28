use super::*;

/// Where one unit of a drawing is one pixel.
const SIZE: (u32, u32) = (1280, 720);
const DRAWN: [Scene; 3] = [Scene::DomaStreet, Scene::Village, Scene::Lighthouse];

/// As in the pictures that the owner has chosen from: a day in spring, and no window with a mind of its own.
fn at(hour: u32, minute: u32, awake: f64) -> Moment {
    Moment {
        hour: f64::from(hour) + f64::from(minute) / 60.0,
        awake,
        minute: None,
        sun: (6.0, 19.6),
        winter: false,
        aside: 0,
        back: false,
        lit: 0,
    }
}

fn picture(shows: Scene, now: &Moment) -> Picture {
    paint(shows, SIZE.0, SIZE.1, now).unwrap()
}

#[track_caller]
fn assert_color(picture: &Picture, (x, y): (u32, u32), color: [u8; 3], what: &str) {
    let [r, g, b, _] = picture.pixel(x, y);
    let near = |is: u8, wanted: u8| is.abs_diff(wanted) <= 14;
    let is_it = near(r, color[0]) && near(g, color[1]) && near(b, color[2]);
    assert!(is_it, "{what}: {:?} instead of {color:?}", [r, g, b]);
}

/// The colors are those of the approved pictures, taken from the files.
#[test]
fn your_houses_are_blue_yellow_and_red() {
    let night = at(22, 10, 0.55);
    for (shows, now, houses) in [
        (
            Scene::DomaStreet,
            night,
            [
                ((280, 583), [39, 97, 166]),
                ((297, 600), [145, 113, 27]),
                ((363, 583), [146, 53, 43]),
            ],
        ),
        (
            Scene::Village,
            at(13, 20, 0.5),
            [
                ((868, 430), [74, 133, 190]),
                ((900, 430), [241, 202, 31]),
                ((945, 470), [217, 86, 58]),
            ],
        ),
        (
            Scene::Lighthouse,
            night,
            [
                ((1118, 430), [35, 86, 148]),
                ((1135, 440), [135, 104, 21]),
                ((1172, 440), [126, 44, 35]),
            ],
        ),
    ] {
        let picture = picture(shows, &now);
        for ((place, color), name) in houses.into_iter().zip(["blue", "yellow", "red"]) {
            assert_color(&picture, place, color, &format!("{shows:?}, {name}"));
        }
    }
}

/// The windows of the three houses in the street, from the left.
const WINDOWS_THERE: [(u32, u32); YOUR_WINDOWS] = [
    (241, 559),
    (263, 559),
    (303, 523),
    (327, 523),
    (303, 558),
    (327, 558),
    (368, 553),
    (390, 553),
];

fn lit_windows(picture: &Picture) -> Vec<bool> {
    let is_lit = |(x, y): (u32, u32)| {
        let [r, g, _, _] = picture.pixel(x + 3, y + 8);
        r > 220 && g > 170
    };
    WINDOWS_THERE.into_iter().map(is_lit).collect()
}

/// Nobody across the room learns how long a password is.
#[test]
fn each_letter_lights_two_windows_until_all_of_them_are_lit() {
    let nobody = at(22, 10, 0.55);
    assert_eq!(
        lit_windows(&picture(Scene::DomaStreet, &nobody)),
        [false; 8]
    );
    for (letters, lit) in [(0, 0), (1, 2), (3, 6), (4, 8), (40, 8)] {
        let windows = lit_windows(&picture(Scene::DomaStreet, &nobody.with_letters(letters)));
        let wanted: Vec<bool> = (0..8).map(|n| n < lit).collect();
        assert_eq!(windows, wanted, "{letters} letters");
    }
    for shows in DRAWN {
        let [four, forty] = [4, 40].map(|letters| picture(shows, &nobody.with_letters(letters)));
        assert!(four == forty, "{shows:?} tells how long a password is");
        let [none, dark] = [nobody.with_letters(0), nobody].map(|now| picture(shows, &now));
        assert!(none != dark, "{shows:?} has no lamp for whoever comes back");
    }
}

/// With each letter, only this part is made again.
#[test]
fn the_part_with_your_houses_is_the_same_as_in_the_whole_picture() {
    for shows in DRAWN {
        for (width, height) in [SIZE, (1920, 1080), (700, 1100)] {
            let dark = Moment {
                aside: 17,
                ..at(22, 10, 0.55)
            };
            let lit = dark.with_letters(3);
            let part = yours(shows, width, height, &dark).unwrap();
            let [before, whole] = [dark, lit].map(|now| paint(shows, width, height, &now).unwrap());
            let small = paint_part(shows, width, height, &lit, part).unwrap();
            for (n, (a, b)) in before.pixels.iter().zip(whole.pixels.iter()).enumerate() {
                let (x, y) = (n as i32 % width as i32, n as i32 / width as i32);
                let inside = x >= part.x && x < part.right() && y >= part.y && y < part.bottom();
                let shown = match inside {
                    true => &small.pixels[((y - part.y) * part.width + x - part.x) as usize],
                    false => a,
                };
                let same = (0..3).all(|n| shown[n].abs_diff(b[n]) <= 10);
                assert!(
                    same,
                    "{shows:?} {width} at {x} {y}: {shown:?} instead of {b:?}"
                );
            }
        }
    }
}

/// The clock on the town hall is right.
#[test]
fn the_hands_of_the_clock_show_the_time() {
    const MIDDLE: (f64, f64) = (902.0, 407.0);
    for (hour, minute) in [(22, 10), (3, 15), (6, 50), (12, 0), (19, 35)] {
        let now = at(hour, minute, 0.5);
        let picture = picture(Scene::DomaStreet, &now);
        let is_dark = |turn: f64, far: f64| {
            let angle = turn * std::f64::consts::TAU;
            let (x, y) = (MIDDLE.0 + angle.sin() * far, MIDDLE.1 - angle.cos() * far);
            let [r, ..] = picture.pixel(x as u32, y as u32);
            r < 140
        };
        let hands = [now.hour / 12.0, now.hour.fract()];
        assert!(is_dark(hands[0], 8.0), "{hour}:{minute}: the hour");
        assert!(is_dark(hands[1], 14.5), "{hour}:{minute}: the minute");
        // Where neither of them is, there is only the face.
        let wrong = (0..12).map(|n| f64::from(n) / 12.0 + 0.04).filter(|turn| {
            let away = |hand: f64| ((turn - hand).rem_euclid(1.0) - 0.5).abs() < 0.44;
            hands.into_iter().all(away) && is_dark(*turn, 14.5)
        });
        assert_eq!(wrong.count(), 0, "{hour}:{minute}: too many hands");
    }
}

/// Not more and hardly ever less than one goes on or off, and the town sleeps at night.
#[test]
fn every_minute_one_window_changes() {
    let lit = |minutes: u16| {
        let hour = f64::from(minutes) / 60.0;
        let now = Moment {
            minute: Some(minutes),
            awake: awake(hour),
            ..at(0, 0, 0.0)
        };
        (1..=WINDOWS as u64)
            .filter(|n| now.is_lit(*n, 7919))
            .collect::<Vec<_>>()
    };
    let mut quiet = 0;
    for minute in 1..1440 {
        let (before, after) = (lit(minute - 1), lit(minute));
        let changes = before.iter().filter(|n| !after.contains(n)).count()
            + after.iter().filter(|n| !before.contains(n)).count();
        assert!(changes <= 6, "{changes} windows at once in minute {minute}");
        quiet += usize::from(changes == 0);
    }
    assert!(quiet < 40, "nothing happened in {quiet} minutes");
    let part = |hour: u16| lit(60 * hour).len() as f64 / WINDOWS;
    assert!(part(19) > 0.75 && part(3) < 0.15 && (0.4..0.7).contains(&part(22)));
}

/// What is lit for one evening doesn't jump about when everything moves aside by a pixel.
#[test]
fn a_step_aside_moves_the_whole_street() {
    let now = at(22, 10, 0.55);
    let before = picture(Scene::DomaStreet, &now);
    let after = picture(Scene::DomaStreet, &Moment { aside: 40, ..now });
    // The fronts, without the sky and the water, which stay.
    let mut other = 0;
    for y in 560..620 {
        for x in 0..1240 {
            let (a, b) = (before.pixel(x, y), after.pixel(x + 40, y));
            other += usize::from((0..3).any(|n| a[n].abs_diff(b[n]) > 12));
        }
    }
    assert!(other < 200, "{other} pixels are different");
    let steps: Vec<u16> = [0, 1, 59, 60, 61, 119, 120, 1439].map(aside).into();
    assert_eq!(steps, [0, 1, 59, 60, 59, 1, 0, 1]);
}

/// A band is a step that a whole row takes at once.
#[test]
fn the_sky_has_no_bands() {
    for shows in [Scene::DomaStreet, Scene::Lighthouse] {
        let sky = paint(shows, 1920, 1080, &at(3, 15, 0.05)).unwrap();
        let mean = |y: u32| {
            let mut row: Vec<u8> = (900..1300).map(|x| sky.pixel(x, y)[2]).collect();
            row.sort_unstable();
            // Without the stars.
            let middle = &row[..row.len() - 40];
            middle.iter().map(|blue| f64::from(*blue)).sum::<f64>() / middle.len() as f64
        };
        let rows: Vec<f64> = (120..420).map(mean).collect();
        let step = rows
            .windows(2)
            .map(|two| (two[1] - two[0]).abs())
            .fold(0.0, f64::max);
        assert!(step < 0.7, "{shows:?}: a step of {step}");
    }
}

/// It is the same light as in the approved pictures, only at the hours of today.
#[test]
fn the_village_is_dark_after_sunset() {
    let bright = |hour: u32, sun: (f64, f64)| {
        let picture = paint(
            Scene::Village,
            320,
            180,
            &Moment {
                sun,
                ..at(hour, 0, 0.0)
            },
        )
        .unwrap();
        let sum: u64 = picture
            .pixels
            .iter()
            .map(|[r, g, b, _]| u64::from(*r) + u64::from(*g) + u64::from(*b))
            .sum();
        sum / picture.pixels.len() as u64 / 3
    };
    let (winter, summer) = ((8.3, 16.0), (4.7, 21.5));
    assert!(bright(12, winter) > 110 && bright(12, summer) > 110);
    assert!(bright(18, winter) < 80, "at six in winter it is night");
    assert!(bright(18, summer) > 110, "and in summer it isn't");
    assert!(bright(7, winter) < 80 && bright(7, summer) > 110);
}

/// Whatever display there is and whenever: a mistake here ends the lock screen.
#[test]
fn every_minute_can_be_drawn_in_every_size() {
    let berlin = |time: &str| Clock::at(&format!("{time}+01:00[Europe/Berlin]").parse().unwrap());
    for shows in DRAWN {
        for (n, (width, height)) in [(1, 1), (3, 700), (900, 120), (90, 160), (160, 90)]
            .into_iter()
            .enumerate()
        {
            for hour in (0..24).skip(n % 3).step_by(5) {
                let now = Moment::at(&berlin(&format!(
                    "2026-12-27T{hour:02}:{:02}:00",
                    59 - hour
                )));
                let made = paint(shows, width, height, &now.with_letters(hour));
                assert!(made.is_some(), "{shows:?} {width} x {height} at {hour}");
                if let Some(part) = yours(shows, width, height, &now) {
                    paint_part(shows, width, height, &now, part);
                }
            }
        }
    }
    let clock = berlin("2026-12-27T22:10:00");
    assert!(paint(Scene::Village, 900, 4, &Moment::at(&clock)).is_none());
    assert!(paint(Scene::Blue, 10, 10, &Moment::at(&clock)).is_none());
}
