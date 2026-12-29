//! Launch the actual renderer with anonymous input and check the pixels
//! accepted by the parent. No session, account or desktop is involved.
use doma_mail::render_at;
use std::path::Path;

const PROGRAM: &str = env!("CARGO_BIN_EXE_doma-mail");

#[test]
fn formatting_is_drawn_in_the_isolated_process_and_active_content_does_nothing() {
    let draw = |html| render_at(Path::new(PROGRAM), html, 416).unwrap();
    let expected = draw("<h2>News</h2><p><b>Hello!</b></p>");
    assert!(expected.pixels.iter().any(|p| p != &expected.pixels[0]));
    assert_ne!(expected, draw("<p>News</p><p>Hello!</p>"));
    assert_eq!(
        expected,
        draw(concat!(
            "<head><style>hidden</style></head><h2>News</h2>",
            "<script>hidden text</script><img src='https://invalid.example/pixel'>",
            "<iframe src='file:///etc/passwd'>hidden</iframe>",
            "<p><b>Hello!</b></p>"
        ))
    );
    assert!(draw(&"<p>Long message</p>".repeat(100)).height > 2500);
}

#[test]
fn a_missing_renderer_or_oversized_input_leaves_only_plain_text() {
    assert!(render_at(Path::new("/no/such/renderer"), "<p>A</p>", 416).is_err());
    assert!(render_at(Path::new(PROGRAM), "<p>A</p>", u32::MAX).is_err());
    assert!(render_at(Path::new(PROGRAM), &"x".repeat(3 << 20), 416).is_err());
    assert!(render_at(Path::new(PROGRAM), "<script>nothing</script>", 416).is_err());
}
