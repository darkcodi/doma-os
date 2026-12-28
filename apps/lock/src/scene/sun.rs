//! When the sun rises and sets. Worked out from the time zone and the date, because Doma asks nobody on the internet where it is.

use crate::clock::Clock;
use std::collections::HashMap;
use std::f64::consts::TAU;
use std::path::PathBuf;
use std::sync::OnceLock;

/// Where somebody with this time zone lives, more or less: in the city that it is named after.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Place {
    north: f64,
    east: f64,
    /// Hours from the time of the world to the clock here.
    ahead: f64,
}

/// The cities of all time zones, from the table that comes with them.
fn cities() -> &'static HashMap<String, (f64, f64)> {
    static CITIES: OnceLock<HashMap<String, (f64, f64)>> = OnceLock::new();
    CITIES.get_or_init(|| {
        let own = std::env::var_os("TZDIR").map(PathBuf::from);
        let usual = ["/etc/zoneinfo", "/usr/share/zoneinfo"].map(PathBuf::from);
        let table = own
            .into_iter()
            .chain(usual)
            .find_map(|folder| std::fs::read_to_string(folder.join("zone.tab")).ok());
        read(&table.unwrap_or_default())
    })
}

/// Lines such as `DE +5230+01322 Europe/Berlin most of Germany`, with tabs between them.
fn read(table: &str) -> HashMap<String, (f64, f64)> {
    let lines = table.lines().filter(|line| !line.starts_with('#'));
    lines
        .filter_map(|line| {
            let mut columns = line.split('\t').skip(1);
            let place = columns.next()?;
            let east = place.rfind(['+', '-']).filter(|at| *at > 0)?;
            let (north, east) = (place.get(..east)?, place.get(east..)?);
            Some((
                columns.next()?.to_owned(),
                (degrees(north, 2)?, degrees(east, 3)?),
            ))
        })
        .collect()
}

/// `+5230` or `-0332748`, with so many digits for the whole degrees.
fn degrees(text: &str, whole: usize) -> Option<f64> {
    let (sign, digits) = text.split_at_checked(1)?;
    let (whole, rest) = digits.split_at_checked(whole)?;
    let part = |text: Option<&str>| text.map_or(Some(0.0), |text| text.parse::<f64>().ok());
    let minutes = part(rest.get(..2))?;
    let seconds = part(rest.get(2..4))?;
    let all = whole.parse::<f64>().ok()? + minutes / 60.0 + seconds / 3600.0;
    Some(if sign == "-" { -all } else { all })
}

impl Place {
    pub fn of(clock: &Clock) -> Place {
        let ahead = f64::from(clock.ahead) / 60.0;
        let city = clock.zone.as_ref().and_then(|zone| cities().get(zone));
        // Without a city, only the clock says how far east it is. Most people live about as far north as this.
        let (north, east) = city.copied().unwrap_or((40.0, 15.0 * ahead));
        Place { north, east, ahead }
    }

    /// When the sun rises and when it sets on this day of the year, in hours on the clock here. To a few minutes. Where it doesn't set
    /// at all, or doesn't rise, a little is left of the night or of the day.
    pub fn sun(&self, day: u16) -> (f64, f64) {
        let day = f64::from(day);
        let tilt = -23.44_f64.to_radians() * (TAU / 365.0 * (day + 10.0)).cos();
        let b = TAU / 364.0 * (day - 81.0);
        // How many minutes the sun is early, because the way around it isn't round.
        let early = 9.87 * (2.0 * b).sin() - 7.53 * b.cos() - 1.5 * b.sin();
        let north = self.north.to_radians();
        // The air bends the light, and the sun isn't a point.
        let edge = (-0.833_f64).to_radians().sin();
        let half = (edge - north.sin() * tilt.sin()) / (north.cos() * tilt.cos());
        let half = (half.clamp(-1.0, 1.0).acos() / TAU * 24.0).clamp(0.5, 11.5);
        let noon = 12.0 - self.east / 15.0 - early / 60.0 + self.ahead;
        (noon - half, noon + half)
    }

    /// Whether there can be snow. The calendar says so and not the weather.
    pub fn is_winter(&self, day: u16) -> bool {
        // December, January and February, and half a year later in the south.
        let is_north_winter = !(60..335).contains(&day);
        let is_south_winter = (152..244).contains(&day);
        match self.north {
            north if north >= COLD => is_north_winter,
            north if north <= -COLD => is_south_winter,
            _ => false,
        }
    }
}

/// From here on it snows in most winters. Between Naples and Rome.
const COLD: f64 = 41.0;

#[cfg(test)]
mod tests {
    use super::*;

    fn at(time: &str) -> Clock {
        Clock::at(&time.parse().unwrap())
    }

    fn written(hour: f64) -> String {
        let minutes = (hour * 60.0).round() as i64;
        format!(
            "{:02}:{:02}",
            minutes.div_euclid(60),
            minutes.rem_euclid(60)
        )
    }

    #[test]
    fn the_table_of_the_zones_says_where_they_are() {
        let table = "# a comment\nDE\t+5230+01322\tEurope/Berlin\tmost of Germany\nAU\t-3352+15113\tAustralia/Sydney\n\
                     US\t+404251-0740023\tAmerica/New_York\tEastern\nXX\tnonsense\tA/B\n";
        let cities = read(table);
        assert_eq!(cities.len(), 3);
        assert_eq!(cities["Europe/Berlin"], (52.5, 13.0 + 22.0 / 60.0));
        assert_eq!(
            cities["Australia/Sydney"],
            (-33.0 - 52.0 / 60.0, 151.0 + 13.0 / 60.0)
        );
        let (north, east) = cities["America/New_York"];
        assert!((north - 40.714).abs() < 0.001 && (east + 74.006).abs() < 0.001);
    }

    /// Against an almanac. A few minutes don't matter to a picture.
    #[test]
    fn the_sun_rises_when_it_does() {
        let berlin = |day: u16, ahead: f64| {
            Place {
                north: 52.5,
                east: 13.37,
                ahead,
            }
            .sun(day)
        };
        let sydney = Place {
            north: -33.87,
            east: 151.22,
            ahead: 10.0,
        };
        let singapore = Place {
            north: 1.28,
            east: 103.85,
            ahead: 8.0,
        };
        for ((rise, set), almanac) in [
            (berlin(361, 1.0), (8.28, 15.98)),
            (berlin(172, 2.0), (4.72, 21.55)),
            (berlin(80, 1.0), (6.12, 18.33)),
            (sydney.sun(172), (7.0, 16.9)),
            (singapore.sun(361), (7.05, 19.1)),
        ] {
            assert!(
                (rise - almanac.0).abs() < 0.12 && (set - almanac.1).abs() < 0.12,
                "{} {} instead of {} {}",
                written(rise),
                written(set),
                written(almanac.0),
                written(almanac.1)
            );
        }
        // Tromsø: no night in June, and no day in December.
        let north = Place {
            north: 69.65,
            east: 18.96,
            ahead: 1.0,
        };
        let long = |(rise, set): (f64, f64)| set - rise;
        assert_eq!((long(north.sun(172)), long(north.sun(355))), (23.0, 1.0));
    }

    #[test]
    fn a_zone_without_a_city_still_has_a_day() {
        let utc = Place::of(&at("2026-06-21T12:00:00+00:00[UTC]"));
        assert_eq!((utc.east, utc.ahead), (0.0, 0.0));
        let (rise, set) = utc.sun(172);
        assert!((4.0..5.0).contains(&rise) && (19.0..20.0).contains(&set));
    }

    #[test]
    fn snow_lies_in_winter_where_it_is_cold() {
        let snows = |north: f64, day: u16| {
            Place {
                north,
                east: 0.0,
                ahead: 0.0,
            }
            .is_winter(day)
        };
        assert!(snows(52.5, 361) && snows(52.5, 15) && !snows(52.5, 100) && !snows(52.5, 200));
        assert!(snows(-45.0, 200) && !snows(-45.0, 361));
        assert!(!snows(1.3, 361) && !snows(38.7, 361));
    }
}
