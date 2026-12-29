//! The harness only sees this made-up screen, and time advances by the test clock.
use super::*;
use doma_paint::files;
fn sample() -> Frame {
    Frame {
        picture: Arc::new(Picture {
            width: 640,
            height: 240,
            pixels: vec![[255; 4]; 640 * 240].into(),
        }),
        monitors: vec![Monitor {
            name: "Screen".into(),
            part: Rect::new(0, 0, 640, 240),
        }],
    }
}
fn bench(mode: usize, delay: usize) -> Harness<Snips> {
    Harness::new(APP, move |start, c| Snips {
        mode,
        delay,
        sample: Some(|_| sample()),
        ..Snips::new(start, c)
    })
}
fn drag(h: &mut Harness<Snips>, id: &str, from: (f64, f64), to: (f64, f64)) {
    h.point_at(id, from.0, from.1);
    h.press_button(MouseButton::Left);
    h.point_at(id, to.0, to.1);
    h.release_button(MouseButton::Left);
}

#[test]
fn snipping_hides_for_the_delay_then_adjusts_and_repeats_a_crop() {
    let mut h = bench(0, 2);
    h.click("new");
    h.pass(Duration::from_millis(4999));
    assert!(h.windows().is_empty());
    h.pass(Duration::from_millis(1));
    h.resize("snipping.area.0", 640., 240.);
    drag(&mut h, "area", (0.25, 0.25), (0.75, 0.75));
    drag(&mut h, "area", (0.75, 0.5), (0.875, 0.5));
    h.press("Return");
    assert_eq!(h.node("size").name, "400 × 120 pixels");
    h.point_at("new", 0.95, 0.5);
    h.press_button(MouseButton::Left);
    h.release_button(MouseButton::Left);
    h.click("again");
    h.pass(Duration::from_secs(5));
    assert_eq!(h.node("size").name, "400 × 120 pixels");
    h.call(&[AREA]);
    h.pass(Duration::from_millis(80));
    h.press("Esc");
    assert_eq!(h.node("size").name, "400 × 120 pixels");
}

#[test]
fn snipping_draws_edits_undoes_and_copies_the_marked_pixels() {
    let mut h = bench(2, 0);
    h.click("new");
    h.pass(Duration::from_millis(80));
    h.click("color.20");
    drag(&mut h, "picture", (0.25, 0.5), (0.75, 0.5));
    h.click("text");
    h.point_at("picture", 0.4, 0.3);
    h.press_button(MouseButton::Left);
    h.release_button(MouseButton::Left);
    h.type_text("Open this");
    h.click("ok");
    h.point_at("picture", 0.41, 0.32);
    h.press_button(MouseButton::Left);
    h.release_button(MouseButton::Left);
    h.press("Ctrl+A");
    h.type_text("Changed");
    h.press("Return");
    h.click("undo");
    h.click("more");
    h.click("paint.cancel");
    h.press("Ctrl+C");
    h.wait();
    let (mime, data) = &h.copied().unwrap().forms[0];
    assert_eq!(mime, "image/png");
    let result = files::decode(data).unwrap();
    assert_eq!((result.width, result.height), (640, 240));
    assert_eq!(result.get(320, 120), Some([0, 0, 255, 255]));
    assert!(result.pixels[..100 * 640].iter().any(|p| *p != [255; 4]));
    h.set_scale(1.5);
    h.click("erase");
    h.click("picture");
    h.press("Ctrl+Z");
}

#[test]
fn snipping_undo_restores_underlying_pixels_and_previous_text() {
    let mut doc = Document::new(sample().picture);
    let color = Look::built_in().palette[16];
    for tool in [Tool::Box, Tool::Arrow, Tool::Pen] {
        let mut m = Mark::start(tool, Point::new(10, 10), color);
        m.extend(Point::new(120, 90));
        doc.change(None, Some(m));
        let marked = files::decode(&doc.png(true).unwrap()).unwrap();
        assert!(marked.pixels.iter().any(|p| p[0] > p[1]));
        doc.undo();
    }
    let mut writer = Writer::new().unwrap();
    let mut label = |s: &str| Mark::label(Point::new(1, 1), s.into(), color, &mut writer);
    doc.change(None, Some(label("one")));
    let first = doc.png(true).unwrap();
    doc.change(Some(0), Some(label("two")));
    assert_ne!(doc.png(true).unwrap(), first);
    doc.change(Some(0), None);
    doc.undo();
    doc.undo();
    assert_eq!(doc.png(true).unwrap(), first);
    doc.undo();
    assert_eq!(
        files::decode(&doc.png(true).unwrap())
            .unwrap()
            .pixels
            .as_slice(),
        &sample().picture.pixels[..]
    );
}

#[test]
fn snipping_saves_only_the_crop_privately_and_never_overwrites_an_unasked_name() {
    use std::os::unix::fs::PermissionsExt;
    let folder = tempfile::tempdir().unwrap();
    let base = folder.path().join("menu");
    let path = base.with_extension("png");
    let doc = Document::new(crop(&sample().picture, Rect::new(81, 83, 100, 75)));
    assert_eq!(save(&doc, base.clone()).unwrap(), "menu.png");
    let data = std::fs::read(&path).unwrap();
    assert_eq!(path.metadata().unwrap().permissions().mode() & 0o077, 0);
    let decoded = files::decode(&data).unwrap();
    assert_eq!((decoded.width, decoded.height), (100, 75));
    assert!(save(&Document::new(sample().picture), base).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), data);
}

#[test]
fn snipping_window_picker_takes_only_the_chosen_source() {
    let mut h = Harness::new(APP, |start, c| {
        let src = Source {
            id: "window-4".into(),
            kind: doma_portal::dialogs::share::Kind::Window,
            name: "Notes".into(),
            detail: "Notepad".into(),
        };
        Snips {
            sample: Some(|target| {
                assert_eq!(target, &Target::Window("window-4".into()));
                sample()
            }),
            ask: Some(Ask::Windows(vec![src], 0)),
            ..Snips::new(start, c)
        }
    });
    h.activate_window(DIALOG);
    h.click("ok");
    assert!(h.windows().is_empty());
    h.pass(Duration::from_millis(80));
    assert_eq!(h.node("size").name, "640 × 240 pixels");
    h.click("menu.view");
    h.click("actual");
    assert!(h.has("scroll"));
    h.press("F1");
    assert!(h.has("help"));
    h.press("Esc");
}

#[test]
fn snipping_shortcut_starts_without_an_editor_and_esc_leaves_no_capture() {
    let mut h = Harness::with(
        APP,
        1.5,
        serde_json::Value::Null,
        vec![AREA.into()],
        |start, c| Snips {
            sample: Some(|target| {
                assert_eq!(target, &Target::Area);
                sample()
            }),
            ..Snips::new(start, c)
        },
    );
    assert!(h.windows().is_empty());
    h.pass(Duration::from_millis(80));
    assert!(h.has("area"));
    h.press("Esc");
    assert!(h.windows().is_empty());
    assert!(h.copied().is_none());
}

#[test]
fn snipping_every_display_can_finish_or_cancel_the_selection() {
    let mut h = Harness::new(APP, |start, c| Snips {
        sample: Some(|_| {
            let mut frame = sample();
            frame.monitors = ["Left", "Right"]
                .into_iter()
                .enumerate()
                .map(|(i, name)| Monitor {
                    name: name.into(),
                    part: Rect::new(i as i32 * 320, 0, 320, 240),
                })
                .collect();
            frame
        }),
        ..Snips::new(start, c)
    });
    h.set_displays(&["Left", "Right"]);
    for key in ["Esc", "Return"] {
        h.click("new");
        h.pass(Duration::from_millis(80));
        let overlays = h.windows();
        assert_eq!(overlays.len(), 2);
        for window in overlays {
            assert!(
                matches!(&window.kind, Kind::Bar(bar) if bar.keyboard == BarKeyboard::Exclusive)
            );
        }
        // The shell stops showing the first overlay after its display is unplugged.
        h.set_displays(&["Right"]);
        h.activate_window("snipping.area.1");
        h.resize("snipping.area.1", 320., 240.);
        drag(&mut h, "area", (0.25, 0.25), (0.75, 0.75));
        h.press(key);
        assert_eq!(h.active_window(), MAIN);
        assert_eq!(h.has("picture"), key == "Return");
        h.set_displays(&["Left", "Right"]);
    }
}

#[test]
fn snipping_copies_the_area_without_enter_and_keeps_the_png_for_paste() {
    let mut h = Harness::new(APP, |start, c| Snips {
        sample: Some(|_| {
            let mut frame = sample();
            let mut pixels = frame.picture.pixels.to_vec();
            pixels[60 * 640 + 160] = [10, 20, 30, 255];
            frame.picture = Arc::new(Picture {
                width: 640,
                height: 240,
                pixels: pixels.into(),
            });
            frame
        }),
        ..Snips::new(start, c)
    });
    h.others_copy(Carried::text("keep"));
    h.call(&[AREA]);
    h.pass(Duration::from_millis(80));
    h.resize("snipping.area.0", 640., 240.);
    h.press("Ctrl+C");
    h.wait();
    assert_eq!(h.clipboard(), "keep");
    drag(&mut h, "area", (0.25, 0.25), (0.75, 0.75));
    h.press("Ctrl+C");
    h.wait();
    assert!(h.windows().is_empty());
    assert!(!h.has_quit());
    let [(mime, bytes)] = h.copied().unwrap().forms.as_slice() else {
        panic!("expected just a PNG");
    };
    assert_eq!(mime, "image/png");
    let crop = files::decode(bytes).unwrap();
    assert_eq!((crop.width, crop.height), (320, 120));
    assert_eq!(crop.get(0, 0), Some([10, 20, 30, 255]));
    h.others_copy(Carried::text("next"));
    assert!(h.has_quit());
}
