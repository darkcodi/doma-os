//! Units, each as an exact fraction of the one its kind is counted in.

use num_bigint::BigInt;
use num_rational::BigRational;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dimension {
    Length,
    Area,
    Volume,
    Weight,
    Time,
    Speed,
    Data,
    Temperature,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Unit {
    /// As it is shown.
    symbol: &'static str,
    /// Everything it is called, in lower case.
    names: &'static [&'static str],
    pub dimension: Dimension,
    /// How many of the basic unit it is, as a fraction.
    size: (i64, i64),
}

use Dimension::*;

const fn unit(
    symbol: &'static str,
    names: &'static [&'static str],
    dimension: Dimension,
    size: (i64, i64),
) -> Unit {
    Unit {
        symbol,
        names,
        dimension,
        size,
    }
}

/// Lengths count in micrometres, areas in square centimetres, volumes in microlitres, weights in micrograms, times in
/// milliseconds, speeds in metres an hour, and data in bits. That way hardly any of them is a fraction.
static UNITS: &[Unit] = &[
    unit(
        "mm",
        &[
            "mm",
            "millimetre",
            "millimetres",
            "millimeter",
            "millimeters",
        ],
        Length,
        (1_000, 1),
    ),
    unit(
        "cm",
        &[
            "cm",
            "centimetre",
            "centimetres",
            "centimeter",
            "centimeters",
        ],
        Length,
        (10_000, 1),
    ),
    unit(
        "m",
        &["m", "metre", "metres", "meter", "meters"],
        Length,
        (1_000_000, 1),
    ),
    unit(
        "km",
        &["km", "kilometre", "kilometres", "kilometer", "kilometers"],
        Length,
        (1_000_000_000, 1),
    ),
    unit("in", &["in", "inch", "inches"], Length, (25_400, 1)),
    unit("ft", &["ft", "foot", "feet"], Length, (304_800, 1)),
    unit("yd", &["yd", "yard", "yards"], Length, (914_400, 1)),
    unit("mi", &["mi", "mile", "miles"], Length, (1_609_344_000, 1)),
    unit("nmi", &["nmi"], Length, (1_852_000_000, 1)),
    unit("cm²", &["cm²", "cm2", "cm^2"], Area, (1, 1)),
    unit("m²", &["m²", "m2", "m^2", "sqm"], Area, (10_000, 1)),
    unit("km²", &["km²", "km2", "km^2"], Area, (10_000_000_000, 1)),
    unit("ha", &["ha", "hectare", "hectares"], Area, (100_000_000, 1)),
    unit("in²", &["in²", "in2", "in^2"], Area, (64_516, 10_000)),
    unit(
        "ft²",
        &["ft²", "ft2", "ft^2", "sqft"],
        Area,
        (9_290_304, 10_000),
    ),
    unit(
        "mi²",
        &["mi²", "mi2", "mi^2"],
        Area,
        (258_998_811_033_600, 10_000),
    ),
    unit("acres", &["acres", "acre"], Area, (404_685_642_240, 10_000)),
    unit(
        "ml",
        &[
            "ml",
            "millilitre",
            "millilitres",
            "milliliter",
            "milliliters",
        ],
        Volume,
        (1_000, 1),
    ),
    unit("cl", &["cl"], Volume, (10_000, 1)),
    unit("dl", &["dl"], Volume, (100_000, 1)),
    unit(
        "l",
        &["l", "litre", "litres", "liter", "liters"],
        Volume,
        (1_000_000, 1),
    ),
    unit("m³", &["m³", "m3", "m^3"], Volume, (1_000_000_000, 1)),
    unit(
        "tsp",
        &["tsp", "teaspoon", "teaspoons"],
        Volume,
        (492_892_159_375, 100_000_000),
    ),
    unit(
        "tbsp",
        &["tbsp", "tablespoon", "tablespoons"],
        Volume,
        (1_478_676_478_125, 100_000_000),
    ),
    unit(
        "fl oz",
        &["fl oz", "floz"],
        Volume,
        (2_957_352_956_250, 100_000_000),
    ),
    unit(
        "cups",
        &["cups", "cup"],
        Volume,
        (23_658_823_650_000, 100_000_000),
    ),
    unit(
        "pt",
        &["pt", "pint", "pints"],
        Volume,
        (47_317_647_300_000, 100_000_000),
    ),
    unit(
        "qt",
        &["qt", "quart", "quarts"],
        Volume,
        (94_635_294_600_000, 100_000_000),
    ),
    unit(
        "gal",
        &["gal", "gallon", "gallons"],
        Volume,
        (378_541_178_400_000, 100_000_000),
    ),
    unit("mg", &["mg", "milligram", "milligrams"], Weight, (1_000, 1)),
    unit("g", &["g", "gram", "grams"], Weight, (1_000_000, 1)),
    unit(
        "kg",
        &["kg", "kilo", "kilos", "kilogram", "kilograms"],
        Weight,
        (1_000_000_000, 1),
    ),
    unit(
        "t",
        &["t", "tonne", "tonnes"],
        Weight,
        (1_000_000_000_000, 1),
    ),
    unit(
        "oz",
        &["oz", "ounce", "ounces"],
        Weight,
        (28_349_523_125, 1_000),
    ),
    unit(
        "lb",
        &["lb", "lbs", "pound", "pounds"],
        Weight,
        (453_592_370, 1),
    ),
    unit("st", &["st", "stone"], Weight, (6_350_293_180, 1)),
    unit("ms", &["ms", "millisecond", "milliseconds"], Time, (1, 1)),
    unit(
        "s",
        &["s", "sec", "secs", "second", "seconds"],
        Time,
        (1_000, 1),
    ),
    unit(
        "min",
        &["min", "mins", "minute", "minutes"],
        Time,
        (60_000, 1),
    ),
    unit(
        "h",
        &["h", "hr", "hrs", "hour", "hours"],
        Time,
        (3_600_000, 1),
    ),
    unit("days", &["days", "day", "d"], Time, (86_400_000, 1)),
    unit("weeks", &["weeks", "week"], Time, (604_800_000, 1)),
    unit("km/h", &["km/h", "kmh", "kph"], Speed, (1_000, 1)),
    unit("m/s", &["m/s", "mps"], Speed, (3_600, 1)),
    unit("mph", &["mph", "mi/h"], Speed, (1_609_344, 1_000)),
    unit("kn", &["kn", "knot", "knots"], Speed, (1_852, 1)),
    unit("bit", &["bit", "bits"], Data, (1, 1)),
    unit("kbit", &["kbit"], Data, (1_000, 1)),
    unit("Mbit", &["mbit"], Data, (1_000_000, 1)),
    unit("Gbit", &["gbit"], Data, (1_000_000_000, 1)),
    unit("bytes", &["bytes", "byte", "b"], Data, (8, 1)),
    unit("KB", &["kb"], Data, (8_000, 1)),
    unit("MB", &["mb"], Data, (8_000_000, 1)),
    unit("GB", &["gb"], Data, (8_000_000_000, 1)),
    unit("TB", &["tb"], Data, (8_000_000_000_000, 1)),
    unit("KiB", &["kib"], Data, (8 << 10, 1)),
    unit("MiB", &["mib"], Data, (8 << 20, 1)),
    unit("GiB", &["gib"], Data, (8 << 30, 1)),
    unit("TiB", &["tib"], Data, (8 << 40, 1)),
    unit("°C", &["°c", "c", "celsius"], Temperature, (1, 1)),
    unit("°F", &["°f", "f", "fahrenheit"], Temperature, (5, 9)),
    unit("K", &["k", "kelvin"], Temperature, (1, 1)),
];

fn by_name(name: &str) -> Option<&'static Unit> {
    UNITS.iter().find(|u| u.names.contains(&name))
}

pub fn inch() -> &'static Unit {
    by_name("in").expect("the table has the inch")
}

/// The longest unit the text starts with, and how many bytes it takes. It has to be a whole word.
pub fn read(text: &str) -> Option<(&'static Unit, usize)> {
    // `°C` and `MB` in any case. Lower case of these is as long as upper case, byte for byte.
    let start: String = text.chars().take(24).flat_map(char::to_lowercase).collect();
    let mut found: Option<(&'static Unit, usize)> = None;
    for unit in UNITS {
        for name in unit.names {
            let longer = found.is_none_or(|(_, len)| name.len() > len);
            if longer && start.starts_with(name) && ends_word(name, &start[name.len()..]) {
                found = Some((unit, name.len()));
            }
        }
    }
    found.filter(|(_, len)| text.is_char_boundary(*len))
}

fn ends_word(name: &str, rest: &str) -> bool {
    let letter = name.ends_with(char::is_alphabetic);
    match rest.chars().next() {
        Some(c) if c.is_alphabetic() => false,
        // `m2` is an area. `m25` is nothing.
        Some(c) if c.is_ascii_digit() => letter && !rest.starts_with(['2', '3']),
        _ => true,
    }
}

impl Unit {
    pub fn label(&self, one: bool) -> &'static str {
        match self.symbol {
            "days" if one => "day",
            "weeks" if one => "week",
            "cups" if one => "cup",
            "acres" if one => "acre",
            "bytes" if one => "byte",
            symbol => symbol,
        }
    }

    pub fn size(&self) -> BigRational {
        BigRational::new(BigInt::from(self.size.0), BigInt::from(self.size.1))
    }

    /// The same amount in another unit. `None` if one is a length and the other a weight.
    pub fn convert(&self, number: &BigRational, to: &Unit) -> Option<BigRational> {
        if self.dimension != to.dimension {
            return None;
        }
        if self.dimension == Temperature {
            let kelvin = number * self.size() + self.zero();
            return Some((kelvin - to.zero()) / to.size());
        }
        Some(number * self.size() / to.size())
    }

    /// Where the scale starts, in kelvin.
    fn zero(&self) -> BigRational {
        let hundredths = match self.symbol {
            "°C" => BigRational::from_integer(27_315.into()),
            "°F" => BigRational::new(BigInt::from(27_315 * 9 - 32 * 500), BigInt::from(9)),
            _ => BigRational::from_integer(0.into()),
        };
        hundredths / BigRational::from_integer(100.into())
    }

    /// The area of a square with this side.
    pub fn squared(&self) -> Option<&'static Unit> {
        let name = match self.symbol {
            "cm" => "cm²",
            "m" => "m²",
            "km" => "km²",
            "in" => "in²",
            "ft" => "ft²",
            "mi" => "mi²",
            _ => return None,
        };
        by_name(name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_belong_to_one_unit() {
        let mut names: Vec<&str> = UNITS.iter().flat_map(|u| u.names).copied().collect();
        let all = names.len();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), all);
        assert!(names.iter().all(|n| *n == n.to_lowercase()));
    }

    #[test]
    fn a_square_is_its_side_times_its_side() {
        // Areas count in cm² and lengths in µm, so a square of one side is (side / 10 000)².
        for unit in UNITS.iter().filter(|u| u.dimension == Length) {
            if let Some(area) = unit.squared() {
                let side = unit.size() / BigRational::from_integer(10_000.into());
                assert_eq!(area.size(), &side * &side, "{}", unit.symbol);
            }
        }
    }

    #[test]
    fn the_longest_name_counts() {
        let read = |text| read(text).map(|(unit, len)| (unit.symbol, len));
        assert_eq!(read("km/h"), Some(("km/h", 4)));
        assert_eq!(read("km in mi"), Some(("km", 2)));
        assert_eq!(read("Fl Oz"), Some(("fl oz", 5)));
        assert_eq!(read("m2"), Some(("m²", 2)));
        assert_eq!(read("m^2 "), Some(("m²", 3)));
        assert_eq!(read("m25"), None);
        assert_eq!(read("minus"), None);
        assert_eq!(read("°F"), Some(("°F", 3)));
        assert_eq!(read("ｋ"), None);
    }
}
