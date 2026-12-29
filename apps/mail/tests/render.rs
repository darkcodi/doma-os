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
    assert!(partial.pixels.contains(&pixel));
    assert!(!blocked.pixels.contains(&pixel));
}

#[test]
fn only_literal_visible_images_qualify_even_among_stylesheets_and_active_elements() {
    use std::collections::BTreeMap;
    let html = concat!(
        "<head><link rel='stylesheet' href='https://style.example/a'>",
        "<style>@import 'https://style.example/import';</style></head>",
        "<p style='background-image:url(https://other.example/back)'>Visible</p>",
        "<script><img src='https://script.example/a'></script>",
        "<svg><image href='https://svg.example/a'/></svg>",
        "<div hidden><div><img src='https://hidden.example/a'></div></div>",
        "<span style='DISPLAY: none !important'><img src='https://hidden.example/b'></span>",
        "<img style='width: 1px' src='https://pixel.example/a'>",
        "<img src='https://someone:secret@pictures.example/a'>",
        "<img src='file:///tmp/a'><img src='http://pictures.example/a'>",
        "<img srcset='https://other.example/b 2x' src='https://pictures.example/a'>",
        "<img src='https://pictures.example/a'><img src='https://pictures.example/b'>",
    );
    let (_, urls) =
        doma_mail::render_with_pictures(Path::new(PROGRAM), html, 384, &BTreeMap::new()).unwrap();
    assert_eq!(
        urls,
        ["https://pictures.example/a", "https://pictures.example/b"]
    );
}

#[test]
fn inline_styles_are_local_formatting_and_inherit_only_within_their_element() {
    let draw = |html| render_at(Path::new(PROGRAM), html, 416).unwrap();
    let semantic = draw("<p><b>News <u>today</u></b> only</p>");
    assert_eq!(
        semantic,
        draw(
            "<p><span style='font-weight: 700'>News <span style='text-decoration: underline'>today</span></span> only</p>"
        )
    );
    assert_ne!(semantic, draw("<p>News today only</p>"));
    assert_eq!(
        draw("<h1>Prints</h1>"),
        draw("<p style='font-size:24px; font-weight:bold'>Prints</p>")
    );
    assert_eq!(
        draw("<p style='background:url(https://never.example/x)'>Text</p>"),
        draw("<p>Text</p>")
    );
    assert_ne!(
        draw("<p style='text-align:center'>Text</p>"),
        draw("<p>Text</p>")
    );
    assert_ne!(draw("<pre>abc\n</pre>"), draw("<p>abc</p>"));
}

#[test]
fn slots_cannot_supply_malformed_or_unbounded_pixel_buffers_to_the_painter() {
    use doma_toolkit::Picture;
    let src = "https://pictures.example/a";
    let draw = |width, pixels: Vec<[u8; 4]>| {
        let picture = Picture {
            width,
            height: 1,
            pixels: pixels.into(),
        };
        doma_mail::render_with_pictures(
            Path::new(PROGRAM),
            "<img src='https://pictures.example/a'>",
            400,
            &[(src.to_owned(), picture)].into(),
        )
    };
    assert!(draw(1, vec![]).is_err());
    assert!(draw(0, vec![]).is_err());
    assert!(draw(1025, vec![[0; 4]; 1025]).is_err());
    assert!(draw(1, vec![[1, 0, 0, 0]]).is_err());
    assert!(draw(1, vec![[0, 0, 0, 0]]).is_ok());
}
