//! The test page: a PDF of one page that says which printer it is from, with colors, greys and thin lines.

use crate::cups::{Paper, Printer};

/// In points, 72 to an inch.
const LETTER: (u32, u32) = (612, 792);
const A4: (u32, u32) = (595, 842);

pub fn test_page(printer: &Printer) -> Vec<u8> {
    let (width, height) = match printer.paper.contains(&Paper::A4) {
        false if printer.paper.contains(&Paper::Letter) => LETTER,
        _ => A4,
    };
    let top = height - 90;
    let mut draw = format!("0.7 w 48 48 {} {} re S\n", width - 96, height - 96);
    let mut say = |size: u32, bold: bool, down: u32, text: &str| {
        let font = if bold { "B" } else { "F" };
        let at = top - down;
        draw += &format!(
            "BT /{font} {size} Tf 72 {at} Td ({}) Tj ET\n",
            escaped(text)
        );
    };
    say(26, true, 0, "Doma");
    say(16, true, 40, "This is a test page.");
    say(11, false, 62, "If you can read it, the printer works.");
    say(11, false, 100, &format!("Printer: {}", printer.name));
    if !printer.model.is_empty() {
        say(11, false, 116, &format!("Model: {}", printer.model));
    }
    if !printer.place.is_empty() {
        say(11, false, 132, &format!("Place: {}", printer.place));
    }
    say(11, false, 174, "Colors:");
    say(11, false, 254, "Greys, from white to black:");
    say(11, false, 334, "Lines, from thin to thick:");
    let colors = [
        "0 1 1", "1 0 1", "1 1 0", "1 0 0", "0 1 0", "0 0 1", "0 0 0",
    ];
    for (at, color) in colors.iter().enumerate() {
        let left = 72 + at * 60;
        draw += &format!("{color} rg {left} {} 52 40 re f\n", top - 226);
    }
    for at in 0..11 {
        let (left, grey) = (72 + at * 38, 1.0 - at as f32 / 10.0);
        draw += &format!("{grey:.1} g {left} {} 38 40 re f\n", top - 306);
    }
    for at in 0..6 {
        let (width, down) = (0.25 * (1 << at) as f32, 350 + at * 12);
        let at = top - down;
        draw += &format!("{width} w 72 {at} m 490 {at} l S\n");
    }
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_owned(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".into(),
        format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {width} {height}] /Contents 4 0 R \
             /Resources << /Font << /F 5 0 R /B 6 0 R >> >> >>"
        ),
        format!("<< /Length {} >>\nstream\n{draw}endstream", draw.len()),
        font("Helvetica"),
        font("Helvetica-Bold"),
    ];
    let mut file = String::from("%PDF-1.4\n");
    let mut places = Vec::new();
    for (at, object) in objects.iter().enumerate() {
        places.push(file.len());
        file += &format!("{} 0 obj\n{object}\nendobj\n", at + 1);
    }
    let table = file.len();
    file += &format!("xref\n0 {}\n0000000000 65535 f \n", places.len() + 1);
    for place in &places {
        file += &format!("{place:010} 00000 n \n");
    }
    file += &format!(
        "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{table}\n%%EOF\n",
        places.len() + 1
    );
    file.into_bytes()
}

fn font(name: &str) -> String {
    format!("<< /Type /Font /Subtype /Type1 /BaseFont /{name} /Encoding /WinAnsiEncoding >>")
}

/// Letters that the fonts in every printer have. The rest of the world's become a question mark, and only on this page.
fn escaped(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        match c {
            '(' | ')' | '\\' => out.extend(['\\', c]),
            ' '..='~' => out.push(c),
            '\u{A0}'..='\u{FF}' => out += &format!("\\{:03o}", c as u32),
            _ => out.push('?'),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_places_in_the_file_are_right_and_a_name_cannot_write_into_it() {
        let printer = Printer {
            name: "Büro) Tj (x\\ 打印机".into(),
            paper: vec![Paper::Letter],
            ..Printer::default()
        };
        let file = String::from_utf8(test_page(&printer)).unwrap();
        assert!(file.contains("(Printer: B\\374ro\\) Tj \\(x\\\\ ???) Tj"));
        assert!(file.contains("[0 0 612 792]"));
        let table = file.split("startxref\n").nth(1).unwrap();
        let table: usize = table.lines().next().unwrap().parse().unwrap();
        assert!(file[table..].starts_with("xref"));
        for (at, line) in file[table..].lines().skip(3).take(6).enumerate() {
            let place: usize = line[..10].parse().unwrap();
            assert!(file[place..].starts_with(&format!("{} 0 obj", at + 1)));
        }
    }
}
