//! How long a long text takes: `cargo run --release -p doma-pages --example long_text 100` for one of 100 MB. With a further word,
//! all of it is one line.

use doma_pages::{CM, Form, Maker, Pdf, Start, Turned};
use std::time::Instant;

fn main() -> Result<(), String> {
    let megabytes: usize = std::env::args()
        .nth(1)
        .and_then(|n| n.parse().ok())
        .unwrap_or(10);
    // No two lines are the same, or the second one would cost nothing.
    let line = |at| {
        format!(
            "{at}: the ferry leaves at 18:05 and doesn't wait for anybody, and the next one goes at 20:40.\n"
        )
    };
    let mut text: String = (0..(megabytes << 20) / 90).map(line).collect();
    if std::env::args().count() > 2 {
        text = text.replace('\n', " ");
    }
    let form = Form {
        width: 21.0 * CM,
        height: 29.7 * CM,
        margins: [2.0 * CM; 4],
        edges: [0.0; 4],
        head: Some("long.txt".into()),
        foot: true,
        even: false,
    };
    let begin = Instant::now();
    let mut maker = Maker::new()?;
    println!("fonts: {:?}", begin.elapsed());
    let begin = Instant::now();
    maker.page(&text, &form, Start::default(), 1);
    println!("the first page: {:?}", begin.elapsed());
    let (begin, mut pages) = (Instant::now(), 0);
    maker.count(&text, &form, |new, _| {
        pages += new.len();
        true
    });
    println!("{pages} pages counted: {:?}", begin.elapsed());
    let begin = Instant::now();
    let said = |error: std::io::Error| error.to_string();
    let mut pdf = Pdf::new(Vec::new(), "long.txt", Turned::No).map_err(said)?;
    maker.each(&text, &form, |_, page| pdf.page(&page).is_ok());
    let bytes = pdf.finish().map_err(said)?.len();
    println!("a PDF of {} KB: {:?}", bytes >> 10, begin.elapsed());
    Ok(())
}
