//! How long pictures of a full window of cells take on this computer. Run it with `--release`, or the numbers mean nothing.
//!
//! ```sh
//! cargo run --release -p doma-toolkit --example cells
//! ```

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use doma_toolkit::*;

const APP: AppInfo = AppInfo {
    id: "cells",
    name: "Cells",
};

struct Grid {
    rows: Vec<Arc<CellRow>>,
    columns: usize,
    seed: u32,
}

impl Grid {
    fn row(&mut self) -> Arc<CellRow> {
        const INKS: [(u8, u8, u8); 4] = [(0, 0, 0), (160, 20, 10), (10, 107, 10), (10, 36, 106)];
        const TEXT: &[u8] = b"let answer = window.rows().map(|row| row.text()); // drawn 1234567890 times, total {48213} ";
        self.seed = self.seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
        let from = (self.seed >> 16) as usize;
        let cells = (0..self.columns).map(|at| {
            let (r, g, b) = INKS[(at + from) / 7 % 4];
            Cell {
                sign: TEXT[(at + from) % TEXT.len()] as char,
                ink: Color::new(r, g, b, 255),
                ground: Color::new(255, 255, 255, 255),
                rule: Color::new(r, g, b, 255),
                form: if ((at + from) / 11).is_multiple_of(5) {
                    CellForm::BOLD
                } else {
                    CellForm::default()
                },
            }
        });
        Arc::new(CellRow {
            cells: cells.collect(),
            joined: Vec::new(),
        })
    }
}

impl App for Grid {
    type Msg = ();

    fn windows(&self) -> Vec<WindowSpec> {
        vec![WindowSpec::new("main", "Cells", 800.0, 600.0)]
    }

    fn view(&self, _: &str, cx: &ViewCx) -> View {
        let cells = Cells {
            rows: self.rows.clone(),
            size: CellSize::new(13.0, cx.look(), cx.scale()),
            left: 4,
            ground: Color::new(255, 255, 255, 255),
            over: Vec::new(),
        };
        column([
            menu_bar([Menu::help("cells")]),
            View::of("cells.grid", Kit::Terminal, cells),
        ])
    }

    fn event(&mut self, event: Event, _: &mut Cx<()>) {
        let What::Key(press) = event.what else { return };
        match press.key {
            Key::F(1) => {
                for at in 0..self.rows.len() {
                    self.rows[at] = self.row();
                }
            }
            Key::F(2) => {
                self.rows.remove(0);
                let row = self.row();
                self.rows.push(row);
            }
            Key::F(3) => {
                let last = self.rows.len() - 1;
                let mut row = (*self.rows[last]).clone();
                let cell = &mut row.cells[40];
                cell.sign = if cell.sign == 'x' { 'y' } else { 'x' };
                self.rows[last] = Arc::new(row);
            }
            _ => {}
        }
    }
}

fn main() {
    println!(
        "{:>10} {:>6} {:>8} {:>14} {:>10} {:>10}",
        "size", "scale", "cells", "everything new", "one more", "one letter"
    );
    for (width, height, scale) in [
        (1280.0, 661.0, 1.5),
        (1920.0, 1080.0, 1.0),
        (5120.0, 2160.0, 1.0),
    ] {
        let look = Look::built_in();
        let size = CellSize::new(13.0, look, scale);
        let columns = (width * scale) as i32 / size.wide;
        let rows = ((height - 20.0) * scale) as i32 / size.high;
        let mut app = Harness::unreviewed(APP, move |_, _| {
            let mut grid = Grid {
                rows: Vec::new(),
                columns: columns as usize,
                seed: 1,
            };
            grid.rows = (0..rows).map(|_| grid.row()).collect();
            grid
        });
        app.set_scale(scale);
        app.activate_window("main");
        app.resize("main", width, height);
        let mut time = |key: &str| {
            let mut times: Vec<Duration> = (0..201)
                .map(|_| {
                    let start = Instant::now();
                    app.press(key);
                    start.elapsed()
                })
                .collect();
            times.sort();
            format!("{:.2} ms", times[100].as_secs_f64() * 1000.0)
        };
        println!(
            "{:>10} {scale:>6} {:>8} {:>14} {:>10} {:>10}",
            format!("{width}x{height}"),
            columns * rows,
            time("F1"),
            time("F2"),
            time("F3")
        );
    }
}
