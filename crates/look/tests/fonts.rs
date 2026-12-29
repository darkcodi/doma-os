//! What is drawn in the font of the interface.

use std::path::Path;

use skrifa::{FontRef, MetadataProvider, instance::Size, outline::pen::PathElement};

fn font(name: &str) -> Vec<u8> {
    let fonts = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/fonts");
    std::fs::read(fonts.join(name)).expect("the font is there")
}

/// Wine had the thin "fi" and "fl" in the bold weight, too. Only the Arabic star is meant to be the same in both.
#[test]
fn no_bold_letter_has_the_drawing_of_the_normal_weight() {
    let files = ["tahoma.ttf", "tahomabd.ttf"].map(font);
    let [normal, bold] = files
        .each_ref()
        .map(|file| FontRef::new(file).expect("a font"));
    let drawing = |font: &FontRef, letter: u32| {
        let mut path: Vec<PathElement> = Vec::new();
        let outline = font.outline_glyphs().get(font.charmap().map(letter)?)?;
        outline.draw(Size::unscaled(), &mut path).ok()?;
        (!path.is_empty()).then_some(path)
    };
    let (mut compared, mut same) = (0, String::new());
    for (letter, _) in bold.charmap().mappings() {
        if let (Some(thin), Some(thick)) = (drawing(&normal, letter), drawing(&bold, letter)) {
            compared += 1;
            if thin == thick {
                same.extend(char::from_u32(letter));
            }
        }
    }
    assert!(compared > 800, "only {compared} letters are in both");
    assert_eq!(same, "\u{66d}");
}
