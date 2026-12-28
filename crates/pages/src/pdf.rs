//! Writes pages as a PDF.
//!
//! Page after page goes out as it comes, so a long text is never in memory as a whole. What all pages share, the letters, is
//! written at the end.

use crate::letters::{Drawn, Fresh, Letters, short};
use crate::{Page, Run, pictures};
use flate2::{Compression, write::ZlibEncoder};
use std::fmt::Write as _;
use std::io::{self, Write};

/// Which way the paper is in the printer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Turned {
    /// As somebody reads it.
    #[default]
    No,
    /// A page that is wider than high stands on its side, because that is how paper goes through a printer.
    Upright,
}

/// Numbers of the first objects. The others follow.
const CATALOG: usize = 1;
const PAGES: usize = 2;
const SHARED: usize = 3;
const ABOUT: usize = 4;

/// A PDF that is being written.
pub struct Pdf<W: Write> {
    to: W,
    written: u64,
    /// Where each object is. The first one has the number 1.
    places: Vec<u64>,
    pages: Vec<usize>,
    letters: Letters,
    /// The objects with the drawings of letters, and the pictures that some of them need.
    drawings: Vec<usize>,
    colored: Vec<(usize, usize)>,
    pictures: Vec<usize>,
    title: String,
    turned: Turned,
}

pub(crate) fn packed(bytes: &[u8]) -> Result<Vec<u8>, String> {
    let mut packer = ZlibEncoder::new(Vec::new(), Compression::new(5));
    let done = packer.write_all(bytes).and_then(|()| packer.finish());
    done.map_err(|error| error.to_string())
}

fn squeezed(bytes: &[u8]) -> io::Result<Vec<u8>> {
    packed(bytes).map_err(io::Error::other)
}

impl<W: Write> Pdf<W> {
    pub fn new(to: W, title: &str, turned: Turned) -> io::Result<Pdf<W>> {
        let mut pdf = Pdf {
            to,
            written: 0,
            places: vec![0; ABOUT],
            pages: Vec::new(),
            letters: Letters::default(),
            drawings: Vec::new(),
            colored: Vec::new(),
            pictures: Vec::new(),
            title: title.to_owned(),
            turned,
        };
        // The second line tells programs that copy files that this isn't text.
        pdf.put(b"%PDF-1.5\n%\xE2\xE3\xCF\xD3\n")?;
        Ok(pdf)
    }

    fn put(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.written += bytes.len() as u64;
        self.to.write_all(bytes)
    }

    fn reserve(&mut self) -> usize {
        self.places.push(0);
        self.places.len()
    }

    fn object(&mut self, number: usize, words: &str) -> io::Result<()> {
        self.places[number - 1] = self.written;
        self.put(format!("{number} 0 obj\n{words}\nendobj\n").as_bytes())
    }

    /// An object with bytes in it. `about` are further entries.
    fn stream(&mut self, about: &str, bytes: &[u8]) -> io::Result<usize> {
        let number = self.reserve();
        self.places[number - 1] = self.written;
        let long = bytes.len();
        let head = format!("{number} 0 obj\n<< {about} /Length {long} >>\nstream\n");
        self.put(head.as_bytes())?;
        self.put(bytes)?;
        self.put(b"\nendstream\nendobj\n")?;
        Ok(number)
    }

    fn packed_stream(&mut self, about: &str, bytes: &[u8]) -> io::Result<usize> {
        let about = format!("{about} /Filter /FlateDecode");
        self.stream(&about, &squeezed(bytes)?)
    }

    pub fn page(&mut self, page: &Page) -> io::Result<()> {
        let (width, height) = (page.width, page.height);
        let stands = self.turned == Turned::Upright && width > height;
        let mut out = String::new();
        if stands {
            // Its top is at the left then.
            let _ = writeln!(out, "0 1 -1 0 {} 0 cm", short(height));
        }
        if let Some((picture, place)) = &page.picture {
            let packed = pictures::pack(picture).map_err(io::Error::other)?;
            let (space, each) = match packed.gray {
                true => ("/DeviceGray", 1),
                false => ("/DeviceRGB", 3),
            };
            let (wide, high) = (picture.width, picture.height);
            let how = match packed.is_jpeg {
                true => "/Filter /DCTDecode".to_owned(),
                false => format!(
                    "/Filter /FlateDecode /DecodeParms << /Predictor 15 /Colors {each} \
                     /BitsPerComponent 8 /Columns {wide} >>"
                ),
            };
            let about = format!(
                "/Type /XObject /Subtype /Image /Width {wide} /Height {high} /ColorSpace {space} \
                 /BitsPerComponent 8 {how}"
            );
            let number = self.stream(&about, &packed.bytes)?;
            self.pictures.push(number);
            let _ = writeln!(
                out,
                "q {} 0 0 {} {} {} cm /P{} Do Q",
                short(place.width),
                short(place.height),
                short(place.left),
                short(height - place.top - place.height),
                self.pictures.len() - 1
            );
        }
        for run in &page.runs {
            self.run(run, height, &mut out)?;
        }
        let content = self.packed_stream("", out.as_bytes())?;
        let number = self.reserve();
        let (width, height) = match stands {
            true => (height, width),
            false => (width, height),
        };
        self.object(
            number,
            &format!(
                "<< /Type /Page /Parent {PAGES} 0 R /MediaBox [0 0 {} {}] /Contents {content} 0 R \
                 /Resources {SHARED} 0 R >>",
                short(width),
                short(height)
            ),
        )?;
        self.pages.push(number);
        Ok(())
    }

    fn run(&mut self, run: &Run, height: f32, out: &mut String) -> io::Result<()> {
        // Closer than this, nobody sees that a letter isn't where it should be.
        const NEAR: f32 = 0.02;
        out.push_str("BT\n");
        // The font and the line, and where the next letter would stand by itself.
        let mut now: Option<(usize, f32, f32)> = None;
        for letter in &run.letters {
            let (known, fresh) = self.letters.get(run, letter);
            if let Some(fresh) = fresh {
                self.drawing(fresh)?;
            }
            let goes_on = now.is_some_and(|(font, line, _)| {
                font == known.font && (line - letter.y).abs() < NEAR
            });
            if !goes_on {
                if now.is_some() {
                    out.push_str(">] TJ\n");
                }
                let _ = write!(
                    out,
                    "/F{} {} Tf 1 0 0 1 {} {} Tm [<",
                    known.font,
                    short(run.size),
                    short(letter.x),
                    short(height - letter.y)
                );
            } else if let Some((_, _, at)) = now
                && (letter.x - at).abs() > NEAR
            {
                let back = (at - letter.x) / run.size * 1000.0;
                let _ = write!(out, "> {} <", short(back));
            }
            // Where the last letter was moved to, it is as good as exact.
            let from = now.filter(|(_, _, at)| goes_on && (letter.x - at).abs() <= NEAR);
            let from = from.map_or(letter.x, |(_, _, at)| at);
            now = Some((known.font, letter.y, from + known.wide / 1000.0 * run.size));
            let _ = write!(out, "{:02X}", known.code);
        }
        if now.is_some() {
            out.push_str(">] TJ\n");
        }
        out.push_str("ET\n");
        Ok(())
    }

    fn drawing(&mut self, fresh: Fresh) -> io::Result<()> {
        let wide = short(fresh.wide);
        let words = match fresh.drawn {
            Drawn::Outline { path, .. } if path.is_empty() => format!("{wide} 0 0 0 0 0 d1\n"),
            Drawn::Outline { path, frame } => {
                let [left, low, right, high] = frame.map(short);
                format!("{wide} 0 {left} {low} {right} {high} d1\n{path}f\n")
            }
            Drawn::Colors {
                side: (across, down),
                pixels,
                place,
            } => {
                let opacity: Vec<u8> = pixels.iter().map(|pixel| pixel[3]).collect();
                let about = |space: &str| {
                    format!(
                        "/Type /XObject /Subtype /Image /Width {across} /Height {down} \
                         /ColorSpace {space} /BitsPerComponent 8"
                    )
                };
                let mask = self.packed_stream(&about("/DeviceGray"), &opacity)?;
                let colors = format!("{} /SMask {mask} 0 R", about("/DeviceRGB"));
                let colors_at = self.packed_stream(&colors, &pixels_of(&pixels))?;
                self.colored.push((fresh.drawing, colors_at));
                let [left, low, width, height] = place.map(short);
                format!(
                    "{wide} 0 d0\nq {width} 0 0 {height} {left} {low} cm /L{} Do Q\n",
                    fresh.drawing
                )
            }
        };
        let number = self.packed_stream("", words.as_bytes())?;
        debug_assert_eq!(self.drawings.len(), fresh.drawing);
        self.drawings.push(number);
        Ok(())
    }

    /// Writes what is left, and returns what it was written to.
    pub fn finish(mut self) -> io::Result<W> {
        let mut fonts = String::new();
        for (at, font) in std::mem::take(&mut self.letters.fonts)
            .into_iter()
            .enumerate()
        {
            let words = self.packed_stream("", words_of(&font.letters).as_bytes())?;
            let mut drawings = String::new();
            let (mut names, mut widths) = (String::new(), String::new());
            for (code, (drawing, wide, _)) in font.letters.iter().enumerate() {
                let _ = write!(
                    drawings,
                    "/{} {} 0 R ",
                    called(code),
                    self.drawings[*drawing]
                );
                let _ = write!(names, "/{} ", called(code));
                let _ = write!(widths, "{} ", short(*wide));
            }
            let number = self.reserve();
            self.object(
                number,
                &format!(
                    "<< /Type /Font /Subtype /Type3 /Name /F{at} /FontBBox [0 0 0 0] \
                     /FontMatrix [0.001 0 0 0.001 0 0] /CharProcs << {drawings}>> \
                     /Encoding << /Type /Encoding /Differences [1 {names}] >> \
                     /FirstChar 1 /LastChar {} /Widths [{widths}] /ToUnicode {words} 0 R \
                     /Resources {SHARED} 0 R >>",
                    font.letters.len()
                ),
            )?;
            let _ = write!(fonts, "/F{at} {number} 0 R ");
        }
        let mut pictures = String::new();
        for (at, number) in self.pictures.iter().enumerate() {
            let _ = write!(pictures, "/P{at} {number} 0 R ");
        }
        for (at, number) in &self.colored {
            let _ = write!(pictures, "/L{at} {number} 0 R ");
        }
        self.object(
            SHARED,
            &format!("<< /Font << {fonts}>> /XObject << {pictures}>> >>"),
        )?;
        let kids: String = self
            .pages
            .iter()
            .map(|page| format!("{page} 0 R "))
            .collect();
        let count = self.pages.len();
        self.object(
            PAGES,
            &format!("<< /Type /Pages /Kids [{kids}] /Count {count} >>"),
        )?;
        self.object(CATALOG, &format!("<< /Type /Catalog /Pages {PAGES} 0 R >>"))?;
        let title = in_pdf(&self.title);
        self.object(ABOUT, &format!("<< /Title {title} /Producer (Doma) >>"))?;
        let table = self.written;
        let size = self.places.len() + 1;
        let mut end = format!("xref\n0 {size}\n0000000000 65535 f \n");
        for place in &self.places {
            let _ = writeln!(end, "{place:010} 00000 n ");
        }
        let _ = write!(
            end,
            "trailer\n<< /Size {size} /Root {CATALOG} 0 R /Info {ABOUT} 0 R >>\nstartxref\n{table}\n%%EOF\n"
        );
        self.put(end.as_bytes())?;
        self.to.flush()?;
        Ok(self.to)
    }
}

fn pixels_of(pixels: &[[u8; 4]]) -> Vec<u8> {
    let colors = pixels
        .iter()
        .flat_map(|[red, green, blue, _]| [*red, *green, *blue]);
    colors.collect()
}

/// A name for a letter that no program takes for a hint what the letter is: `aa`, `ab`.
fn called(code: usize) -> String {
    let letter = |at: usize| char::from(b'a' + at as u8);
    format!("x{}{}q", letter(code / 26), letter(code % 26))
}

/// Text as hexadecimal numbers, so nothing in it can be a command.
fn in_pdf(text: &str) -> String {
    format!("<FEFF{}>", in_numbers(text))
}

fn in_numbers(text: &str) -> String {
    text.encode_utf16()
        .map(|unit| format!("{unit:04X}"))
        .collect()
}

/// What each letter of a font says, for whoever searches or copies.
fn words_of(letters: &[(usize, f32, String)]) -> String {
    let said = letters.iter().enumerate();
    let said = said.filter(|(_, (_, _, said))| !said.is_empty());
    let said: Vec<String> = said
        .map(|(at, (_, _, said))| format!("<{:02X}> <{}>\n", at + 1, in_numbers(said)))
        .collect();
    let mut out = String::from(
        "/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n/CIDSystemInfo << /Registry (Adobe) \
         /Ordering (UCS) /Supplement 0 >> def\n/CMapName /Doma def\n/CMapType 2 def\n1 begincodespacerange\n\
         <00> <FF>\nendcodespacerange\n",
    );
    for some in said.chunks(100) {
        let _ = write!(
            out,
            "{} beginbfchar\n{}endbfchar\n",
            some.len(),
            some.concat()
        );
    }
    out + "endcmap\nCMapName currentdict /CMap defineresource pop\nend\nend\n"
}
