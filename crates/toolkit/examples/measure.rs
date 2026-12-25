//! How long pictures take on this computer. Run it with `--release`, or the numbers mean nothing.
//!
//! ```sh
//! cargo run --release -p doma-toolkit --example measure
//! ```
//!
//! Half of a frame is the budget: 4.1 ms at 120 Hz and 8.3 ms at 60 Hz (docs/PERFORMANCE.md).

#[path = "../tests/gallery/show.rs"]
mod show;

use std::time::Instant;

use doma_toolkit::*;

fn main() {
    println!(
        "{:>12} {:>6} {:>10} {:>10} {:>10} {:>10}",
        "size", "scale", "first", "everything", "one row", "scrolling"
    );
    for (width, height, scale) in [
        (640.0, 560.0, 1.0),
        (1440.0, 900.0, 1.0),
        (1920.0, 1080.0, 1.0),
        (2560.0, 1080.0, 2.0),
        (5120.0, 2160.0, 1.0),
    ] {
        let start = Instant::now();
        let mut app = Harness::with(
            show::APP,
            scale,
            serde_json::Value::Null,
            Vec::new(),
            show::Gallery::new,
        );
        app.activate_window("controls");
        app.resize("controls", width, height);
        let first = start.elapsed();
        let all = middle(|| app.measure_repaint("controls"));
        let mut at = 0;
        let row = middle(|| {
            at = (at + 1) % 5;
            let start = Instant::now();
            app.press(if at < 3 { "Down" } else { "Up" });
            start.elapsed()
        });
        app.hover("gallery.list");
        let scrolling = middle(|| {
            let start = Instant::now();
            app.scroll("gallery.list", 20.0);
            start.elapsed()
        });
        let ms = |time: std::time::Duration| format!("{:.2} ms", time.as_secs_f64() * 1000.0);
        println!(
            "{:>12} {scale:>6} {:>10} {:>10} {:>10} {:>10}",
            format!("{width}x{height}"),
            ms(first),
            ms(all),
            ms(row),
            ms(scrolling)
        );
    }
}

fn middle(mut work: impl FnMut() -> std::time::Duration) -> std::time::Duration {
    let mut times: Vec<_> = (0..41).map(|_| work()).collect();
    times.sort();
    times[times.len() / 2]
}
