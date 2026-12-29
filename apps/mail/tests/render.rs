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
            "<script>hidden text</script><img width='1' height='1' src='https://invalid.example/pixel'>",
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

#[test]
fn sender_pictures_are_placeholders_until_the_isolated_helper_receives_pixels() {
    use doma_toolkit::Picture;
    let html = concat!(
        "<h1>At the lake</h1><img alt='Sunset' width='32' src='https://pictures.example/a?x=1&amp;y=2'>",
        "<p>One print</p><img alt='Other print' src='https://pictures.example/b'>"
    );
    let address = "https://pictures.example/a?x=1&y=2";
    let draw =
        |images| doma_mail::render_with_pictures(Path::new(PROGRAM), html, 416, &images).unwrap();
    let (blocked, addresses) = draw(Default::default());
    assert_eq!(addresses, [address, "https://pictures.example/b"]);
    let pixel = [203, 69, 188, 255];
    let picture = Picture {
        width: 64,
        height: 32,
        pixels: vec![pixel; 64 * 32].into(),
    };
    let (partial, again) = draw([(address.to_owned(), picture)].into());
    assert_eq!(again, addresses);
    assert_ne!(blocked, partial);
    assert!(partial.pixels.iter().any(|p| *p == pixel));
    assert!(blocked.pixels.iter().all(|p| *p != pixel));
}
