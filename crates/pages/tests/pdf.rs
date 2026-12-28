//! What is written is read again by a small reader of its own, as somebody else's program would: by the table at the end.

use doma_pages::{CM, Form, Maker, Page, Pdf, Start, Turned, draw, place};
use doma_toolkit::Picture;
use std::collections::BTreeMap;
use std::io::Read;
use std::sync::Arc;

const A4: (f32, f32) = (595.28, 841.89);

fn form() -> Form {
    Form {
        width: A4.0,
        height: A4.1,
        margins: [2.0 * CM; 4],
        edges: [0.0; 4],
        head: Some("Boat weekend.txt".into()),
        foot: true,
        even: false,
    }
}

// --- The reader -----------------------------------------------------------------------------------------------------

struct File {
    objects: BTreeMap<usize, (String, Vec<u8>)>,
    trailer: String,
}

fn find(bytes: &[u8], what: &str, from: usize) -> usize {
    let found = bytes[from..]
        .windows(what.len())
        .position(|part| part == what.as_bytes());
    from + found.unwrap_or_else(|| panic!("no {what} after {from}"))
}

fn number_after(words: &str, name: &str) -> f32 {
    let rest = words.split(name).nth(1).unwrap_or_default().trim_start();
    let end = rest.find(|c: char| !c.is_ascii_digit() && c != '.' && c != '-');
    rest[..end.unwrap_or(rest.len())].parse().unwrap_or(0.0)
}

fn unpacked(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    flate2::read::ZlibDecoder::new(bytes)
        .read_to_end(&mut out)
        .unwrap();
    out
}

impl File {
    fn read(bytes: &[u8]) -> File {
        assert!(bytes.starts_with(b"%PDF-1."));
        let tail = String::from_utf8_lossy(&bytes[bytes.len() - 200..]).into_owned();
        let table = number_after(&tail, "startxref") as usize;
        let rest = String::from_utf8_lossy(&bytes[table..]).into_owned();
        let mut objects = BTreeMap::new();
        for (at, line) in rest.lines().skip(3).enumerate() {
            let Some(place) = line.strip_suffix(" 00000 n ") else {
                break;
            };
            let place: usize = place.parse().unwrap();
            let begins = format!("{} 0 obj\n", at + 1);
            assert!(
                bytes[place..].starts_with(begins.as_bytes()),
                "object {}",
                at + 1
            );
            let end = find(bytes, "\nendobj", place);
            let body = &bytes[place + begins.len()..];
            let has_stream = body[..end.saturating_sub(place + begins.len()).min(body.len())]
                .windows(8)
                .position(|part| part == b"\nstream\n");
            let (words, stream) = match has_stream {
                Some(stream) => {
                    let words = String::from_utf8_lossy(&body[..stream]).into_owned();
                    let long = number_after(&words, "/Length") as usize;
                    (words, body[stream + 8..stream + 8 + long].to_vec())
                }
                None => {
                    let end = end - place - begins.len();
                    (
                        String::from_utf8_lossy(&body[..end]).into_owned(),
                        Vec::new(),
                    )
                }
            };
            let stream = match words.contains("/FlateDecode") {
                true => unpacked(&stream),
                false => stream,
            };
            objects.insert(at + 1, (words, stream));
        }
        File {
            objects,
            trailer: rest,
        }
    }

    fn at(&self, words: &str, name: &str) -> &(String, Vec<u8>) {
        &self.objects[&(number_after(words, name) as usize)]
    }

    fn pages(&self) -> Vec<&(String, Vec<u8>)> {
        let root = &self.at(&self.trailer, "/Root").0;
        let pages = &self.at(root, "/Pages").0;
        let kids = pages.split_once('[').unwrap().1.split_once(']').unwrap().0;
        let kids: Vec<_> = kids
            .split(" 0 R")
            .filter_map(|kid| kid.trim().parse::<usize>().ok())
            .collect();
        assert_eq!(kids.len(), number_after(pages, "/Count") as usize);
        kids.iter().map(|kid| &self.objects[kid]).collect()
    }

    /// What each code of each font says.
    fn fonts(&self) -> BTreeMap<String, BTreeMap<u8, String>> {
        let shared = &self.objects[&3].0;
        let fonts = shared
            .split("/Font <<")
            .nth(1)
            .unwrap()
            .split(">>")
            .next()
            .unwrap();
        let mut all = BTreeMap::new();
        for one in fonts.split(" 0 R").filter(|one| one.contains('/')) {
            let (name, number) = one.trim().split_once(' ').unwrap();
            let font = &self.objects[&number.parse().unwrap()].0;
            let words = String::from_utf8(self.at(font, "/ToUnicode").1.clone()).unwrap();
            let letters = words.lines().filter_map(|line| {
                let (code, said) = line
                    .strip_prefix('<')?
                    .strip_suffix('>')?
                    .split_once("> <")?;
                let units: Vec<u16> = (0..said.len() / 4)
                    .map(|at| u16::from_str_radix(&said[at * 4..at * 4 + 4], 16).unwrap())
                    .collect();
                Some((
                    u8::from_str_radix(code, 16).ok()?,
                    String::from_utf16(&units).unwrap(),
                ))
            });
            all.insert(name.to_owned(), letters.collect());
        }
        all
    }

    /// The text of a page as (from the left, from the bottom, words), in the order in which it was written.
    fn text(&self, page: usize) -> Vec<(f32, f32, String)> {
        let fonts = self.fonts();
        let content = &self.at(&self.pages()[page].0, "/Contents").1;
        let content = String::from_utf8(content.clone()).unwrap();
        let mut out: Vec<(f32, f32, String)> = Vec::new();
        for line in content.lines().filter(|line| line.contains(" Tm [")) {
            let (head, letters) = line.split_once(" Tm [").unwrap();
            let head: Vec<&str> = head.split(' ').collect();
            let (x, y) = (head[7].parse().unwrap(), head[8].parse::<f32>().unwrap());
            let mut said = String::new();
            for part in letters.split('<').filter_map(|part| part.split_once('>')) {
                for at in 0..part.0.len() / 2 {
                    let code = u8::from_str_radix(&part.0[at * 2..at * 2 + 2], 16).unwrap();
                    said += fonts[head[0]].get(&code).map_or("", String::as_str);
                }
            }
            match out
                .last_mut()
                .filter(|(_, last, _)| (*last - y).abs() < 0.1)
            {
                Some((_, _, words)) => *words += &said,
                None => out.push((x, y, said)),
            }
        }
        out
    }
}

fn written(text: &str, form: &Form) -> (File, Vec<u8>) {
    let mut maker = Maker::new().unwrap();
    let mut pdf = Pdf::new(Vec::new(), "Boat weekend.txt", Turned::No).unwrap();
    maker.each(text, form, |_, page| pdf.page(&page).is_ok());
    let bytes = pdf.finish().unwrap();
    // For whoever wants to look at it.
    if let Some(folder) = std::env::var_os("DOMA_PAGES") {
        let name = std::thread::current()
            .name()
            .unwrap_or("page")
            .replace("::", "-");
        std::fs::write(
            std::path::Path::new(&folder).join(format!("{name}.pdf")),
            &bytes,
        )
        .unwrap();
    }
    (File::read(&bytes), bytes)
}

fn starts(text: &str, form: &Form) -> Vec<Start> {
    let mut all = Vec::new();
    Maker::new().unwrap().count(text, form, |new, _| {
        all.extend(new);
        true
    });
    all
}

// --- What it has to say ---------------------------------------------------------------------------------------------

#[test]
fn every_page_has_its_lines_its_name_and_its_number_where_they_belong() {
    let text: String = (1..=100).map(|at| format!("Line {at}\n")).collect();
    let (file, _) = written(&text, &form());
    assert_eq!(file.pages().len(), 3);
    assert_eq!(starts(&text, &form()).len(), 3);
    assert!(file.pages()[0].0.contains("/MediaBox [0 0 595.28 841.89]"));
    let first = file.text(0);
    assert_eq!(first[0].2, "Line 1");
    // 2 cm from the left, and below the name of the file.
    assert!((first[0].0 - 2.0 * CM).abs() < 1.5, "{:?}", first[0]);
    let name = &first[first.len() - 2];
    let number = &first[first.len() - 1];
    assert_eq!(
        (name.2.as_str(), number.2.as_str()),
        ("Boat weekend.txt", "Page 1")
    );
    assert!(name.1 > first[0].1 + 16.0 && number.1 < first[first.len() - 3].1 - 16.0);
    assert!(
        (name.0 + number.0) / 2.0 > 230.0,
        "in the middle: {name:?} {number:?}"
    );
    let mut lines: Vec<String> = Vec::new();
    for page in 0..3 {
        let all = file.text(page);
        lines.extend(all[..all.len() - 2].iter().map(|line| line.2.clone()));
        assert_eq!(all.last().unwrap().2, format!("Page {}", page + 1));
    }
    assert_eq!(
        lines,
        (1..=100).map(|at| format!("Line {at}")).collect::<Vec<_>>()
    );
    // Without the two lines, there is more room.
    let bare = Form {
        head: None,
        foot: false,
        ..form()
    };
    let (file, _) = written(&text, &bare);
    let all = file.text(0);
    assert!(all[0].1 > first[0].1 && all.len() > first.len() - 2);
    assert!(all.iter().all(|line| line.2.starts_with("Line")));
}

#[test]
fn a_letter_is_in_the_file_once_however_often_it_is_used() {
    let few = written("Eine kleine Seele", &form()).1.len();
    let many = written(&"Eine kleine Seele\n".repeat(400), &form());
    assert!(many.1.len() < few * 5, "{few} and {}", many.1.len());
    assert_eq!(many.0.fonts().len(), 1);
}

#[test]
fn odd_letters_can_be_copied_too() {
    let text = "Größe: 5 €, “naïve”, Žluťoučký\nПривет, κόσμε, e\u{301}\nA\tB → C\nfi ffl difficult\n\u{1}\u{7f}end\n";
    let (file, _) = written(text, &form());
    let lines: Vec<String> = file.text(0).into_iter().map(|line| line.2).collect();
    assert_eq!(lines[0], "Größe: 5 €, “naïve”, Žluťoučký");
    assert_eq!(lines[1], "Привет, κόσμε, e\u{301}");
    assert_eq!(lines[2], "A B → C");
    assert_eq!(lines[3], "fi ffl difficult");
    assert_eq!(lines[4], "  end");
}

#[test]
fn what_is_written_from_the_right_stands_at_the_right() {
    let (file, _) = written("שלום עולם\nمرحبا بالعالم\n", &form());
    let lines = file.text(0);
    // Letters stand as somebody sees them, from left to right, and programs that copy turn them around.
    let turned = |words: &str| words.chars().rev().collect::<String>();
    assert_eq!(turned(&lines[0].2), "שלום עולם");
    assert_eq!(turned(&lines[1].2).replace(' ', ""), "مرحبابالعالم");
    assert!(lines[0].0 > 400.0, "{lines:?}");
}

#[test]
fn a_name_is_only_a_name() {
    let evil = "a) >> endobj 1 0 obj << /OpenAction (x\n\u{202e}\\<43>.txt";
    let mut maker = Maker::new().unwrap();
    let form = Form {
        head: Some(evil.into()),
        ..form()
    };
    let mut pdf = Pdf::new(Vec::new(), evil, Turned::No).unwrap();
    maker.each("x", &form, |_, page| pdf.page(&page).is_ok());
    let bytes = pdf.finish().unwrap();
    let raw = String::from_utf8_lossy(&bytes);
    assert!(!raw.contains("OpenAction"));
    let file = File::read(&bytes);
    let about = &file.at(&file.trailer, "/Info").0;
    assert!(about.starts_with("<< /Title <FEFF0061002900200"), "{about}");
    let head = &file.text(0)[1];
    assert!(head.2.contains("OpenAction (x "), "{head:?}");
    // One that is wider than the page loses its middle, and stays in the margins.
    let long = Form {
        head: Some(format!("{}.txt", "Long".repeat(60))),
        ..form
    };
    let (page, _) = maker.page("x", &long, Start::default(), 1);
    let head: Vec<f32> = page
        .runs
        .iter()
        .flat_map(|run| &run.letters)
        .filter(|l| l.y < 60.0)
        .map(|l| l.x)
        .collect();
    let most = head.iter().copied().fold(0.0, f32::max);
    assert!(
        head[0] > 50.0 && most < long.width - 50.0,
        "{} {most}",
        head[0]
    );
    assert!(page.said().contains('…') && page.said().contains(".txt"));
}

#[test]
fn a_page_can_be_had_without_the_ones_before_it() {
    let text = format!(
        "{}\n{}\nThe end",
        "one two three four five ".repeat(4000),
        "short\n".repeat(200)
    );
    let starts = starts(&text, &form());
    let (file, _) = written(&text, &form());
    assert_eq!(file.pages().len(), starts.len());
    let mut maker = Maker::new().unwrap();
    for at in [0, 7, starts.len() - 1] {
        let (page, next) = maker.page(&text, &form(), starts[at], at + 1);
        let words: Vec<String> = file
            .text(at)
            .into_iter()
            .map(|line| line.2.trim_end().to_owned())
            .collect();
        let own: Vec<String> = page
            .said()
            .lines()
            .map(|line| line.trim_end().to_owned())
            .collect();
        assert_eq!(own, words, "page {}", at + 1);
        assert_eq!(next.as_ref(), starts.get(at + 1));
    }
    // Nothing is missing where a long line was laid out in pieces, and no line in the middle of it is short.
    let all: String = (0..file.pages().len())
        .flat_map(|page| {
            let lines = file.text(page);
            lines[..lines.len() - 2]
                .iter()
                .map(|line| line.2.clone())
                .collect::<Vec<_>>()
        })
        .collect();
    assert_eq!(all.matches("one two three four five").count(), 4000);
    let second = file.text(1);
    assert!(
        second[..40].iter().all(|line| line.2.len() > 60),
        "{second:?}"
    );
    // It stops when nobody wants to know any more.
    let mut told = 0;
    maker.count(&text, &form(), |_, _| {
        told += 1;
        false
    });
    assert_eq!(told, 1);
    assert_eq!(starts_of(""), 1);
    // A full page that ends with its last line has no empty one after it.
    let full = (30..90).rfind(|lines| starts_of(&["a"].repeat(*lines).join("\n")) == 1);
    assert_eq!(starts_of(&"a\n".repeat(full.unwrap())), 1);
}

fn starts_of(text: &str) -> usize {
    starts(text, &form()).len()
}

#[test]
fn a_picture_is_as_large_as_the_margins_let_it_be() {
    let pixels: Vec<[u8; 4]> = (0..64 * 40)
        .map(|at| {
            if at % 64 < 32 {
                [200, 0, 0, 255]
            } else {
                [0, 0, 0, 0]
            }
        })
        .collect();
    let picture = Arc::new(Picture {
        width: 64,
        height: 40,
        pixels: pixels.into(),
    });
    let lies = Form {
        width: A4.1,
        height: A4.0,
        margins: [CM; 4],
        head: None,
        foot: false,
        ..form()
    };
    let at = place(&lies, (640, 400), false);
    assert!(
        (at.width / CM - 27.7).abs() < 0.05 && (at.height / CM - 17.3).abs() < 0.05,
        "{at:?}"
    );
    let own = place(&lies, (640, 400), true);
    assert!((own.width / CM - 16.93).abs() < 0.05 && (own.height / CM - 10.58).abs() < 0.05);
    assert!((own.left + own.width / 2.0 - lies.width / 2.0).abs() < 0.1);

    let page = Page::with_picture(&lies, picture, false);
    for (turned, sheet) in [
        (Turned::No, "[0 0 841.89 595.28]"),
        (Turned::Upright, "[0 0 595.28 841.89]"),
    ] {
        let mut pdf = Pdf::new(Vec::new(), "x", turned).unwrap();
        pdf.page(&page).unwrap();
        let file = File::read(&pdf.finish().unwrap());
        assert!(file.pages()[0].0.contains(sheet), "{}", file.pages()[0].0);
        let content =
            String::from_utf8(file.at(&file.pages()[0].0, "/Contents").1.clone()).unwrap();
        assert_eq!(
            content.starts_with("0 1 -1 0 595.28 0 cm"),
            turned == Turned::Upright
        );
        let (words, bytes) = file.at(&file.objects[&3].0, "/P0");
        assert!(
            words.contains("/Width 64 /Height 40 /ColorSpace /DeviceRGB"),
            "{words}"
        );
        assert_eq!(bytes.len(), 40 * (1 + 64 * 3));
        // What can be seen through is white on paper: the first pixel as it is, and then the difference to the one before.
        assert_eq!(&bytes[..5], [1, 200, 0, 0, 0]);
        assert_eq!(&bytes[1 + 32 * 3..1 + 33 * 3], [55, 255, 255]);
    }
    let seen = draw(&page, 842, 595, false);
    assert_eq!(seen.pixel(200, 300), [200, 0, 0, 255]);
    assert_eq!(
        (seen.pixel(5, 5), seen.pixel(700, 300)),
        ([255; 4], [255; 4])
    );
    assert_eq!(
        draw(&page, 842, 595, true).pixel(200, 300),
        [60, 60, 60, 255]
    );
}

#[test]
fn the_drawn_page_has_its_letters_where_the_pdf_has_them() {
    let (page, _) = Maker::new()
        .unwrap()
        .page("Friday\n", &form(), Start::default(), 1);
    let seen = draw(&page, 595, 842, false);
    let dark = |x: std::ops::Range<u32>, y: std::ops::Range<u32>| {
        y.flat_map(|y| x.clone().map(move |x| (x, y)))
            .filter(|(x, y)| seen.pixel(*x, *y)[0] < 128)
            .count()
    };
    assert!(dark(57..100, 78..100) > 40, "the first word");
    assert!(
        dark(0..55, 0..842) == 0 && dark(110..540, 100..750) == 0,
        "nothing anywhere else"
    );
    assert!(dark(250..350, 780..810) > 20, "the number at the bottom");
}
