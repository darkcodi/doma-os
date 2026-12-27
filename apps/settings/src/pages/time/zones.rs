//! Time zones as people look for them: by a city, a country, an abbreviation or the difference to UTC.
//!
//! The database only has names such as `America/Los_Angeles`. What goes with them comes from three of its own tables, if they
//! are there: the country, what the zone is called within it, and the older names.

use jiff::Timestamp;
use jiff::tz::{Offset, TimeZone};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

/// One line of the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Zone {
    /// As the profile has it: `America/Los_Angeles`.
    pub key: String,
    /// `Los Angeles`.
    pub city: String,
    /// The country, or the part of the world if nobody knows the country. Empty for UTC.
    pub area: String,
    /// The difference to UTC now.
    pub offset: Offset,
    /// What the clocks there are called over the year, and the letters of the country: `pst`, `pdt`, `us`.
    short: Vec<String>,
    /// Whatever else leads here.
    words: Vec<String>,
    /// Another one of the same country is meant more often.
    minor: bool,
    /// It isn't in the list, because nobody lives by it: `Etc/GMT+5`.
    hidden: bool,
}

impl Zone {
    /// `Los Angeles, United States`.
    pub fn place(&self) -> String {
        match self.area.as_str() {
            "" => self.city.clone(),
            area => format!("{}, {area}", self.city),
        }
    }
}

/// All of them, in the order of their cities.
#[derive(Debug, Clone, Default)]
pub struct Zones {
    zones: Vec<Zone>,
    /// Older names, and which one they stand for.
    older: HashMap<String, String>,
}

/// The tables of the time zone database, as text. Empty if they aren't there.
#[derive(Debug, Clone, Default)]
pub struct Tables {
    /// `zone.tab`: the country and the comment of each zone.
    pub places: String,
    /// `iso3166.tab`: the names of the countries.
    pub countries: String,
    /// `tzdata.zi`: which name is only another one for which.
    pub links: String,
}

impl Tables {
    /// Reads files, so not on the thread of the window.
    pub fn read() -> Tables {
        let own = std::env::var_os("TZDIR").map(PathBuf::from);
        let usual = ["/etc/zoneinfo", "/usr/share/zoneinfo"].map(PathBuf::from);
        let folder = own
            .into_iter()
            .chain(usual)
            .find(|folder| folder.join("zone.tab").is_file())
            .unwrap_or_default();
        let read = |name: &str| std::fs::read_to_string(folder.join(name)).unwrap_or_default();
        Tables {
            places: read("zone.tab"),
            countries: read("iso3166.tab"),
            links: read("tzdata.zi"),
        }
    }
}

/// The parts of the world that names begin with.
const WORLD: [(&str, &str); 10] = [
    ("Africa", "Africa"),
    ("America", "America"),
    ("Antarctica", "Antarctica"),
    ("Arctic", "Arctic"),
    ("Asia", "Asia"),
    ("Atlantic", "Atlantic Ocean"),
    ("Australia", "Australia"),
    ("Europe", "Europe"),
    ("Indian", "Indian Ocean"),
    ("Pacific", "Pacific Ocean"),
];

/// What people say for some countries.
const COUNTRIES: [(&str, &str); 7] = [
    ("AE", "uae emirates"),
    ("CZ", "czech republic"),
    ("GB", "uk england scotland wales great"),
    ("KR", "south korea"),
    ("NL", "holland"),
    ("TR", "turkey"),
    ("US", "usa america"),
];

/// Large cities that have no zone of their own name, and where their time is.
const CITIES: [(&str, &str); 36] = [
    ("Africa/Casablanca", "rabat marrakesh"),
    ("Africa/Johannesburg", "cape town durban pretoria"),
    ("Africa/Lagos", "abuja"),
    ("America/Bogota", "medellin cali"),
    (
        "America/Chicago",
        "houston dallas austin san antonio new orleans minneapolis nashville",
    ),
    ("America/Denver", "salt lake city albuquerque colorado"),
    ("America/Edmonton", "calgary"),
    ("America/Guayaquil", "quito"),
    (
        "America/Los_Angeles",
        "san francisco seattle san diego las vegas portland san jose sacramento oakland california",
    ),
    ("America/Mexico_City", "guadalajara puebla"),
    (
        "America/New_York",
        "boston washington miami atlanta philadelphia orlando",
    ),
    ("America/Sao_Paulo", "rio de janeiro brasilia"),
    ("America/Toronto", "montreal ottawa quebec"),
    ("Asia/Dubai", "abu dhabi"),
    ("Asia/Ho_Chi_Minh", "hanoi"),
    ("Asia/Karachi", "islamabad lahore"),
    (
        "Asia/Kolkata",
        "mumbai delhi bangalore bengaluru chennai hyderabad",
    ),
    ("Asia/Riyadh", "jeddah mecca"),
    ("Asia/Seoul", "busan"),
    ("Asia/Shanghai", "beijing shenzhen guangzhou"),
    ("Asia/Tokyo", "osaka kyoto yokohama"),
    ("Europe/Amsterdam", "rotterdam the hague"),
    (
        "Europe/Berlin",
        "munich munchen hamburg frankfurt cologne koln stuttgart dusseldorf leipzig",
    ),
    ("Europe/Istanbul", "ankara izmir"),
    ("Europe/Kyiv", "lviv odesa kharkiv"),
    ("Europe/Lisbon", "porto"),
    ("Europe/London", "manchester edinburgh glasgow birmingham"),
    ("Europe/Madrid", "barcelona valencia seville"),
    ("Europe/Moscow", "saint petersburg"),
    ("Europe/Oslo", "bergen"),
    ("Europe/Paris", "lyon marseille nice toulouse"),
    ("Europe/Rome", "milan naples turin florence venice"),
    ("Europe/Stockholm", "gothenburg malmo"),
    ("Europe/Warsaw", "krakow gdansk wroclaw"),
    ("Europe/Zurich", "geneva basel bern"),
    ("Pacific/Auckland", "wellington christchurch"),
];

impl Zones {
    /// Puts together what is known about these names. Opens a file for each, so not on the thread of the window.
    pub fn new(names: &[String], tables: &Tables, now: Timestamp) -> Zones {
        let countries: HashMap<&str, &str> = lines(&tables.countries)
            .filter_map(|line| line.split_once('\t'))
            .collect();
        // Name, letters of the country, comment.
        let places: HashMap<&str, (&str, &str)> = lines(&tables.places)
            .filter_map(|line| {
                let mut parts = line.split('\t');
                let (letters, _, name) = (parts.next()?, parts.next()?, parts.next()?);
                Some((name, (letters, parts.next().unwrap_or_default())))
            })
            .collect();
        let links: HashMap<&str, &str> = lines(&tables.links)
            .filter_map(|line| {
                let mut parts = line.strip_prefix("L ")?.split(' ');
                let target = parts.next()?;
                Some((parts.next()?, target))
            })
            .collect();
        let world = |name: &str| WORLD.iter().any(|(first, _)| Some(*first) == part(name));
        let listed: HashSet<&str> = names
            .iter()
            .map(String::as_str)
            .filter(|name| {
                *name == UTC
                    || match places.is_empty() {
                        true => world(name),
                        false => places.contains_key(name),
                    }
            })
            .collect();

        let mut older = HashMap::new();
        let mut leads: HashMap<&str, Vec<String>> = HashMap::new();
        for name in names {
            let mut target = links.get(name.as_str()).copied();
            if listed.contains(name.as_str()) {
                continue;
            }
            // From one older name to the next.
            while let Some(next) = target
                && !listed.contains(next)
            {
                target = links.get(next).copied();
            }
            let home = target.or_else(|| is_utc(name).then_some(UTC));
            if let Some(home) = home.filter(|home| listed.contains(home)) {
                older.insert(name.clone(), home.to_owned());
                leads.entry(home).or_default().extend(words(name));
            }
        }

        let year = now.to_zoned_datetime(TimeZone::UTC).year();
        let seasons = [1, 7].map(|month| {
            let day = jiff::civil::date(year, month, 1).to_zoned_datetime(TimeZone::UTC);
            day.map_or(now, |day| day.timestamp())
        });
        let mut zones: Vec<Zone> = Vec::new();
        for name in names {
            if older.contains_key(name) || name == "Factory" {
                continue;
            }
            let Ok(zone) = TimeZone::get(name) else {
                continue;
            };
            let (letters, comment) = places.get(name.as_str()).copied().unwrap_or_default();
            let area = match countries.get(letters) {
                Some(country) => (*country).to_owned(),
                None => WORLD
                    .iter()
                    .find(|(first, _)| Some(*first) == part(name))
                    .map(|(_, area)| (*area).to_owned())
                    .unwrap_or_default(),
            };
            let mut short: Vec<String> = seasons
                .iter()
                .map(|at| fold(zone.to_offset_info(*at).abbreviation()))
                .filter(|short| short.starts_with(|c: char| c.is_ascii_alphabetic()))
                .collect();
            short.extend((!letters.is_empty()).then(|| fold(letters)));
            let mut more = words(comment);
            more.extend(leads.remove(name.as_str()).unwrap_or_default());
            let other = |table: &[(&str, &str)], key: &str| {
                let found = table.iter().find(|(own, _)| *own == key);
                found.map(|(_, more)| words(more)).unwrap_or_default()
            };
            more.extend(other(&COUNTRIES, letters));
            more.extend(other(&CITIES, name));
            more.extend(words(name));
            zones.push(Zone {
                city: city(name, &area),
                area,
                offset: zone.to_offset(now),
                short,
                words: more,
                // "Eastern - MI (most areas)" is a part of what "Eastern (most areas)" is.
                minor: comment.contains(" - "),
                hidden: !listed.contains(name.as_str()),
                key: name.clone(),
            });
        }
        zones.sort_by_cached_key(|zone| (fold(&zone.city), zone.key.clone()));
        Zones { zones, older }
    }

    /// All that this computer has.
    pub fn load(names: Vec<String>, now: Timestamp) -> Zones {
        let names = match names.is_empty() {
            // The computer doesn't say, but the program can read the database, too.
            true => names_here(),
            false => names,
        };
        Zones::new(&names, &Tables::read(), now)
    }

    /// The one with this name, also if it is an older name.
    pub fn get(&self, key: &str) -> Option<&Zone> {
        let key = self.older.get(key).map_or(key, String::as_str);
        self.zones.iter().find(|zone| zone.key == key)
    }

    pub fn at(&self, at: usize) -> Option<&Zone> {
        self.zones.get(at)
    }

    /// The places of those that fit to what was typed, the best first. All of them if that is nothing.
    pub fn find(&self, typed: &str) -> Vec<usize> {
        let wanted = words(typed);
        let offset = read_offset(typed);
        if typed.trim().is_empty() {
            let shown = self.zones.iter().enumerate();
            return shown.filter(|(_, z)| !z.hidden).map(|(at, _)| at).collect();
        }
        if wanted.is_empty() {
            return Vec::new();
        }
        let mut found: Vec<(u8, bool, usize)> = Vec::new();
        for (at, zone) in self.zones.iter().enumerate() {
            let rank = match offset {
                Some(offset) => (zone.offset == offset && !zone.hidden).then_some(0),
                None => zone.rank(&wanted),
            };
            found.extend(rank.map(|rank| (rank, zone.minor, at)));
        }
        found.sort();
        found.into_iter().map(|(.., at)| at).collect()
    }
}

/// The names that this program finds by itself.
pub fn names_here() -> Vec<String> {
    let names = jiff::tz::db().available();
    names.map(|name| name.as_str().to_owned()).collect()
}

impl Zone {
    /// How well it fits, 0 is best. `None` if it doesn't.
    fn rank(&self, wanted: &[String]) -> Option<u8> {
        let every = |there: &[String]| {
            let begins = |want: &String| there.iter().any(|word| word.starts_with(want.as_str()));
            wanted.iter().all(begins)
        };
        if self.hidden {
            // The signs in these names mean the opposite of what people think.
            let known = !self.key.starts_with("Etc/") && every(&self.words);
            return known.then_some(5);
        }
        let (city, area) = (words(&self.city), words(&self.area));
        if city.join(" ").starts_with(&wanted.join(" ")) {
            return Some(0);
        }
        if let [one] = wanted
            && self.short.contains(one)
        {
            return Some(1);
        }
        if every(&city) {
            return Some(2);
        }
        if every(&area) {
            return Some(3);
        }
        let all: Vec<String> = [&city, &area, &self.short, &self.words]
            .into_iter()
            .flatten()
            .cloned()
            .collect();
        every(&all).then_some(4)
    }
}

const UTC: &str = "UTC";

fn is_utc(name: &str) -> bool {
    let name = name.strip_prefix("Etc/").unwrap_or(name);
    matches!(name, "UTC" | "UCT" | "Universal" | "Zulu")
}

fn lines(table: &str) -> impl Iterator<Item = &str> {
    table.lines().filter(|line| !line.starts_with('#'))
}

/// What stands before the first `/`.
fn part(name: &str) -> Option<&str> {
    name.split_once('/').map(|(first, _)| first)
}

/// `Los Angeles`, and `Knox, Indiana` where a part of a country stands between.
fn city(name: &str, country: &str) -> String {
    let readable = |part: &str| match part {
        "Sao_Paulo" => "São Paulo".to_owned(),
        "Ho_Chi_Minh" => "Ho Chi Minh City".to_owned(),
        "DumontDUrville" => "Dumont d'Urville".to_owned(),
        part => match part.strip_prefix("St_") {
            Some(saint) => format!("St. {}", saint.replace('_', " ")),
            None => part.replace('_', " "),
        },
    };
    let parts: Vec<&str> = name.split('/').collect();
    match parts.as_slice() {
        [_, region, city] if readable(region) != country => {
            format!("{}, {}", readable(city), readable(region))
        }
        [.., city] => readable(city),
        [] => String::new(),
    }
}

/// In small letters and without accents, so that `zürich` and `Zurich` are the same.
fn fold(text: &str) -> String {
    let plain = |c: char| match c {
        'à'..='å' => 'a',
        'ç' => 'c',
        'è'..='ë' => 'e',
        'ì'..='ï' => 'i',
        'ñ' => 'n',
        'ò'..='ö' | 'ø' => 'o',
        'ù'..='ü' => 'u',
        'ł' => 'l',
        c => c,
    };
    text.chars()
        .flat_map(char::to_lowercase)
        .map(plain)
        .collect()
}

fn words(text: &str) -> Vec<String> {
    let folded = fold(text);
    let words = folded.split(|c: char| !c.is_alphanumeric());
    words
        .filter(|word| !word.is_empty())
        .map(str::to_owned)
        .collect()
}

/// `UTC+1`, `gmt-8`, `+5:30`.
fn read_offset(typed: &str) -> Option<Offset> {
    let typed = typed.trim().to_lowercase().replace('\u{2212}', "-");
    let rest = typed
        .strip_prefix("utc")
        .or_else(|| typed.strip_prefix("gmt"))
        .unwrap_or(&typed)
        .trim_start();
    let (sign, rest) = match rest.split_at_checked(1)? {
        ("+", rest) => (1, rest),
        ("-", rest) => (-1, rest),
        _ => return None,
    };
    let (hours, minutes) = rest.split_once(':').unwrap_or((rest, "0"));
    let (hours, minutes): (i32, i32) = (hours.trim().parse().ok()?, minutes.parse().ok()?);
    let there = (0..=14).contains(&hours) && (0..60).contains(&minutes);
    let seconds = sign * (hours * 3600 + minutes * 60);
    there.then(|| Offset::from_seconds(seconds).ok()).flatten()
}

/// The difference to UTC as people write it: `UTC−8`, `UTC+5:30`.
pub fn difference(offset: Offset) -> String {
    let minutes = offset.seconds() / 60;
    let sign = if minutes < 0 { '\u{2212}' } else { '+' };
    let (hours, minutes) = (minutes.abs() / 60, minutes.abs() % 60);
    match (hours, minutes) {
        (0, 0) => UTC.into(),
        (hours, 0) => format!("{UTC}{sign}{hours}"),
        (hours, minutes) => format!("{UTC}{sign}{hours}:{minutes:02}"),
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    /// A few lines of the real tables.
    pub fn tables() -> Tables {
        Tables {
            places: "# comment\n\
                AR\t-3436-05827\tAmerica/Argentina/Buenos_Aires\tBuenos Aires (BA, CF)\n\
                DE\t+5230+01322\tEurope/Berlin\tmost of Germany\n\
                GB\t+513030-0000731\tEurope/London\n\
                IN\t+2232+08822\tAsia/Kolkata\n\
                JP\t+353916+1394441\tAsia/Tokyo\n\
                US\t+404251-0740023\tAmerica/New_York\tEastern (most areas)\n\
                US\t+421953-0830245\tAmerica/Detroit\tEastern - MI (most areas)\n\
                US\t+411745-0863730\tAmerica/Indiana/Knox\tCentral - IN (Starke)\n\
                US\t+340308-1181434\tAmerica/Los_Angeles\tPacific\n"
                .into(),
            countries: "# comment\nAR\tArgentina\nDE\tGermany\nGB\tBritain (UK)\nIN\tIndia\nJP\tJapan\nUS\tUnited States\n"
                .into(),
            links: "# version 2026c\nR A 1916 o - Jun 14 23s 1 S\nL Etc/GMT GMT\nL America/Los_Angeles US/Pacific\nL America/Los_Angeles PST8PDT\n\
                L Europe/London GB\nL Asia/Kolkata Asia/Calcutta\nL Etc/UTC Etc/Zulu\nL Etc/Zulu Zulu\n"
                .into(),
        }
    }

    pub fn names() -> Vec<String> {
        [
            "America/Argentina/Buenos_Aires",
            "America/Detroit",
            "America/Indiana/Knox",
            "America/Los_Angeles",
            "America/New_York",
            "Asia/Calcutta",
            "Asia/Kolkata",
            "Asia/Tokyo",
            "Etc/GMT",
            "Etc/GMT+5",
            "Etc/UTC",
            "Europe/Berlin",
            "Europe/London",
            "GB",
            "GMT",
            "PST8PDT",
            "US/Pacific",
            "UTC",
            "Zulu",
        ]
        .map(str::to_owned)
        .to_vec()
    }

    fn zones() -> Zones {
        Zones::new(&names(), &tables(), winter())
    }

    fn winter() -> Timestamp {
        "2026-12-24T13:05:00Z".parse().unwrap()
    }

    fn found(typed: &str) -> Vec<String> {
        let zones = zones();
        let found = zones.find(typed);
        let line = |at: usize| {
            let zone = zones.at(at).unwrap();
            format!("{} {}", zone.place(), difference(zone.offset))
        };
        found.into_iter().map(line).collect()
    }

    #[test]
    fn the_list_has_cities_and_no_older_names() {
        assert_eq!(
            found(" "),
            [
                "Berlin, Germany UTC+1",
                "Buenos Aires, Argentina UTC\u{2212}3",
                "Detroit, United States UTC\u{2212}5",
                "Knox, Indiana, United States UTC\u{2212}6",
                "Kolkata, India UTC+5:30",
                "London, Britain (UK) UTC",
                "Los Angeles, United States UTC\u{2212}8",
                "New York, United States UTC\u{2212}5",
                "Tokyo, Japan UTC+9",
                "UTC UTC",
            ]
        );
    }

    #[test]
    fn whatever_people_type_leads_there() {
        let first = |typed: &str| found(typed).first().cloned().unwrap_or_default();
        for (typed, city) in [
            ("los", "Los Angeles"),
            ("LOS ANG", "Los Angeles"),
            ("angeles", "Los Angeles"),
            ("pst", "Los Angeles"),
            ("PDT", "Los Angeles"),
            ("US/Pacific", "Los Angeles"),
            ("PST8PDT", "Los Angeles"),
            ("America/Los_Angeles", "Los Angeles"),
            ("san francisco", "Los Angeles"),
            ("utc-8", "Los Angeles"),
            ("\u{2212}8", "Los Angeles"),
            ("germany", "Berlin"),
            ("berlin, germany", "Berlin"),
            ("cest", "Berlin"),
            ("münchen", "Berlin"),
            ("gb", "London"),
            ("uk", "London"),
            ("bst", "London"),
            ("calcutta", "Kolkata"),
            ("+5:30", "Kolkata"),
            ("eastern", "New York"),
            ("usa", "Los Angeles"),
            ("zulu", "UTC"),
            ("Etc/UTC", "UTC"),
        ] {
            let first = first(typed);
            assert!(first.starts_with(city), "{typed}: {first}");
        }
        assert_eq!(found("los").len(), 1);
        for nothing in ["atlantis", "?", "gmt+5 oclock", "+99", "etc gmt 5"] {
            assert!(found(nothing).is_empty(), "{nothing}: {:?}", found(nothing));
        }
    }

    #[test]
    fn an_older_name_in_the_profile_is_still_known() {
        let zones = zones();
        let place = |key: &str| zones.get(key).map(Zone::place);
        assert_eq!(
            place("US/Pacific").as_deref(),
            Some("Los Angeles, United States")
        );
        assert_eq!(place("Etc/GMT+5").as_deref(), Some("GMT+5"));
        assert_eq!(place("Mars/Base"), None);
    }

    #[test]
    fn it_works_without_the_tables() {
        let zones = Zones::new(&names(), &Tables::default(), winter());
        let first = |typed: &str| {
            let at = zones.find(typed).first().copied()?;
            zones.at(at).map(Zone::place)
        };
        assert_eq!(first("los").as_deref(), Some("Los Angeles, America"));
        assert_eq!(first("pst").as_deref(), Some("Los Angeles, America"));
        assert_eq!(first("us/pacific").as_deref(), Some("Pacific"));
        let all = zones.find("");
        let shown = |key: &str| all.iter().any(|at| zones.at(*at).unwrap().key == key);
        assert!(shown("Europe/Berlin") && shown("UTC"));
        assert!(!shown("US/Pacific") && !shown("PST8PDT"));
    }

    /// Whatever the database of this computer has, it can be read.
    #[test]
    fn reads_the_tables_of_this_computer() {
        let zones = Zones::load(Vec::new(), winter());
        for (typed, key) in [("los", "America/Los_Angeles"), ("berlin", "Europe/Berlin")] {
            let at = zones.find(typed)[0];
            assert_eq!(zones.at(at).unwrap().key, key);
        }
    }
}
