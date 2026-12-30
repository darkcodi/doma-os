//! Which driver a printer needs, for those that can't say by themselves what they can do.
//!
//! It works without the internet, and nobody outside learns which printer somebody has: `data/models.tsv` has the models, with
//! the driver of each. `cargo run -p doma-printing --example models` makes it from the drivers themselves and from the free
//! list of OpenPrinting.
//!
//! What a printer says about itself comes from a stranger. It is only compared with that list, and the name of a file that
//! CUPS opens always comes from the list.

use crate::cups::{Found, Printer, from_address};
use crate::ipp::clean;
use std::collections::BTreeMap;
use std::sync::LazyLock;

/// A driver that Doma can bring into the system. All of them are free, small, and need no other language.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Driver {
    Brlaser,
    Escpr,
    Escpr2,
    Splix,
}

impl Driver {
    pub const ALL: [Driver; 4] = [
        Driver::Brlaser,
        Driver::Escpr,
        Driver::Escpr2,
        Driver::Splix,
    ];

    /// As in the profile, under `printing.drivers`.
    pub fn name(self) -> &'static str {
        match self {
            Driver::Brlaser => "brlaser",
            Driver::Escpr => "epson-escpr",
            Driver::Escpr2 => "epson-escpr2",
            Driver::Splix => "splix",
        }
    }

    pub fn named(name: &str) -> Option<Driver> {
        Driver::ALL.into_iter().find(|driver| driver.name() == name)
    }

    /// As its makers write it.
    pub fn title(self) -> &'static str {
        match self {
            Driver::Brlaser => "brlaser",
            Driver::Escpr => "Epson ESC/P-R",
            Driver::Escpr2 => "Epson ESC/P-R 2",
            Driver::Splix => "SpliX",
        }
    }

    pub fn about(self) -> &'static str {
        match self {
            Driver::Brlaser => "For laser printers of Brother and others",
            Driver::Escpr => "For ink printers of Epson",
            Driver::Escpr2 => "For newer ink printers of Epson",
            Driver::Splix => "For laser printers of Samsung and Xerox",
        }
    }

    /// What it downloads on a computer that prints already.
    pub fn download(self) -> &'static str {
        match self {
            Driver::Splix => "1 MB to download",
            _ => "Less than 1 MB to download",
        }
    }

    /// How CUPS calls its description of a printer. What is in front of the file and behind it is the same for all of them.
    pub fn around(self) -> (&'static str, &'static str) {
        match self {
            Driver::Brlaser => ("drv:///brlaser.drv/", ".ppd"),
            Driver::Escpr => ("epson-inkjet-printer-escpr/Epson-", "-epson-escpr-en.ppd"),
            Driver::Escpr2 => ("epson-inkjet-printer-escpr2/Epson-", "-epson-escpr2-en.ppd"),
            Driver::Splix => ("", ".ppd"),
        }
    }
}

/// What a model needs to print.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Needs {
    /// A driver that Doma has, and its file for this model.
    Driver(Driver, &'static str),
    /// There is a free one, and Doma doesn't have it.
    NotYet,
    /// Only its maker has a driver, and that isn't free.
    NotFree,
    /// A file from its maker each time it is switched on. The driver would be free.
    MakersFile,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Model {
    pub maker: &'static str,
    /// Without its maker: `ML-1640`.
    pub name: &'static str,
    pub needs: Needs,
    /// Other names with which it introduces itself.
    also: &'static str,
}

impl Model {
    /// `Samsung ML-1640`
    pub fn title(&self) -> String {
        let name = self.name.trim_end_matches(" Series");
        format!("{} {name}", self.maker)
    }

    pub fn driver(&self) -> Option<Driver> {
        match self.needs {
            Needs::Driver(driver, _) => Some(driver),
            _ => None,
        }
    }

    /// The name of its description, as CUPS takes it.
    pub fn description(&self) -> Option<String> {
        let Needs::Driver(driver, file) = self.needs else {
            return None;
        };
        let (before, after) = driver.around();
        Some(format!("{before}{file}{after}"))
    }
}

/// What fits to what a printer has said.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fits {
    /// Exactly this one.
    One(&'static Model),
    /// Several have this name.
    Several(Vec<&'static Model>),
    /// Nobody knows it, or it didn't say what it is.
    Nobody,
}

struct List {
    /// By maker, and then as people sort: `ML-1640` before `ML-10000`.
    models: Vec<Model>,
    /// By maker and name without anything but letters and digits.
    names: BTreeMap<(String, String), Vec<usize>>,
}

/// Read when somebody first asks, and not before.
static LIST: LazyLock<List> = LazyLock::new(|| read(include_str!("../data/models.tsv")));

fn read(text: &'static str) -> List {
    let mut maker = "";
    let mut models = Vec::new();
    for line in text.lines() {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(name) = line.strip_prefix('[') {
            maker = name.trim_end_matches(']');
            continue;
        }
        let mut parts = line.split('\t');
        let mut part = || parts.next().unwrap_or_default();
        let (needs, name, file, also) = (part(), part(), part(), part());
        let needs = match needs {
            "not-yet" => Needs::NotYet,
            "not-free" => Needs::NotFree,
            "makers-file" => Needs::MakersFile,
            driver => match Driver::named(driver) {
                Some(driver) => Needs::Driver(driver, file),
                None => continue,
            },
        };
        models.push(Model {
            maker,
            name,
            needs,
            also,
        });
    }
    let mut names: BTreeMap<_, Vec<usize>> = BTreeMap::new();
    for (at, model) in models.iter().enumerate() {
        let others = model.also.split('|').filter(|name| !name.is_empty());
        let mut all: Vec<String> = std::iter::once(model.name)
            .chain(others)
            .map(same)
            .collect();
        all.sort();
        all.dedup();
        for name in all {
            names.entry((same(model.maker), name)).or_default().push(at);
        }
    }
    List { models, names }
}

/// Every model that Doma knows, by maker.
pub fn models() -> &'static [Model] {
    &LIST.models
}

pub fn makers() -> Vec<&'static str> {
    LIST.makers()
}

impl List {
    fn makers(&self) -> Vec<&'static str> {
        let mut makers: Vec<&str> = self.models.iter().map(|model| model.maker).collect();
        makers.dedup();
        makers
    }
}

pub fn of_maker(maker: &str) -> &'static [Model] {
    let models = &LIST.models;
    let start = models.iter().position(|model| model.maker == maker);
    let start = start.unwrap_or(models.len());
    let some = models[start..]
        .iter()
        .take_while(|model| model.maker == maker);
    &models[start..start + some.count()]
}

/// A name without what one writes in this way and another in that: `ML-1640 Series` is `ml1640`.
pub fn same(name: &str) -> String {
    let letters = name.chars().filter(|c| c.is_alphanumeric() || *c == '+');
    let name: String = letters.flat_map(char::to_lowercase).collect();
    let short = name.strip_suffix("series").unwrap_or(&name);
    let short = short.strip_suffix("printer").unwrap_or(short);
    match short.is_empty() {
        true => name,
        false => short.to_owned(),
    }
}

/// The maker in the list that this one is, and what is left of the text behind it.
fn maker_of(list: &List, text: &str) -> Option<(String, String)> {
    /// How some call themselves, and how the list calls them.
    const ALSO: [(&str, &str); 3] = [
        ("hewlettpackard", "hp"),
        ("seikoepson", "epson"),
        ("fx", "fujixerox"),
    ];
    let mut text = same(text);
    for (long, short) in ALSO {
        if let Some(rest) = text.strip_prefix(long) {
            text = format!("{short}{rest}");
            break;
        }
    }
    let makers = list.makers().into_iter().map(same);
    // `Fuji Xerox` and not `Fuji`, if there were both.
    let maker = makers
        .filter(|maker| text.starts_with(maker))
        .max_by_key(String::len)?;
    let rest = &text[maker.len()..];
    // Some say it twice.
    let rest = rest.strip_prefix(maker.as_str()).unwrap_or(rest).to_owned();
    Some((maker, rest))
}

/// The fields of what a printer says about itself over a cable (IEEE 1284): `MFG:Samsung;MDL:ML-1640 Series;CLS:PRINTER;`
fn field(id: &str, names: [&str; 2]) -> Option<String> {
    // Nobody needs more to say what it is.
    const LONGEST: usize = 4096;
    let fields = id
        .char_indices()
        .nth(LONGEST)
        .map_or(id, |(end, _)| &id[..end]);
    let mut fields = fields.split(';').filter_map(|field| field.split_once(':'));
    let of = |name: &str| {
        names
            .iter()
            .any(|one| name.trim().eq_ignore_ascii_case(one))
    };
    let (_, value) = fields.find(|(name, _)| of(name))?;
    Some(clean(value)).filter(|value| !value.is_empty())
}

/// What a printer that somebody has found is, by its own words.
pub fn fits(found: &Found) -> Fits {
    fits_in(&LIST, found)
}

fn fits_in(list: &'static List, found: &Found) -> Fits {
    let id = found.id.as_str();
    let maker = field(id, ["MFG", "MANUFACTURER"]);
    let model = field(id, ["MDL", "MODEL"]);
    let described = field(id, ["DES", "DESCRIPTION"]);
    let on_usb = found.address.strip_prefix("usb://").map(|rest| {
        let rest = rest.split('?').next().unwrap_or_default();
        clean(&from_address(&rest.replacen('/', " ", 1)))
    });
    let mut said = Vec::new();
    // The most exact words first.
    if let (Some(maker), Some(model)) = (&maker, &model) {
        let maker = maker_of(list, maker).map(|(maker, _)| maker);
        let model = same(model);
        if let Some(maker) = maker {
            // Some say who made them in both.
            let model = match maker_of(list, &model) {
                Some((again, rest)) if again == maker && !rest.is_empty() => rest,
                _ => model,
            };
            said.push((maker, model));
        }
    }
    let whole = [model, described, Some(found.model.clone()), on_usb];
    said.extend(
        whole
            .iter()
            .flatten()
            .filter_map(|text| maker_of(list, text)),
    );
    let known = said.iter().find_map(|name| list.names.get(name));
    match known.map(Vec::as_slice) {
        None | Some([]) => Fits::Nobody,
        Some([one]) => Fits::One(&list.models[*one]),
        Some(more) => Fits::Several(more.iter().map(|at| &list.models[*at]).collect()),
    }
}

/// The driver that a printer in the folder prints with. `None` if it needs none, or one that isn't from Doma.
pub fn of_printer(printer: &Printer) -> Option<Driver> {
    let model = printer.model.as_str();
    if printer.needs_no_driver() {
        return None;
    }
    let (maker, name) = maker_of(&LIST, model)?;
    let known = LIST.names.get(&(maker, name))?;
    known.iter().find_map(|at| LIST.models[*at].driver())
}

/// A saved queue needs the exact model, including which description to use.
/// Two drivers with a similar name are not interchangeable.
pub(crate) fn exact(printer: &Printer) -> Option<&'static Model> {
    let key = maker_of(&LIST, &printer.model)?;
    let [one] = LIST.names.get(&key)?.as_slice() else {
        return None;
    };
    let model = &LIST.models[*one];
    model.driver()?;
    Some(model)
}

/// Whether a driver has written something behind the model.
pub(crate) fn has_driver(model: &str) -> bool {
    without_driver(model) != model
}

/// The model of a printer, without what a driver writes behind it: `Samsung ML-1640, 2.0.0`, `Brother HL-2030, using brlaser
/// v6`, `Epson XP-960 Series, Epson Inkjet Printer Driver (ESC/P-R) for Linux`.
pub(crate) fn without_driver(model: &str) -> &str {
    let is_driver = |rest: &str| {
        rest.starts_with("using ")
            || rest.starts_with("Epson Inkjet Printer Driver")
            || rest.starts_with(|c: char| c.is_ascii_digit())
                && rest.chars().all(|c| c.is_ascii_digit() || c == '.')
    };
    match model.rsplit_once(", ").or_else(|| model.rsplit_once(" , ")) {
        Some((model, rest)) if is_driver(rest.trim()) => model.trim_end(),
        _ => model,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cups::device;
    use crate::ipp::{Attribute, Group, tag};

    /// A printer as CUPS tells about it.
    fn found(address: &str, model: &str, id: &str) -> Found {
        let text = |name: &str, value: &str| Attribute::text(tag::TEXT, name, value);
        let all = [
            Attribute::text(tag::URI, "device-uri", address),
            text("device-make-and-model", model),
            text("device-info", "Study"),
            text("device-id", id),
        ];
        device(&Group::new(tag::PRINTER, all)).unwrap()
    }

    fn title(fits: &Fits) -> String {
        match fits {
            Fits::One(model) => model.title(),
            Fits::Several(models) => format!("{} models", models.len()),
            Fits::Nobody => String::new(),
        }
    }

    #[test]
    fn a_printer_can_say_in_many_ways_what_it_is() {
        const NETWORK: &str = "socket://10.0.0.7";
        for (address, model, id, is) in [
            (
                "usb://Samsung/ML-1640%20Series?serial=1",
                "Samsung ML-1640 Series",
                "MFG:Samsung;MDL:ML-1640 Series;CMD:SPL;CLS:PRINTER;",
                "Samsung ML-1640",
            ),
            (
                NETWORK,
                "Unknown",
                "MANUFACTURER:Samsung Electronics Co., Ltd.;MODEL:Samsung ML-1640;",
                "Samsung ML-1640",
            ),
            (NETWORK, "samsung ml1640", "", "Samsung ML-1640"),
            ("usb://Samsung/ML-1640?serial=1", "", "", "Samsung ML-1640"),
            (
                NETWORK,
                "Unknown",
                "mfg:Brother; mdl:HL-2030 series;",
                "Brother HL-2030 series",
            ),
            (
                NETWORK,
                "",
                "MFG:EPSON;MDL:XP-342 343 345 Series;DES:EPSON XP-342 343 345 Series;",
                "Epson XP-342 343 345",
            ),
            (
                NETWORK,
                "",
                "MFG:Hewlett-Packard;MDL:HP LaserJet 1018;CLS:PRINTER;",
                "HP LaserJet 1018",
            ),
            (
                NETWORK,
                "",
                "DES:Hewlett-Packard HP LaserJet 1018;",
                "HP LaserJet 1018",
            ),
            (
                NETWORK,
                "",
                "MFG:FX;MDL:DocuPrint P265 dw;",
                "Fuji Xerox DocuPrint P265 dw",
            ),
            // Its own words count more than the port that it is on.
            (
                "usb://Samsung/ML-1640",
                "",
                "MFG:Samsung;MDL:ML-2010;",
                "Samsung ML-2010",
            ),
        ] {
            assert_eq!(
                title(&fits(&found(address, model, id))),
                is,
                "{address} {model} {id}"
            );
        }
        let Fits::One(model) = fits(&found("usb://Samsung/ML-1640", "", "")) else {
            panic!("it is in the list");
        };
        assert_eq!(model.driver(), Some(Driver::Splix));
        assert_eq!(model.description().unwrap(), "samsung/ml1640.ppd");
    }

    #[test]
    fn what_a_printer_says_never_gets_further_than_the_list() {
        let long = format!("MFG:Samsung;MDL:{};", "ML-1640".repeat(100_000));
        for id in [
            "MFG:Samsung;MDL:../../../../etc/passwd;",
            "MFG:Samsung;MDL:ml1640.ppd\n*cupsFilter: \"application/x 0 sh\";",
            "MFG:;MDL:;",
            "MFG:Samsung;MDL:Series;",
            "MFG:Samsung;MDL:\u{202E}0461-LM;",
            "MFG;MDL;;;:::",
            "MDL",
            "\u{0}\u{1}",
            "MFG:\u{1F5A8}\u{0301};MDL:\u{1F5A8};",
            &long,
        ] {
            assert_eq!(
                fits(&found("socket://10.0.0.7", "Unknown", id)),
                Fits::Nobody,
                "{id:.60}"
            );
        }
        for address in [
            "usb://",
            "usb:///",
            "usb://%",
            "usb://Samsung",
            "usb://Samsung/%FF%0A?x",
        ] {
            assert_eq!(fits(&found(address, "", "")), Fits::Nobody, "{address}");
        }
    }

    #[test]
    fn two_models_with_one_name_are_for_somebody_who_sees_the_printer() {
        const TWO: &str =
            "[Harbor]\nsplix\tJet 5\tharbor/jet5\nbrlaser\tJet 6\tjet6\tJet 5\nnot-yet\tJet 7\n";
        static TWINS: LazyLock<List> = LazyLock::new(|| read(TWO));
        let says = |id: &str| title(&fits_in(&TWINS, &found("socket://10.0.0.7", "", id)));
        assert_eq!(says("MFG:Harbor;MDL:Jet 5;"), "2 models");
        assert_eq!(says("MFG:Harbor;MDL:Jet 6 Series;"), "Harbor Jet 6");
    }

    #[test]
    fn the_list_is_whole() {
        assert!(models().len() > 5000);
        for driver in Driver::ALL {
            let count = models()
                .iter()
                .filter(|model| model.driver() == Some(driver))
                .count();
            assert!(count > 80, "{count} for {driver:?}");
            assert_eq!(Driver::named(driver.name()), Some(driver));
        }
        let fits = |c: char| c.is_ascii_alphanumeric() || "-_.:/+()&".contains(c);
        for model in models() {
            let description = model.description().unwrap_or_default();
            assert!(!model.name.is_empty() && !model.maker.is_empty());
            assert!(!model.name.starts_with("TRANSLATE"), "{}", model.name);
            assert!(
                description.chars().all(fits) && !description.contains(".."),
                "{description}"
            );
        }
        let mut makers = makers();
        assert!(makers.len() > 30 && makers.contains(&"Samsung"));
        let count: usize = makers.iter().map(|maker| of_maker(maker).len()).sum();
        assert_eq!(count, models().len(), "each maker is there once");
        makers.sort();
        makers.dedup();
        assert_eq!(makers.len(), super::makers().len());
    }

    #[test]
    fn an_added_printer_says_which_driver_it_has() {
        let of = |model: &str, address: &str| {
            of_printer(&Printer {
                model: without_driver(model).to_owned(),
                with_driver: has_driver(model),
                address: address.into(),
                ..Printer::default()
            })
        };
        const USB: &str = "usb://a/b";
        assert_eq!(of("Samsung ML-1640, 2.0.0", USB), Some(Driver::Splix));
        assert_eq!(
            of(
                "Brother HL-2030 series, using Owl-Maintain/brlaser v6.2.8",
                USB
            ),
            Some(Driver::Brlaser)
        );
        let epson = "EPSON ET-2830 Series , Epson Inkjet Printer Driver 2 (ESC/P-R) for Linux";
        assert_eq!(of(epson, USB), Some(Driver::Escpr2));
        // The same model without a driver, in the network.
        assert_eq!(
            of("Epson ET-2830 Series", "ipps://ET-2830.local/ipp/print"),
            None
        );
        // An older one that speaks IPP, and can't print without a driver all the same.
        assert_eq!(
            of(
                "Brother HL-2030 series, using brlaser v6.2.8",
                "dnssd://Brother%20HL-2030._ipp._tcp.local/"
            ),
            Some(Driver::Brlaser)
        );
        assert_eq!(of("HP LaserJet 1010, hpcups 3.26.6", USB), None);
        assert_eq!(
            without_driver("Canon TS5300, 2 trays"),
            "Canon TS5300, 2 trays"
        );
    }
}
