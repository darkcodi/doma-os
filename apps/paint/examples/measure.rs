//! How much work a frame is while somebody draws on a picture of 3840 x 2160, with everything from the mouse to the pixels of the
//! window. It counts milliseconds of the processor, all of its cores together, so other programs that are busy change little. A
//! display with 60 Hz leaves 16.6 ms for a frame.
//!
//! ```sh
//! DOMA_REVIEW=off cargo run --release -p doma-paint --example measure
//! ```

use std::time::Duration;

use doma_paint::{APP, Paint, files};
use doma_toolkit::*;

/// How many places the mouse says between two frames.
const EVENTS: usize = 8;

fn main() {
    let folder = std::env::temp_dir().join(format!("paint-measure-{}", std::process::id()));
    std::fs::create_dir_all(&folder).expect("a folder for the picture");
    let file = folder.join("large.png");
    let mut image = doma_paint::image::Image::plain(3840, 2160, [255; 4]);
    for at in 0..4000 {
        let (x, y) = (at * 97 % 3800, at * 53 % 2140);
        image.fill(x, y, 60, 9, [at as u8, (at >> 3) as u8, 120, 255]);
    }
    let bytes = files::encode(image.all(), files::Form::Png, true).expect("a picture");
    std::fs::write(&file, bytes).expect("room for the picture");
    let args = vec![file.display().to_string()];
    let mut app = Harness::with(APP, 1.5, serde_json::Value::Null, args, Paint::new);
    app.wait();
    app.resize("paint", 1280.0, 680.0);

    println!("{:44} {:>8} {:>8} {:>8}", "", "middle", "95%", "longest");
    for (zoom, name) in [
        ("paint.fit", "all of it shows"),
        ("paint.zoom.100", "at 100%"),
    ] {
        app.invoke("paint", zoom, "click", None).expect("the zoom");
        for (tool, option) in [
            ("pencil", ""),
            ("brush", "paint.brush.0.2"),
            ("eraser", "paint.eraser.48"),
            ("line", "paint.line.12"),
            ("ellipse", "paint.filling.outline"),
            ("ellipse", "paint.filling.solid"),
            ("select", ""),
        ] {
            app.click(&format!("paint.tool.{tool}"));
            if !option.is_empty() {
                app.click(option);
            }
            let what = match option {
                "" => format!("{tool}, {name}"),
                option => format!("{tool} ({}), {name}", option.trim_start_matches("paint.")),
            };
            print(&what, draw(&mut app, 0.05));
            if tool == "select" {
                // What is selected now is a large part, and is moved. That begins in its middle, away from the grips.
                print(&format!("moving that, {name}"), draw(&mut app, 0.3));
                app.press("Escape");
            }
            app.press("Ctrl+Z");
        }
    }
    let _ = std::fs::remove_dir_all(folder);
}

/// Goes over the whole paper in 120 frames, from this part of its width.
fn draw(app: &mut Harness<Paint>, from: f64) -> Vec<Duration> {
    let place = app.node("paint.view").bounds;
    let mut times = Vec::new();
    let at = |part: f64| {
        let x = place.x + place.width * (from + (0.9 - from) * part);
        let y = place.y + place.height * (0.1 + from / 2.0 + 0.7 * (part * 7.0).sin().abs() * part);
        (x, y)
    };
    let (x, y) = at(0.0);
    app.move_to(x, y);
    app.press_button(MouseButton::Left);
    for frame in 1..=120 {
        let part = |event: usize| (frame as f64 - 1.0 + (event + 1) as f64 / EVENTS as f64) / 120.0;
        let began = used();
        app.move_through((0..EVENTS).map(|event| at(part(event))));
        times.push(used().saturating_sub(began));
    }
    app.release_button(MouseButton::Left);
    times
}

/// The time of the processor that this program has had so far.
fn used() -> Duration {
    let time = rustix::time::clock_gettime(rustix::time::ClockId::ProcessCPUTime);
    Duration::new(time.tv_sec as u64, time.tv_nsec as u32)
}

fn print(what: &str, mut times: Vec<Duration>) {
    times.sort();
    let at = |part: f64| times[((times.len() - 1) as f64 * part) as usize].as_secs_f64() * 1000.0;
    println!(
        "{what:44} {:>8.2} {:>8.2} {:>8.2}",
        at(0.5),
        at(0.95),
        at(1.0)
    );
}
