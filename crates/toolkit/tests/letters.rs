//! Letters of the interface, pixel by pixel. What they are compared with is cut out of the design's pictures.

use doma_look::{Color, LookPlace, Type};
use doma_toolkit::{
    Canvas, Drawn, Op, Painter, Point, Rect, Region, Size, TextEngine, TextLayout, TextSpec,
};

/// The balloon of the uncommitted changes.
const CLICK: &str = "
.......#.........#....
..####.#.#.......#....
.#.....#.........#....
#......#.#..####.#...#
#......#.#.#.....#..#.
#......#.#.#.....#.#..
#......#.#.#.....##...
#......#.#.#.....#.#..
.#.....#.#.#.....#..#.
..####.#.#..####.#...#";
const NOT: &str = "
.................##..
.................##..
######...#####..#####
###..##.##...##..##..
##...##.##...##..##..
##...##.##...##..##..
##...##.##...##..##..
##...##.##...##..##..
##...##..#####....###";

fn lay_out(text: &str, style: Type, scale: f32) -> TextLayout {
    let place = LookPlace::find();
    let (look, _) = place.load();
    let mut engine = TextEngine::new(&place, &look).unwrap();
    engine.layout(&TextSpec::new(text, style), &look, scale)
}

/// The text in black on white, without the white around it. Nothing in it may be gray.
fn drawn(text: &str, style: Type, scale: f32) -> Vec<String> {
    let text = lay_out(text, style, scale);
    let size = Size::new(text.size().width + 8, text.size().height + 8);
    let mut pixels = vec![255; (size.width * size.height * 4) as usize];
    let clip = Rect::from_size(size);
    let ops = vec![Op::Text {
        text,
        at: Point::new(4, 4),
        ink: Color::new(0, 0, 0, 255),
        tones: Vec::new(),
    }];
    let mut canvas = Canvas {
        pixels: &mut pixels,
        size,
    };
    let list = [Drawn { key: 0, clip, ops }];
    Painter::new().paint(&list, &Region::of(clip), &mut canvas, false);
    let rows = pixels.chunks(size.width as usize * 4).map(|row| {
        let row = row.chunks(4).map(|pixel| match pixel {
            [0, 0, 0, 255] => '#',
            [255, 255, 255, 255] => '.',
            _ => '?',
        });
        row.collect::<String>()
    });
    let rows: Vec<String> = rows.filter(|row| row.contains(['#', '?'])).collect();
    let left = rows.iter().filter_map(|row| row.find(['#', '?'])).min();
    let right = rows.iter().filter_map(|row| row.rfind(['#', '?'])).max();
    let (left, right) = (left.unwrap(), right.unwrap());
    rows.iter()
        .map(|row| row[left..=right].to_string())
        .collect()
}

fn design(rows: &str, times: usize) -> Vec<String> {
    let rows = rows.trim().lines();
    rows.flat_map(|row| {
        let row: String = row
            .chars()
            .flat_map(|pixel| std::iter::repeat_n(pixel, times))
            .collect();
        std::iter::repeat_n(row, times)
    })
    .collect()
}

#[test]
fn words_are_the_same_pixels_as_in_the_design() {
    for (scale, times) in [(1.0, 1), (2.0, 2)] {
        assert_eq!(drawn("Click", Type::Body, scale), design(CLICK, times));
        assert_eq!(drawn("not", Type::Strong, scale), design(NOT, times));
    }
}

#[test]
fn a_letter_without_pixels_is_hard_as_well() {
    for row in drawn("Łódź, Čeština", Type::Body, 1.0) {
        assert!(!row.contains('?'), "{row}");
    }
}

#[test]
fn text_is_as_wide_as_its_letters() {
    // 276 in the design's picture, and the air after the last letter.
    let line = "Click here to look at them, then commit and push.";
    assert_eq!(lay_out(line, Type::Body, 1.0).size().width, 278);
    assert_eq!(lay_out(line, Type::Body, 2.0).size().width, 556);
    // Wrapped into exactly this width, it stays on one line.
    let place = LookPlace::find();
    let (look, _) = place.load();
    let mut engine = TextEngine::new(&place, &look).unwrap();
    let wrapped = engine.layout(&TextSpec::new(line, Type::Body).wrapped(278), &look, 1.0);
    assert_eq!(
        wrapped.size(),
        engine
            .layout(&TextSpec::new(line, Type::Body), &look, 1.0)
            .size()
    );
}

/// A box is as wide as the words in it say, and then they are laid out in exactly that width. Between whole scales, letters
/// don't add up to whole pixels: the first sentence is 276.003 wide at 150%.
#[test]
fn text_fits_into_its_own_width_at_every_scale() {
    let place = LookPlace::find();
    let (look, _) = place.load();
    let mut engine = TextEngine::new(&place, &look).unwrap();
    let mut broken = Vec::new();
    for scale in [1.0, 1.25, 1.5, 1.75, 2.0] {
        for line in [
            "Everything it starts, for 15 minutes",
            "Everything it starts, for 4 hours",
            "Terminal and everything it starts, for 4 hours",
            "Click here to look at them, then commit and push.",
        ] {
            for style in [Type::Body, Type::Strong, Type::Note, Type::Label] {
                let own = engine.layout(&TextSpec::new(line, style), &look, scale);
                let wrapped = TextSpec::new(line, style).wrapped(own.size().width);
                if engine.layout(&wrapped, &look, scale).size() != own.size() {
                    broken.push(format!("{line:?} as {style:?} at {scale}"));
                }
            }
        }
    }
    assert!(broken.is_empty(), "{broken:#?}");
}
