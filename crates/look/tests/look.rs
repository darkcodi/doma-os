//! `look.toml`: what is in it, what is refused, and that a running program sees changes.

use std::fs;
use std::path::PathBuf;
use std::time::Duration;

use doma_look::{
    Color, Family, Fill, FontFile, Look, LookPlace, Paint, Part, Pattern, Sides, State, Type,
};
use rustix::event::{PollFd, PollFlags, poll};

fn assets() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets")
}

fn file() -> String {
    fs::read_to_string(assets().join("look.toml")).expect("the look is there")
}

fn color(text: &str) -> Color {
    text.parse().expect("a color")
}

/// The one problem of the look after a change.
fn problem(from: &str, to: &str) -> String {
    let text = file();
    assert!(text.contains(from), "the look no longer has: {from}");
    let error = Look::parse(&text.replacen(from, to, 1), "look.toml").expect_err("this is wrong");
    assert_eq!(error.problems.len(), 1, "{error}");
    error.to_string()
}

#[test]
fn it_says_what_the_design_says() {
    let look = Look::built_in();
    assert_eq!(look.color(Paint::Face), color("#dedbd4"));
    assert_eq!(look.color(Paint::Tab), color("#ffca1c"));
    let body = look.text(Type::Body);
    assert_eq!(
        (body.family, body.size, body.line, body.weight),
        (Family::Ui, 13.0, 16.0, 400)
    );
    assert!(look.text(Type::Clock).even_digits && !body.even_digits);
    assert_eq!(
        (look.family(Type::Body), look.family(Type::Diff)),
        ("IBM Plex Sans", "IBM Plex Mono")
    );
    assert_eq!(
        (look.size.control, look.size.tab.height, look.size.menu.item),
        (22.0, 21.0, 21.0)
    );
    assert_eq!(look.size.open.settings, [640.0, 486.0]);
}

/// Every color of the approved design is in the look, and the other way round nothing is made up.
#[test]
fn every_color_of_the_design_is_there() {
    let css = fs::read_to_string(assets().join("../../../design/style.css"))
        .expect("the design is there");
    // From here on come the insides of other people's apps.
    let css = &css[..css
        .find("/* ---------- third-party")
        .expect("the part about third-party apps")];
    let ours = file().to_lowercase();
    let mut missing: Vec<&str> = Vec::new();
    for (at, _) in css.match_indices('#') {
        let rest = &css[at + 1..];
        let digits = rest.bytes().take_while(u8::is_ascii_hexdigit).count();
        if digits == 6
            && !rest[6..].starts_with(|c: char| c.is_alphanumeric())
            && !ours.contains(&rest[..6].to_lowercase())
        {
            missing.push(&css[at..at + 7]);
        }
    }
    // Said by a line that nothing uses, and a color that the next one covers.
    missing.retain(|c| !matches!(*c, "#dcd6c8" | "#20261f"));
    assert!(missing.is_empty(), "{missing:?}");
}

/// The mock was changed after its numbers were first written down, so the two are compared.
#[test]
fn windows_open_as_large_as_in_the_design() {
    let read = |name: &str| {
        fs::read_to_string(assets().join("../../../design").join(name))
            .expect("the design is there")
    };
    let design = read("apps.js") + &read("main.js");
    // The sizes of a window are between `size:` and `title:`, sometimes several with the condition for each.
    let sizes = |window: &str| -> Vec<f32> {
        let (_, app) = design
            .split_once(&format!("APP.{window} = {{"))
            .unwrap_or_else(|| panic!("the design has no window {window}"));
        let (_, from) = app.split_once("size:").expect("a size");
        let (sizes, _) = from.split_once("title:").expect("a title");
        let digits = sizes.split(|c: char| !c.is_ascii_digit());
        digits.filter_map(|n| n.parse().ok()).collect()
    };
    let (look, open) = (Look::built_in(), &Look::built_in().size.open);
    for (window, ours) in [
        ("rename", open.rename),
        ("trash", open.trash),
        ("earlier", open.earlier),
        ("cleared", open.cleared),
        ("software", open.software),
        ("install", open.install),
        ("diff", open.diff),
        ("merge", open.get_changes),
        ("history", open.history),
        ("settings", open.settings),
        ("layout", open.layout),
        ("updates", open.updates),
        ("share", open.share),
        ("about", open.about),
        ("origin", open.origin),
        ("source", open.source),
        ("preview", open.preview),
        ("terminal", open.terminal),
        ("editor", open.editor),
        ("viewer", open.viewer),
        ("welcome", open.welcome),
    ] {
        assert_eq!(sizes(window), ours, "{window}");
    }
    let folders = [open.files, open.folder_icons, open.folder];
    assert_eq!(sizes("files"), folders.as_flattened());
    let [width, warning] = open.include_warning;
    assert_eq!(sizes("include"), [width, warning, open.include[1]]);
    assert_eq!(open.include[0], width);

    let picture = format!(
        "class=\"shot\" style=\"height:{}px",
        look.size.software.picture
    );
    assert!(design.contains(&picture), "no {picture} in the design");
}

/// `#search mark` in the design: the letters that were typed, in the name of what was found.
#[test]
fn what_fits_in_search_is_bold() {
    let look = Look::built_in();
    let bold = doma_look::TextStyle {
        weight: 700,
        ..look.text(Type::Body)
    };
    assert_eq!(look.text(Type::SearchMark), bold);
}

#[test]
fn states_change_only_what_they_name() {
    let look = Look::built_in();
    let (rest, hover, off) = (
        look.surface(Part::Button, State::Rest),
        look.surface(Part::Button, State::Hover),
        look.surface(Part::Button, State::Disabled),
    );
    assert_ne!(rest.fill, hover.fill);
    assert_eq!(
        (rest.border, &rest.inner, &rest.outer, rest.radius),
        (hover.border, &hover.inner, &hover.outer, 2.0)
    );
    assert_eq!(
        (off.inner, off.ink, off.outer),
        (Sides::NONE, look.color(Paint::InkOff), rest.outer)
    );
    // Nothing is said about a separator that is pressed.
    assert_eq!(
        look.surface(Part::Separator, State::Pressed),
        look.surface(Part::Separator, State::Rest)
    );
}

#[test]
fn surfaces_take_over_from_others() {
    let look = Look::built_in();
    let (button, default) = (
        look.surface(Part::Button, State::Rest),
        look.surface(Part::ButtonDefault, State::Rest),
    );
    assert_eq!((&default.fill, default.ink), (&button.fill, button.ink));
    assert_eq!((default.text, default.ring.len()), (Type::Strong, 2));
    // Hovering comes along too.
    assert_eq!(
        look.surface(Part::ButtonDefault, State::Hover).fill,
        look.surface(Part::Button, State::Hover).fill
    );
    // Through two steps, with one side of the border named on its own.
    let behind = look.surface(Part::TabBehindFront, State::Rest);
    assert_eq!(
        (behind.border, behind.text),
        (Sides::all(color("#55514a")), Type::Tab)
    );
    let front = look.surface(Part::TabFront, State::Rest);
    assert_eq!(
        (front.border.bottom, front.border.top),
        (Some(color("#ffd747")), Some(color("#55514a")))
    );
    assert_eq!(front.fill.at(0.0), color("#ffd849"));
    assert_eq!(front.fill.at(1.0), look.color(Paint::Tab));
}

#[test]
fn everything_can_be_read_on_its_ground() {
    let look = Look::built_in();
    let ground = |part, state| look.surface(part, state).fill.at(0.5);
    let doc = look.color(Paint::Doc);
    let pairs = [
        (look.color(Paint::Ink), look.color(Paint::Face), 7.0),
        (look.color(Paint::InkSoft), look.color(Paint::Face), 4.5),
        (look.color(Paint::InkSoft), doc, 4.5),
        (look.color(Paint::InkHint), doc, 4.0),
        (look.color(Paint::Yes), look.color(Paint::Face), 4.5),
        (look.color(Paint::Warn), look.color(Paint::Face), 4.0),
        (look.color(Paint::No), look.color(Paint::Face), 4.5),
        (look.color(Paint::SelectInk), look.color(Paint::Select), 4.5),
        (
            look.color(Paint::SelectInkSoft),
            look.color(Paint::Select),
            4.5,
        ),
        (look.color(Paint::Ink), look.color(Paint::Tab), 7.0),
        (look.color(Paint::InkIdle), look.color(Paint::TabIdle), 4.5),
        (
            look.color(Paint::TermInk),
            look.color(Paint::TermGround),
            7.0,
        ),
        (
            look.surface(Part::FramePreview, State::Rest).ink,
            ground(Part::FramePreview, State::Rest),
            4.5,
        ),
        (
            look.surface(Part::StatusBar, State::Rest).ink,
            look.color(Paint::Face),
            4.5,
        ),
        (
            look.surface(Part::Header, State::Rest).ink,
            ground(Part::Header, State::Rest),
            4.5,
        ),
    ];
    for (ink, ground, least) in pairs {
        assert!(
            ink.contrast(ground) >= least,
            "{ink} on {ground}: {}",
            ink.contrast(ground)
        );
    }
}

#[test]
fn mistakes_are_named_with_their_line() {
    assert_eq!(
        problem("fill = \"@face\"", "fill = \"@fase\""),
        format!(
            "look.toml:{}: [color] has no \"fase\"",
            line_of("fill = \"@face\"")
        )
    );
    assert!(
        problem("tab = \"#ffca1c\"", "tab = \"yellow\"").contains(&format!(
            "look.toml:{}: \"yellow\" is not a color. Write it like \"#ffca1c\"",
            line_of("tab = \"#ffca1c\"")
        ))
    );
    assert_eq!(problem("fade = \"#14181c\"", ""), "[color] lacks \"fade\"");
    let twice = problem(
        "mark = \"#1f4fa8\"",
        "mark = \"#1f4fa8\"\nmork = \"#1f4fa8\"",
    );
    assert_eq!(
        twice,
        format!(
            "look.toml:{}: nothing uses \"mork\" in [color]",
            line_of("mark = \"#1f4fa8\"") + 1
        )
    );
    assert!(problem("radius = 2", "radios = 2").contains("radios"));
    assert!(problem("control = 22", "control = \"big\"").contains("look.toml:"));
    assert_eq!(
        problem("control = 22", "control = -22"),
        "look.toml: size.control is -22. Sizes go from 0 to 10000"
    );
    assert!(problem("zoom-back = [11, 10]", "zoom-back = [11]").contains("look.toml:"));
    assert!(
        problem("like = \"button\"", "like = \"buton\"")
            .contains("is like \"buton\", which doesn't exist")
    );
    assert!(
        problem(
            "[surface.separator]\n",
            "[surface.separator]\nlike = \"separator\"\n"
        )
        .contains("is like itself in the end")
    );
    assert!(problem("text = \"key\"", "text = \"keys\"").contains("[text] has no style \"keys\""));
    assert!(problem("[\"@tab\", 0.6]", "[\"@tab\", 1.6]").contains("go up from 0 to 1"));
    assert!(
        problem("{ diagonal = 6, ", "{ diagonal = 6, checks = 2, ").contains("only one pattern")
    );
    assert!(
        problem("\"IBMPlexSans-Bold.ttf\"", "\"../../etc/passwd\"")
            .contains("isn't the name of a file")
    );
    assert!(problem("\n[color]\n", "\n[color\n").starts_with("look.toml:"));
}

fn line_of(text: &str) -> usize {
    let file = file();
    file[..file.find(text).expect("it is there")]
        .matches('\n')
        .count()
        + 1
}

#[test]
fn patterns_repeat_without_a_seam() {
    let black = Color::new(0, 0, 0, 255);
    let tile = Pattern::Diagonal {
        step: 8.0,
        color: black,
    }
    .tile(1.0)
    .expect("a tile");
    assert_eq!((tile.width, tile.height), (8, 8));
    for y in 0..8 {
        for x in 0..8 {
            // The line of the design: from the lower left to the upper right corner.
            assert_eq!(tile.pixel(x, y)[3] == 255, x + y == 7, "{x} {y}");
        }
    }
    let large = Pattern::Diagonal {
        step: 8.0,
        color: black,
    }
    .tile(1.5)
    .expect("a tile");
    assert_eq!(
        (
            large.width,
            large.pixels.iter().filter(|p| p[3] == 255).count()
        ),
        (12, 24)
    );
    let checks = Pattern::Checks {
        size: 1.0,
        color: black,
    }
    .tile(1.0)
    .expect("a tile");
    assert_eq!(
        checks.pixels.iter().map(|p| p[3]).collect::<Vec<_>>(),
        [0, 255, 255, 0]
    );
    let grid = Pattern::Grid {
        step: 16.0,
        color: black,
    }
    .tile(1.0)
    .expect("a tile");
    assert_eq!(
        (
            grid.pixel(14, 14)[3],
            grid.pixel(15, 0)[3],
            grid.pixel(0, 15)[3]
        ),
        (0, 255, 255)
    );
    let stripes = Pattern::Stripes {
        width: 8.0,
        color: black,
    }
    .tile(1.0)
    .expect("a tile");
    let half: f32 = stripes
        .pixels
        .iter()
        .map(|p| p[3] as f32 / 255.0)
        .sum::<f32>()
        / stripes.pixels.len() as f32;
    assert!((half - 0.5).abs() < 0.02, "{half}");
    assert!(Pattern::None.tile(2.0).is_none());
}

#[test]
fn colors_between_two_places_are_mixed() {
    let fill = Fill::Down(vec![
        (Color::new(0, 0, 0, 255), 0.0),
        (Color::new(200, 100, 0, 255), 0.5),
    ]);
    assert_eq!(fill.at(0.25), Color::new(100, 50, 0, 255));
    assert_eq!(
        (fill.at(0.5), fill.at(1.0)),
        (Color::new(200, 100, 0, 255), Color::new(200, 100, 0, 255))
    );
    assert_eq!(Fill::None.at(0.5), Color::TRANSPARENT);
}

#[test]
fn a_broken_file_leaves_the_look_that_is_compiled_in() {
    let folder = tempfile::tempdir().expect("a folder");
    let place = LookPlace::folder(folder.path());
    let (look, problem) = place.load();
    assert_eq!(&*look, Look::built_in());
    assert!(
        problem
            .expect("there is no file")
            .to_string()
            .contains("look.toml can't be read")
    );

    fs::write(
        folder.path().join("look.toml"),
        file().replace("#ffca1c", "#00ff00"),
    )
    .expect("written");
    let (look, problem) = place.load();
    assert_eq!((look.color(Paint::Tab), problem), (color("#00ff00"), None));

    fs::write(folder.path().join("look.toml"), "[color]\nface = 3").expect("written");
    let (look, problem) = place.load();
    assert_eq!(look.color(Paint::Tab), color("#ffca1c"));
    assert!(
        problem
            .expect("a number is no color")
            .to_string()
            .contains("look.toml:2: ")
    );
}

#[test]
fn fonts_come_from_the_folder_or_from_the_program() {
    let look = Look::built_in();
    let all = LookPlace::built_in().fonts(look);
    let named = look.font.files.len()
        + look
            .font
            .fallback
            .values()
            .map(|f| f.files.len())
            .sum::<usize>();
    assert_eq!(all.len(), named, "a font is named and missing");
    assert!(
        all.iter()
            .all(|f| matches!(f, FontFile::Bytes(bytes) if bytes.starts_with(&[0, 1, 0, 0])))
    );
    let from_folder = LookPlace::folder(assets()).fonts(look);
    assert!(
        from_folder
            .iter()
            .all(|f| matches!(f, FontFile::Path(path) if path.is_file()))
    );
    assert_eq!(from_folder.len(), named);
    assert!(
        assets().join("fonts/OFL.txt").is_file(),
        "the license has to come along"
    );
}

/// A name in the look that no font file has would silently change every picture.
#[test]
fn the_fonts_have_the_names_and_characters_the_look_counts_on() {
    use skrifa::{MetadataProvider, raw::FileRef, raw::FontRef, string::StringId};
    let look = Look::built_in();
    let mut found: Vec<(String, u16)> = Vec::new();
    for file in LookPlace::built_in().fonts(look) {
        let FontFile::Bytes(bytes) = file else {
            panic!("nothing else is compiled in")
        };
        let FileRef::Font(font) = FileRef::new(bytes).expect("a font") else {
            panic!("one font per file")
        };
        let name = |id| {
            font.localized_strings(id)
                .english_or_first()
                .map(|s| s.to_string())
        };
        let family = name(StringId::TYPOGRAPHIC_FAMILY_NAME)
            .or_else(|| name(StringId::FAMILY_NAME))
            .expect("a family");
        let weight = font.attributes().weight.value() as u16;
        if family == look.font.ui {
            has(&font, "Łódź Straße Ελλάδα Београд “…” → × ÷ ² 0123456789");
        }
        found.push((family, weight));
    }
    fn has(font: &FontRef<'_>, text: &str) {
        let missing: String = text
            .chars()
            .filter(|c| !c.is_whitespace() && font.charmap().map(*c).is_none())
            .collect();
        assert_eq!(missing, "");
    }
    for style in Type::ALL {
        let wanted = (look.family(*style).to_owned(), look.text(*style).weight);
        assert!(
            found.contains(&wanted),
            "no font for {}: {wanted:?}",
            style.name()
        );
    }
    for fallback in look.font.fallback.values().filter(|f| !f.files.is_empty()) {
        assert!(
            found.iter().any(|(family, _)| *family == fallback.family),
            "no font for {}",
            fallback.family
        );
    }
}

#[test]
fn a_program_hears_of_changes_and_of_nothing_else() {
    let folder = tempfile::tempdir().expect("a folder");
    fs::create_dir_all(folder.path().join("icons/32")).expect("a folder");
    fs::write(folder.path().join("look.toml"), file()).expect("written");
    let watch = doma_look::Watch::new(folder.path()).expect("a watch");
    let waits = |what: &str, expected: bool| {
        let time = if expected {
            Duration::from_secs(10)
        } else {
            Duration::ZERO
        };
        let mut on = [PollFd::new(&watch, PollFlags::IN)];
        let ready =
            poll(&mut on, Some(&time.try_into().expect("a short time"))).expect("poll works");
        assert_eq!(ready == 1 && watch.changed(), expected, "{what}");
    };
    waits("at first", false);
    fs::write(folder.path().join("look.toml"), file()).expect("written");
    waits("a new look", true);
    waits("told once", false);
    // The way most editors save.
    fs::write(folder.path().join("look.toml~"), file()).expect("written");
    waits("a file next to it", false);
    fs::rename(
        folder.path().join("look.toml~"),
        folder.path().join("look.toml"),
    )
    .expect("moved");
    waits("moved into place", true);
    fs::write(folder.path().join("icons/32/home.svg"), "<svg/>").expect("written");
    waits("a new drawing", true);
}

/// Where the browser that shows the design puts text in its line.
#[test]
fn text_stands_where_the_design_has_it() {
    let look = Look::built_in();
    // Both families of the design reach this far above and below the baseline, in parts of their size.
    let (up, down) = (1.025, 0.275);
    let design = [
        (Type::Body, 12.0),
        (Type::Small, 12.0),
        (Type::SmallStrong, 11.0),
        (Type::Header, 13.0),
        (Type::Key, 11.0),
        (Type::Badge, 11.0),
        (Type::DeskbarMenu, 13.0),
        (Type::Title, 16.0),
        (Type::Welcome, 17.0),
        (Type::About, 19.0),
        (Type::ScreenNumber, 16.0),
        (Type::ScreenName, 12.0),
        (Type::CoverClock, 53.0),
        (Type::CoverDate, 15.0),
        (Type::Editor, 14.0),
        (Type::Mono, 12.0),
        (Type::Diff, 13.0),
        (Type::Sum, 13.0),
    ];
    for (style, baseline) in design {
        assert_eq!(
            look.text(style).baseline(up, down, 1.0),
            baseline,
            "{}",
            style.name()
        );
    }
    let body = look.text(Type::Body);
    assert_eq!(
        (body.baseline(up, down, 1.5), body.baseline(up, down, 2.0)),
        (18.0, 24.0)
    );
}
