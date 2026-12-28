//! Letters in cells: what is painted, and how little of it when something is different.

use std::sync::Arc;

use doma_toolkit::*;

const APP: AppInfo = AppInfo {
    id: "cells",
    name: "Cells",
};
const WHITE: Color = Color::new(255, 255, 255, 255);
const BLACK: Color = Color::new(0, 0, 0, 255);
const RED: Color = Color::new(200, 0, 0, 255);

fn cell(sign: char, form: CellForm) -> Cell {
    Cell {
        sign,
        ink: BLACK,
        ground: WHITE,
        rule: BLACK,
        form,
    }
}

fn row(text: &str) -> CellRow {
    CellRow {
        cells: text
            .chars()
            .map(|sign| cell(sign, CellForm::default()))
            .collect(),
        joined: Vec::new(),
    }
}

/// Rows, and what happens to them with each press of F1: which row, which column and which letter. A row more than there are is
/// a new one at the end.
struct Grid {
    rows: Vec<Arc<CellRow>>,
    script: std::vec::IntoIter<(usize, usize, String)>,
}

impl App for Grid {
    type Msg = ();

    fn windows(&self) -> Vec<WindowSpec> {
        vec![WindowSpec::new("main", "Cells", 400.0, 200.0)]
    }

    fn view(&self, _: &str, cx: &ViewCx) -> View {
        let cells = Cells {
            rows: self.rows.clone(),
            size: CellSize::new(13.0, cx.look(), cx.scale()),
            left: 4,
            ground: WHITE,
            over: Vec::new(),
        };
        column([View::of("cells.grid", Kit::Terminal, cells)
            .name("Grid")
            .value(text_of(&self.rows))])
    }

    fn event(&mut self, event: Event, _: &mut Cx<()>) {
        if !matches!(event.what, What::Key(_)) {
            return;
        }
        let (at, column, what) = self.script.next().unwrap();
        if at == self.rows.len() {
            self.rows.remove(0);
            self.rows.push(Arc::new(row(&what)));
        } else {
            let own = Arc::make_mut(&mut self.rows[at]);
            own.cells[column].sign = what.chars().next().unwrap();
        }
    }
}

fn grid(rows: Vec<CellRow>, scale: f32) -> Harness<Grid> {
    scripted(rows, scale, Vec::new())
}

fn scripted(rows: Vec<CellRow>, scale: f32, script: Vec<(usize, usize, String)>) -> Harness<Grid> {
    let rows: Vec<_> = rows.into_iter().map(Arc::new).collect();
    let mut app = Harness::unreviewed(APP, move |_, _| Grid {
        rows: rows.clone(),
        script: script.clone().into_iter(),
    });
    app.set_scale(scale);
    app.activate_window("main");
    app
}

/// The colors of a cell that shows only this.
fn drawn(rows: Vec<CellRow>, scale: f32, cells: i32) -> Vec<[u8; 4]> {
    let size = CellSize::new(13.0, Look::built_in(), scale);
    let picture = grid(rows, scale).picture();
    (0..size.high)
        .flat_map(|y| (0..size.wide * cells).map(move |x| (x + 4, y)))
        .map(|(x, y)| picture.pixels[(y * picture.width as i32 + x) as usize])
        .collect()
}

fn one(cell: Cell, scale: f32) -> Vec<[u8; 4]> {
    let rest = Cell {
        sign: ' ',
        ground: WHITE,
        form: CellForm::default(),
        ..cell
    };
    let row = CellRow {
        cells: vec![cell, rest],
        joined: Vec::new(),
    };
    drawn(vec![row], scale, 2)
}

fn inked(pixels: &[[u8; 4]]) -> usize {
    pixels
        .iter()
        .filter(|pixel| **pixel != WHITE.to_array())
        .count()
}

#[test]
fn a_cell_is_as_wide_as_its_font_says() {
    for (scale, wide, high) in [(1.0, 8, 17), (1.25, 10, 22), (1.5, 12, 26), (2.0, 16, 35)] {
        let size = CellSize::new(13.0, Look::built_in(), scale);
        assert_eq!((size.wide, size.high), (wide, high), "at {scale}");
    }
}

#[test]
fn every_way_a_letter_can_look_is_different() {
    let looks: Vec<_> = [
        CellForm::default(),
        CellForm::BOLD,
        CellForm::ITALIC,
        CellForm::BOLD | CellForm::ITALIC,
        CellForm::STRIKE,
        CellForm::LINE,
        CellForm::DOUBLE_LINE,
        CellForm::WAVE,
        CellForm::DOTS,
        CellForm::DASHES,
    ]
    .map(|form| one(cell('g', form), 1.5))
    .into();
    for (at, look) in looks.iter().enumerate() {
        assert!(looks[..at].iter().all(|other| other != look), "number {at}");
    }
}

#[test]
fn nothing_is_open_between_blocks_and_lines() {
    for scale in [1.0, 1.25, 1.5, 2.0] {
        let full = drawn(vec![row("██"), row("██")], scale, 2);
        assert!(
            full.iter().all(|pixel| *pixel == BLACK.to_array()),
            "at {scale}"
        );
    }
}

#[test]
fn wide_letters_and_accents_belong_to_one_cell() {
    let plain = one(cell('e', CellForm::default()), 1.5);
    let mut accent = row("e ");
    accent.cells[0].form = CellForm::JOINED;
    accent.joined.push((0, "e\u{301}".into()));
    let accent = drawn(vec![accent], 1.5, 2);
    assert!(inked(&accent) > inked(&plain) + 3);

    let mut wide = row("Ж x");
    wide.cells[0].form = CellForm::WIDE;
    wide.cells[1].form = CellForm::REST;
    let app = grid(vec![wide], 1.5);
    assert_eq!(app.node("cells.grid").value.as_deref(), Some("Жx"));
}

#[test]
fn a_letter_that_nobody_has_shows_a_box_and_a_control_sign_nothing() {
    assert!(inked(&one(cell('\u{10fffd}', CellForm::default()), 1.5)) > 10);
    assert_eq!(inked(&one(cell('\u{7}', CellForm::default()), 1.5)), 0);
}

/// They are drawn without a font, because hardly any has them.
#[test]
fn signs_that_programs_draw_with_are_no_empty_boxes() {
    for scale in [1.0, 1.5] {
        let missing = one(cell('\u{10fffd}', CellForm::default()), scale);
        for sign in "⎿⏴⏵⏶⏷⏸⏹⏺│".chars() {
            let own = one(cell(sign, CellForm::default()), scale);
            assert!(own != missing && inked(&own) > 10, "{sign} at {scale}");
        }
    }
}

#[test]
fn only_the_cells_that_differ_are_painted() {
    let rows = (0..8).map(|at| row(&format!("{at:030}")));
    let mut app = scripted(rows.collect(), 1.5, vec![(3, 12, "x".into())]);
    let size = CellSize::new(13.0, Look::built_in(), 1.5);
    let before = app.counts();
    app.press("F1");
    let after = app.counts();
    assert_eq!(after.frames - before.frames, 1);
    let cell = (size.wide * size.high) as u64;
    assert!(after.damaged_pixels - before.damaged_pixels <= 3 * cell);
}

/// Whatever is painted bit by bit has to look as if it had been painted at once.
#[test]
fn parts_add_up_to_the_whole_picture() {
    for scale in [1.0, 1.5] {
        let mut seed = 7u32;
        let script: Vec<_> = (0..60)
            .map(|step| {
                seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
                let (at, column) = ((seed >> 8) % 9, (seed >> 16) % 32);
                let sign = ["f", "W", "│", " ", "Å", "g"][(seed >> 24) as usize % 6];
                match step % 7 {
                    6 => (9, 0, "jWf ".repeat(8)),
                    _ => (at as usize, column as usize, sign.to_string()),
                }
            })
            .collect();
        let rows = (0..9).map(|_| row(&"fjW_".repeat(8))).collect();
        let mut app = scripted(rows, scale, script);
        for step in 0..60 {
            app.press("F1");
            assert_eq!(app.repaint("main"), (0, 0), "after step {step} at {scale}");
        }
    }
}

#[test]
fn a_ground_goes_to_the_edges_of_its_cell() {
    let red = Cell {
        ground: RED,
        ..cell(' ', CellForm::default())
    };
    let pixels = one(red, 1.5);
    let count = pixels
        .iter()
        .filter(|pixel| **pixel == RED.to_array())
        .count();
    assert_eq!(count, 12 * 26);
}
