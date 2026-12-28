//! Makes `data/models.tsv`: which printer needs which driver, from the drivers themselves and from the free lists of
//! OpenPrinting and HP. docs/DEVELOPMENT.md, "The list of printers", says how to get those.
//!
//! ```sh
//! cargo run -p doma-printing --example models -- BRLASER SPLIX ESCPR ESCPR2 FOOMATIC HPLIP > crates/printing/data/models.tsv
//! ```
//!
//! Each is the folder of a package. Only the names of printers and of files are taken over, and no text, picture or code.

use doma_printing::drivers::{Driver, same};
use std::collections::{BTreeMap, BTreeSet};
use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};

type Outcome<T> = Result<T, Box<dyn Error>>;

/// What is written in front of a model.
const NOT_YET: &str = "not-yet";
const NOT_FREE: &str = "not-free";
const MAKERS_FILE: &str = "makers-file";

#[derive(Debug, Clone, Default)]
struct Row {
    needs: &'static str,
    maker: String,
    name: String,
    file: String,
    also: BTreeSet<String>,
}

#[derive(Default)]
struct List {
    rows: Vec<Row>,
    /// Which rows have this maker and name.
    known: BTreeMap<(String, String), Vec<usize>>,
}

impl List {
    fn at(&self, maker: &str, name: &str) -> &[usize] {
        let known = self.known.get(&(same(maker), same(name)));
        known.map_or(&[], Vec::as_slice)
    }

    fn push(&mut self, row: Row) {
        let key = (same(&row.maker), same(&row.name));
        self.known.entry(key).or_default().push(self.rows.len());
        self.rows.push(row);
    }
}

fn main() -> Outcome<()> {
    let folders: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    let [brlaser, splix, escpr, escpr2, foomatic, hplip] = folders.as_slice() else {
        return Err(
            "Name six folders: brlaser, SpliX, both of Epson, foomatic-db and HPLIP.".into(),
        );
    };
    let mut list = List::default();
    from_brlaser(brlaser, &mut list)?;
    from_descriptions(splix, Driver::Splix, &mut list)?;
    // Epson has moved some models to the second one.
    from_descriptions(escpr2, Driver::Escpr2, &mut list)?;
    from_descriptions(escpr, Driver::Escpr, &mut list)?;
    let printers = foomatic.join("share/foomatic/db/source");
    let has_free_driver = from_hp(hplip, &printers, &mut list)?;
    from_foomatic(&printers, &has_free_driver, &mut list)?;
    print(list, &folders);
    Ok(())
}

/// All files below a folder, in a fixed order.
fn files(folder: &Path) -> Outcome<Vec<PathBuf>> {
    let mut all = Vec::new();
    for entry in fs::read_dir(folder)? {
        let path = entry?.path();
        match path.is_dir() {
            true => all.extend(files(&path)?),
            false => all.push(path),
        }
    }
    all.sort();
    Ok(all)
}

/// The model in what a printer says about itself.
fn introduces_itself(id: &str) -> Option<&str> {
    let fields = id.split(';').filter_map(|field| field.split_once(':'));
    let mut models = fields.filter(|(name, _)| matches!(name.trim(), "MDL" | "MODEL"));
    models.next().map(|(_, model)| model.trim())
}

/// `EPSON ET-2830 Series` without its maker.
fn without<'a>(maker: &str, name: &'a str) -> &'a str {
    let start = name.get(..maker.len()).unwrap_or_default();
    match start.eq_ignore_ascii_case(maker) {
        true => name[maker.len()..].trim(),
        false => name.trim(),
    }
}

/// One source for all of its models, in the language of the PPD compiler of CUPS.
fn from_brlaser(folder: &Path, list: &mut List) -> Outcome<()> {
    let source = fs::read_to_string(folder.join("share/cups/drv/brlaser.drv"))?;
    let quoted = |line: &str| line.rsplit('"').nth(1).unwrap_or_default().to_owned();
    let (mut name, mut nick, mut id) = Default::default();
    for line in source.lines().map(str::trim) {
        if line.starts_with("ModelName ") {
            name = quoted(line);
        } else if line.starts_with("Attribute \"NickName\"") {
            nick = quoted(line);
        } else if line.starts_with("Attribute \"1284DeviceID\"") {
            id = quoted(line);
        } else if line.starts_with("PCFileName ") {
            // It has two for models that nobody has tried yet.
            if name.starts_with("Test Driver") {
                continue;
            }
            let title = nick.split(',').next().unwrap_or_default();
            let maker = title.strip_suffix(name.as_str()).unwrap_or("Brother");
            list.push(Row {
                needs: Driver::Brlaser.name(),
                maker: maker.trim().to_owned(),
                file: file_of(
                    Driver::Brlaser,
                    &format!("drv:///brlaser.drv/{}", quoted(line)),
                )?,
                also: introduces_itself(&id)
                    .map(str::to_owned)
                    .into_iter()
                    .collect(),
                name: std::mem::take(&mut name),
            });
        }
    }
    Ok(())
}

/// The part of a name that only this file has.
fn file_of(driver: Driver, name: &str) -> Outcome<String> {
    let (before, after) = driver.around();
    let inner = name
        .strip_prefix(before)
        .and_then(|name| name.strip_suffix(after));
    Ok(inner
        .ok_or_else(|| format!("{name} isn't called {before}…{after}"))?
        .to_owned())
}

/// One finished description (PPD) for each model.
fn from_descriptions(folder: &Path, driver: Driver, list: &mut List) -> Outcome<()> {
    let folder = folder.join("share/cups/model");
    let mut here: BTreeMap<String, Row> = BTreeMap::new();
    for path in files(&folder)? {
        let text = String::from_utf8_lossy(&fs::read(&path)?).into_owned();
        let value = |key: &str| {
            let line = text.lines().find_map(|line| line.strip_prefix(key))?;
            Some(
                line.trim_start_matches(':')
                    .trim()
                    .trim_matches('"')
                    .trim()
                    .to_owned(),
            )
        };
        let whole = value("*ModelName").ok_or("a description has no name")?;
        let maker = value("*Manufacturer").ok_or("a description has no maker")?;
        let name = without(&maker, &whole).to_owned();
        if name.starts_with("TRANSLATE") {
            // One in French that nobody has finished. The same model is there in English.
            continue;
        }
        let file = path.strip_prefix(&folder)?.to_str().ok_or("an odd name")?;
        let row = Row {
            needs: driver.name(),
            file: file_of(driver, file)?,
            also: value("*1284DeviceID")
                .and_then(|id| Some(introduces_itself(&id)?.to_owned()))
                .into_iter()
                .collect(),
            maker,
            name,
        };
        // SpliX has some more than once, in other languages. The one with the shortest name is in English.
        let known = here.entry(whole).or_insert_with(|| row.clone());
        if row.file.len() < known.file.len() {
            *known = row;
        }
    }
    for row in here.into_values() {
        // In both packages of Epson. The first one that was read is the newer one.
        if list.at(&row.maker, &row.name).is_empty() {
            list.push(row);
        } else {
            eprintln!("{} {} is known already", row.maker, row.name);
        }
    }
    Ok(())
}

/// What stands between these two, as text.
fn between<'a>(text: &'a str, name: &str) -> impl Iterator<Item = String> + use<'a> {
    let (start, end) = (format!("<{name}>"), format!("</{name}>"));
    let mut parts = text
        .split(&start)
        .skip(1)
        .map(str::to_owned)
        .collect::<Vec<_>>();
    for part in &mut parts {
        let to = part.find(&end).unwrap_or(0);
        part.truncate(to);
    }
    let signs = [
        ("&quot;", "\""),
        ("&lt;", "<"),
        ("&gt;", ">"),
        ("&apos;", "'"),
        ("&amp;", "&"),
    ];
    parts.into_iter().map(move |part| {
        let part = signs
            .iter()
            .fold(part, |part, (from, to)| part.replace(from, to));
        part.split_whitespace().collect::<Vec<_>>().join(" ")
    })
}

/// A name of HP without the words that some have in it and others not: `LaserJet Professional P1102` is `laserjetp1102`.
fn loosely(name: &str) -> String {
    let words = name.split(|c: char| c.is_whitespace() || c == '_');
    let words =
        words.filter(|word| !["Professional", "Pro", "MFP", "Multifunction"].contains(word));
    same(&words.collect::<String>())
}

/// The models of HP that print only with something from HP. Returns what to call them, for the other list.
fn from_hp(folder: &Path, printers: &Path, list: &mut List) -> Outcome<BTreeSet<String>> {
    // Drivers of others print on some of them without it.
    let mut free = BTreeSet::new();
    for path in files(&printers.join("printer"))? {
        let text = fs::read_to_string(&path)?;
        let is_other = |driver: &String| driver != "hplip" && !driver.starts_with("hpijs");
        if between(&text, "make").any(|make| make == "HP")
            && between(&text, "driver").any(|d| is_other(&d))
        {
            free.extend(between(&text, "model").next().map(|name| same(&name)));
        }
    }
    let mut others = BTreeSet::new();
    for path in files(&printers.join("driver"))? {
        let name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        if !name.starts_with("hplip") && !name.starts_with("hpijs") {
            let text = String::from_utf8_lossy(&fs::read(&path)?).into_owned();
            let ids = between(&text, "id");
            others.extend(ids.filter_map(|id| Some(loosely(id.strip_prefix("printer/HP-")?))));
        }
    }
    // `LaserJet M1319f` is one of `LaserJet M1319 MFP`.
    let is_known = |name: &str| {
        let name = loosely(name);
        let of = |other: &String| name.strip_prefix(other.as_str());
        let is_kind = |rest: &str| rest.chars().all(|c| c.is_alphabetic());
        others.iter().filter_map(of).any(is_kind)
    };
    let text = fs::read_to_string(folder.join("share/hplip/data/models/models.dat"))?;
    for part in text.split("\n[").skip(1) {
        let value = |key: &str| {
            part.lines()
                .find_map(|line| line.strip_prefix(key)?.strip_prefix('='))
        };
        let reason: u32 = value("plugin-reason").unwrap_or("0").parse()?;
        // `plugin=1` is needed for something, and the lowest bit of the reason is printing.
        if value("plugin") != Some("1") || reason & 1 == 0 {
            continue;
        }
        let each_time = value("fw-download") == Some("True");
        for at in 1..20 {
            let Some(name) = value(&format!("model{at}")) else {
                break;
            };
            let name = without("HP", name);
            let ends = [" Printer Series", " Printer", " Multifunction", " Color"];
            let name = ends
                .iter()
                .fold(name, |name, end| name.strip_suffix(end).unwrap_or(name));
            let name = name
                .replace("Laserjet", "LaserJet")
                .replace("Enetrprise", "Enterprise");
            let is_free = free.contains(&same(&name)) || is_known(&name);
            if !list.at("HP", &name).is_empty() || is_free && !each_time {
                continue;
            }
            list.push(Row {
                needs: if each_time { MAKERS_FILE } else { NOT_FREE },
                maker: "HP".into(),
                name,
                ..Row::default()
            });
        }
    }
    Ok(free)
}

/// All other printers. One without any driver in there prints with none that is free.
fn from_foomatic(folder: &Path, free: &BTreeSet<String>, list: &mut List) -> Outcome<()> {
    let mut has_driver = BTreeSet::new();
    for path in files(&folder.join("driver"))? {
        let text = String::from_utf8_lossy(&fs::read(path)?).into_owned();
        has_driver.extend(between(&text, "id").filter(|id| id.starts_with("printer/")));
    }
    for path in files(&folder.join("printer"))? {
        let text = String::from_utf8_lossy(&fs::read(&path)?).into_owned();
        let first = |name: &str| between(&text, name).next().unwrap_or_default();
        let (maker, model) = (first("make"), first("model"));
        let maker = match maker.as_str() {
            "KONICA MINOLTA" => "Konica Minolta",
            "EPSON" => "Epson",
            "Dymo-CoStar" => "Dymo",
            maker => maker,
        };
        let name = without(maker, &model);
        // It is no printer, but a language that many of them speak.
        if maker == "Generic" || maker.is_empty() || name.is_empty() {
            continue;
        }
        let ids =
            between(&text, "ieee1284").filter_map(|id| Some(introduces_itself(&id)?.to_owned()));
        let ids: Vec<String> = ids.collect();
        let known = list.at(maker, name).to_vec();
        if !known.is_empty() {
            for at in known {
                list.rows[at].also.extend(ids.iter().cloned());
            }
            continue;
        }
        let id = format!(
            "printer/{}",
            path.file_stem()
                .and_then(|name| name.to_str())
                .unwrap_or_default()
        );
        let is_free = first("functionality") != "F"
            || between(&text, "driver").next().is_some()
            || has_driver.contains(&id)
            || maker == "HP" && free.contains(&same(name));
        list.push(Row {
            needs: if is_free { NOT_YET } else { NOT_FREE },
            maker: maker.to_owned(),
            name: name.to_owned(),
            // Nobody has to find it: what Doma says about an unknown one is the same.
            also: if is_free {
                BTreeSet::new()
            } else {
                ids.into_iter().collect()
            },
            ..Row::default()
        });
    }
    Ok(())
}

/// Numbers in a name count as numbers: `ML-1640` before `ML-10000`.
fn order(name: &str) -> Vec<(u64, String)> {
    let mut parts: Vec<(u64, String)> = vec![(0, String::new())];
    let mut last_was_digit = false;
    for c in name.chars() {
        let digit = c.to_digit(10);
        if digit.is_some() != last_was_digit && digit.is_none() {
            parts.push((0, String::new()));
        }
        last_was_digit = digit.is_some();
        if let Some(part) = parts.last_mut() {
            match digit {
                // The letters come first, and then their number.
                Some(digit) => part.0 = part.0.saturating_mul(10).saturating_add(digit.into()),
                None => part.1.extend(c.to_lowercase()),
            }
        }
    }
    parts
}

fn print(mut list: List, folders: &[PathBuf]) {
    let key = |row: &Row| {
        let order: Vec<(String, u64)> = order(&row.name).into_iter().map(|(n, s)| (s, n)).collect();
        (row.maker.to_lowercase(), order, row.needs)
    };
    list.rows.sort_by_cached_key(key);
    // What Doma says about a printer that it doesn't know is the same, so nobody misses makers who are long gone.
    const FEW: usize = 10;
    let mut count: BTreeMap<String, usize> = BTreeMap::new();
    for row in &list.rows {
        let is_wanted = Driver::named(row.needs).is_some();
        *count.entry(row.maker.clone()).or_default() += if is_wanted { FEW } else { 1 };
    }
    list.rows.retain(|row| count[&row.maker] >= FEW);
    // `/nix/store/…-brlaser-6.2.8`
    let version = |at: usize| {
        let name = folders[at]
            .file_name()
            .unwrap_or_default()
            .to_string_lossy();
        name.split_once('-')
            .map_or(String::new(), |(_, name)| name.to_owned())
    };
    println!(
        "# Which printer needs which driver. Made by `cargo run -p doma-printing --example models`, never by hand."
    );
    println!("#");
    println!("# Only names of printers and of files are in here. They come from:");
    println!("#   {} (GPL-2.0-or-later)", version(0));
    println!("#   {} (GPL-2.0-only)", version(1));
    println!("#   {} (GPL-3.0-or-later)", version(2));
    println!("#   {} (GPL-2.0-or-later)", version(3));
    println!("#   {} of OpenPrinting (GPL, some parts MIT)", version(4));
    println!(
        "#   {} (MIT, BSD-2-Clause and GPL-2.0-or-later)",
        version(5)
    );
    println!("#");
    println!(
        "# What it needs, its name, the file of the driver, and other names with which it introduces itself."
    );
    let mut last = String::new();
    for row in &list.rows {
        if row.maker != last {
            println!("[{}]", row.maker);
            last.clone_from(&row.maker);
        }
        let name = same(&row.name);
        let also = row.also.iter().filter(|other| {
            let other = same(other);
            let other = other.strip_prefix(&same(&row.maker)).unwrap_or(&other);
            !other.is_empty() && other != name
        });
        let also = also
            .map(|other| without(&row.maker, other))
            .collect::<Vec<_>>()
            .join("|");
        let line = format!("{}\t{}\t{}\t{also}", row.needs, row.name, row.file);
        println!("{}", line.trim_end());
    }
}
