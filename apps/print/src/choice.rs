//! What somebody can choose, and what is remembered of it for each app.

use doma_pages::{CM, Form};
use doma_printing::{Paper, Printer};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};

/// What stays white around everything.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Margins {
    #[default]
    Normal,
    Narrow,
    Wide,
    /// As little as the printer can.
    None,
}

impl Margins {
    pub const ALL: [Margins; 4] = [
        Margins::Normal,
        Margins::Narrow,
        Margins::Wide,
        Margins::None,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Margins::Normal => "Normal, 2 cm",
            Margins::Narrow => "Narrow, 1 cm",
            Margins::Wide => "Wide, 3 cm",
            Margins::None => "None",
        }
    }

    fn points(self) -> f32 {
        CM * match self {
            Margins::Normal => 2.0,
            Margins::Narrow => 1.0,
            Margins::Wide => 3.0,
            Margins::None => 0.0,
        }
    }
}

/// All paper that Doma knows, for a file.
pub const PAPERS: [Paper; 8] = [
    Paper::A3,
    Paper::A4,
    Paper::A5,
    Paper::A6,
    Paper::B5,
    Paper::Letter,
    Paper::Legal,
    Paper::Tabloid,
];

pub fn called(paper: Paper) -> &'static str {
    match paper {
        Paper::A3 => "A3",
        Paper::A4 => "A4",
        Paper::A5 => "A5",
        Paper::A6 => "A6",
        Paper::B5 => "B5",
        Paper::Letter => "Letter",
        Paper::Legal => "Legal",
        Paper::Tabloid => "Tabloid",
    }
}

/// Width and height in points. `sheet` is how the printer calls it, because there are two kinds of B5.
fn size(paper: Paper, sheet: Option<&str>) -> (f32, f32) {
    let metric = |width: f32, height: f32| (width / 10.0 * CM, height / 10.0 * CM);
    match paper {
        Paper::A3 => metric(297.0, 420.0),
        Paper::A4 => metric(210.0, 297.0),
        Paper::A5 => metric(148.0, 210.0),
        Paper::A6 => metric(105.0, 148.0),
        Paper::B5 if sheet.is_some_and(|name| name.starts_with("jis")) => metric(182.0, 257.0),
        Paper::B5 => metric(176.0, 250.0),
        Paper::Letter => (612.0, 792.0),
        Paper::Legal => (612.0, 1008.0),
        Paper::Tabloid => (792.0, 1224.0),
    }
}

/// How a page is set up. This is what stays from one time to the next, but for the direction.
#[derive(Debug, Clone, PartialEq)]
pub struct Setup {
    pub paper: Paper,
    /// Wider than high.
    pub lies: bool,
    pub margins: Margins,
    /// The name of the file at the top.
    pub head: bool,
    /// The number of the page at the bottom.
    pub foot: bool,
}

impl Setup {
    /// The page as it is laid out. Without a printer, there is no edge that can't be reached.
    pub fn form(&self, printer: Option<&Printer>, title: Option<&str>, even: bool) -> Form {
        let sheet = printer.and_then(|printer| sheet(printer, self.paper));
        let (mut width, mut height) = size(self.paper, sheet);
        // In hundredths of a millimeter.
        let edges = printer
            .and_then(|printer| printer.edges)
            .unwrap_or_default();
        let mut edges = edges.map(|edge| edge as f32 / 1000.0 * CM);
        if self.lies {
            (width, height) = (height, width);
            // On paper, the top of a page that lies is at the left.
            let [top, right, bottom, left] = edges;
            edges = [left, top, right, bottom];
        }
        let own = self.margins.points();
        Form {
            width,
            height,
            margins: edges.map(|edge| own.max(edge)),
            edges,
            head: title.filter(|_| self.head).map(str::to_owned),
            foot: title.is_some() && self.foot,
            even,
        }
    }
}

/// How the printer calls this paper.
pub fn sheet(printer: &Printer, paper: Paper) -> Option<&str> {
    let known = printer.sheets.iter().find(|(own, _)| *own == paper);
    known.map(|(_, name)| name.as_str())
}

/// Which pages: `2`, `1-3, 5`. `None` if it says something else.
pub fn pages(typed: &str) -> Option<Vec<(usize, usize)>> {
    let mut all = Vec::new();
    for part in typed.split([',', ';']).map(str::trim) {
        if part.is_empty() {
            continue;
        }
        let (from, to) = part.split_once(['-', '–']).unwrap_or((part, part));
        let number = |text: &str| text.trim().parse::<usize>().ok().filter(|n| *n > 0);
        let (from, to) = (number(from)?, number(to)?);
        all.push((from.min(to), from.max(to)));
    }
    (!all.is_empty() && all.len() <= 100).then_some(all)
}

pub fn has(pages: &[(usize, usize)], number: usize) -> bool {
    pages
        .iter()
        .any(|(from, to)| (*from..=*to).contains(&number))
}

/// What is remembered for an app.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Kept {
    /// By its name on screen.
    pub paper: Option<String>,
    pub margins: Option<Margins>,
    pub both_sides: bool,
    pub head: Option<bool>,
    pub foot: Option<bool>,
}

impl Kept {
    pub fn paper(&self) -> Option<Paper> {
        let name = self.paper.as_deref()?;
        PAPERS.into_iter().find(|paper| called(*paper) == name)
    }
}

/// The file with it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Memory {
    apps: BTreeMap<String, Kept>,
}

impl Memory {
    /// Below `DOMA_STATE`, or where Doma keeps its state. The toolkit has `apps/print.json` for the window.
    pub fn place() -> Option<PathBuf> {
        let state = std::env::var_os("DOMA_STATE").filter(|folder| !folder.is_empty());
        let state = state.map(PathBuf::from);
        let state = state.or_else(|| Some(std::env::home_dir()?.join(".local/state/doma")))?;
        Some(state.join("print.json"))
    }

    /// A missing or broken file is an empty memory.
    pub fn load(file: &Path) -> Memory {
        let bytes = std::fs::read(file).unwrap_or_default();
        serde_json::from_slice(&bytes).unwrap_or_default()
    }

    pub fn of(&self, app: &str) -> Kept {
        self.apps.get(app).cloned().unwrap_or_default()
    }

    /// Reads the file once more, because another window may have written meanwhile.
    pub fn keep(file: &Path, app: &str, kept: Kept) -> std::io::Result<()> {
        // Only Doma's apps ask, and there are a few of them.
        const MOST: usize = 50;
        let mut all = Memory::load(file);
        if app.is_empty() || app.len() > 100 || all.of(app) == kept {
            return Ok(());
        }
        if all.apps.len() >= MOST {
            all.apps.clear();
        }
        all.apps.insert(app.to_owned(), kept);
        write(file, &serde_json::to_vec(&all)?)
    }
}

/// The name of a file, for people.
pub fn name_of(file: &Path) -> String {
    let name = file.file_name().unwrap_or_default();
    doma_printing::ipp::clean(&name.to_string_lossy())
}

/// Puts a file in the place of another one in one step.
pub fn write(file: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let folder = file.parent().unwrap_or(Path::new("."));
    std::fs::create_dir_all(folder)?;
    let new = folder.join(format!(".doma-print-{}.new", std::process::id()));
    let written = std::fs::File::create(&new)
        .and_then(|mut to| to.write_all(bytes).and_then(|()| to.sync_all()))
        .and_then(|()| std::fs::rename(&new, file));
    if written.is_err() {
        let _ = std::fs::remove_file(&new);
    }
    written
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pages_are_written_as_people_write_them() {
        assert_eq!(pages("2"), Some(vec![(2, 2)]));
        assert_eq!(pages(" 1-3, 5 ;9 – 7,"), Some(vec![(1, 3), (5, 5), (7, 9)]));
        for odd in [
            "",
            " ",
            "0",
            "two",
            "1-",
            "-3",
            "1.5",
            "99999999999999999999999",
        ] {
            assert_eq!(pages(odd), None, "{odd}");
        }
        assert!(has(&[(1, 3), (5, 5)], 5) && !has(&[(1, 3), (5, 5)], 4));
    }

    #[test]
    fn a_margin_is_never_smaller_than_what_the_printer_can_reach() {
        let printer = Printer {
            edges: Some([300, 400, 1500, 200]),
            sheets: vec![(Paper::B5, "jis_b5_182x257mm".into())],
            ..Printer::default()
        };
        let mut setup = Setup {
            paper: Paper::A4,
            lies: false,
            margins: Margins::Narrow,
            head: true,
            foot: true,
        };
        let mm = |points: f32| (points / CM * 100.0).round() / 10.0;
        let form = setup.form(Some(&printer), Some("a.txt"), false);
        assert_eq!(form.margins.map(mm), [10.0, 10.0, 15.0, 10.0]);
        assert_eq!((mm(form.width), mm(form.height)), (210.0, 297.0));
        setup.margins = Margins::None;
        setup.lies = true;
        // The page turns on the paper, and the edges with it: its left is where the paper ends.
        let form = setup.form(Some(&printer), None, false);
        assert_eq!(form.margins.map(mm), [2.0, 3.0, 4.0, 15.0]);
        assert_eq!((mm(form.width), form.head, form.foot), (297.0, None, false));
        assert_eq!(setup.form(None, None, false).margins, [0.0; 4]);
        setup.paper = Paper::B5;
        assert_eq!(mm(setup.form(Some(&printer), None, false).height), 182.0);
        assert_eq!(mm(setup.form(None, None, false).height), 176.0);
    }

    #[test]
    fn every_app_has_its_own_memory() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("doma/print.json");
        let kept = Kept {
            paper: Some("Letter".into()),
            margins: Some(Margins::Wide),
            both_sides: true,
            ..Kept::default()
        };
        Memory::keep(&file, "notepad", kept.clone()).unwrap();
        Memory::keep(&file, "paint", Kept::default()).unwrap();
        let all = Memory::load(&file);
        assert_eq!(
            (all.of("notepad"), all.of("viewer")),
            (kept.clone(), Kept::default())
        );
        assert_eq!(kept.paper(), Some(Paper::Letter));
        std::fs::write(&file, "{\"apps\": 3").unwrap();
        assert_eq!(Memory::load(&file), Memory::default());
        assert_eq!(
            std::fs::read_dir(file.parent().unwrap()).unwrap().count(),
            1
        );
    }
}
