//! `look.toml`: what is in it, what is refused, and that a running program sees changes.

use std::fs;
use std::path::PathBuf;
use std::time::Duration;

use doma_look::{
    Color, Family, Fill, FontFile, Look, LookPlace, Paint, Part, Pattern, Sides, State, TextStyle,
    Type,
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
    assert_eq!(look.color(Paint::Face), color("#d4d0c8"));
    assert_eq!(look.color(Paint::Select), color("#0a246a"));
    let body = look.text(Type::Body);
    assert_eq!(
        (body.family, body.size, body.line, body.weight),
        (Family::Ui, 12.0, 16.0, 400)
    );
    assert!(look.text(Type::Clock).even_digits && !body.even_digits);
    assert_eq!(
        (look.family(Type::Body), look.family(Type::Diff)),
        ("Tahoma", "IBM Plex Mono")
    );
    let size = &look.size;
    assert_eq!(
        (
            size.control,
            size.window.title,
            size.menu.item,
            size.taskbar.height
        ),
        (23.0, 18.0, 19.0, 30.0)
    );
}

/// Every color of the approved design is in the look, down to the insides of other people's apps.
#[test]
fn every_color_of_the_design_is_there() {
    let css = fs::read_to_string(assets().join("../../../design/style.css"))
        .expect("the design is there");
    let css = &css[..css
        .find("/* ---- The browser")
        .expect("the part about the browser")];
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
    // For icons that nobody has drawn yet.
    missing.retain(|c| *c != "#E00000");
    assert!(missing.is_empty(), "{missing:?}");
}

/// The design counts the frame and the title bar with the window: 8 across and 27 down.
#[test]
fn windows_open_as_large_as_in_the_design() {
    let design = fs::read_to_string(assets().join("../../../design/windows.js"))
        .expect("the design is there");
    let open = &Look::built_in().size.open;
    for (window, ours) in [
        ("explorer", open.explorer),
        ("props", open.properties),
        ("changes", open.changes),
        ("settings", open.settings),
        ("about", open.about),
        ("history", open.history),
        ("software", open.software),
        ("terminal", open.terminal),
    ] {
        let (_, from) = design
            .split_once(&format!("WIN.{window} = {{"))
            .unwrap_or_else(|| panic!("the design has no window {window}"));
        let (_, from) = from.split_once("size: [").expect("a size");
        let (size, _) = from.split_once(']').expect("its end");
        let size: Vec<f32> = size
            .split(',')
            .filter_map(|n| n.trim().parse().ok())
            .collect();
        assert_eq!(size, [ours[0] + 8.0, ours[1] + 27.0], "{window}");
    }
}

#[test]
fn states_change_only_what_they_name() {
    let look = Look::built_in();
    let button = |state| look.surface(Part::Button, state);
    let (rest, pressed) = (button(State::Rest), button(State::Pressed));
    assert_eq!(pressed.border, Sides::all(look.color(Paint::Shadow)));
    assert_eq!((pressed.inner, &pressed.fill), (Sides::NONE, &rest.fill));
    assert_eq!(button(State::Disabled).ink, look.color(Paint::InkOff));
    assert_eq!(button(State::Disabled).border, rest.border);
    // Nothing is said about a separator that is pressed.
    assert_eq!(
        look.surface(Part::Separator, State::Pressed),
        look.surface(Part::Separator, State::Rest)
    );
}

#[test]
fn a_selection_becomes_grey_when_the_window_loses_the_keyboard() {
    let look = Look::built_in();
    let name = |state| look.surface(Part::ItemName, state);
    assert_eq!(
        name(State::Selected).fill,
        Fill::Solid(look.color(Paint::Select))
    );
    assert_eq!(
        name(State::Idle).fill,
        Fill::Solid(look.color(Paint::SelectIdle))
    );
    // Whatever says nothing about it stays as it is when selected.
    assert_eq!(
        look.surface(Part::Tool, State::Idle),
        look.surface(Part::Tool, State::Selected)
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
    // A black line, and the button within.
    assert_eq!(default.border, Sides::all(look.color(Paint::Ink)));
    assert_eq!(default.inner, button.border);
    assert_eq!(default.core, button.inner);
    assert_eq!(button.lines(), [1.0, 2.0, 2.0, 1.0]);
    assert_eq!(default.lines(), [2.0, 3.0, 3.0, 2.0]);
    // Through two steps.
    let label = look.surface(Part::DeskLabel, State::Selected);
    assert_eq!(
        (&label.fill, label.text),
        (&Fill::Solid(look.color(Paint::Select)), Type::Label)
    );
}

#[test]
fn everything_can_be_read_on_its_ground() {
    let look = Look::built_in();
    let color = |paint| look.color(paint);
    let (face, doc) = (color(Paint::Face), color(Paint::Doc));
    let pairs = [
        (color(Paint::Ink), face, 7.0),
        (color(Paint::InkSoft), face, 4.5),
        (color(Paint::InkHint), doc, 4.5),
        (color(Paint::Link), doc, 4.5),
        (color(Paint::Encrypted), doc, 4.5),
        (color(Paint::Yes), face, 4.5),
        (color(Paint::Warn), face, 4.5),
        (color(Paint::No), face, 4.5),
        (color(Paint::SelectInk), color(Paint::Select), 7.0),
        (color(Paint::SelectInkSoft), color(Paint::Select), 4.5),
        (color(Paint::Ink), color(Paint::SelectIdle), 7.0),
        (color(Paint::Ink), color(Paint::Tip), 7.0),
        (color(Paint::InkDesk), color(Paint::Desk), 4.5),
        (color(Paint::TermInk), color(Paint::TermGround), 7.0),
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
        problem("select = \"#0a246a\"", "select = \"navy\"").contains(&format!(
            "look.toml:{}: \"navy\" is not a color. Write it like \"#0a246a\"",
            line_of("select = \"#0a246a\"")
        ))
    );
    assert_eq!(problem("fade = \"#000000\"", ""), "[color] lacks \"fade\"");
    let twice = problem(
        "mark = \"#000000\"",
        "mark = \"#000000\"\nmork = \"#000000\"",
    );
    assert_eq!(
        twice,
        format!(
            "look.toml:{}: nothing uses \"mork\" in [color]",
            line_of("mark = \"#000000\"") + 1
        )
    );
    assert!(problem("core = {}", "cores = {}").contains("cores"));
    assert!(problem("control = 23", "control = \"big\"").contains("look.toml:"));
    assert_eq!(
        problem("control = 23", "control = -23"),
        "look.toml: size.control is -23. Sizes go from 0 to 10000"
    );
    assert!(problem("button = [16, 14]", "button = [16]").contains("look.toml:"));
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
    assert!(
        problem("text = \"stripe\"", "text = \"strips\"")
            .contains("[text] has no style \"strips\"")
    );
    assert!(problem("[\"@title-to\", 1.0]", "[\"@title-to\", 1.6]").contains("go up from 0 to 1"));
    assert!(problem("{ checks = 1, ", "{ diagonal = 6, checks = 1, ").contains("only one pattern"));
    assert!(
        problem("\"tahomabd.ttf\"", "\"../../etc/passwd\"").contains("isn't the name of a file")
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
        file().replace("#0a246a", "#00ff00"),
    )
    .expect("written");
    let (look, problem) = place.load();
    assert_eq!(
        (look.color(Paint::Select), problem),
        (color("#00ff00"), None)
    );

    fs::write(folder.path().join("look.toml"), "[color]\nface = 3").expect("written");
    let (look, problem) = place.load();
    assert_eq!(look.color(Paint::Select), color("#0a246a"));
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
            has(&font, "Łódź Straße Београд “…” × ÷ ² 0123456789");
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

/// Where the browser that shows the design puts text in its line, measured in its pictures.
#[test]
fn text_stands_where_the_design_has_it() {
    // How far the font of the interface reaches above and below the baseline, in parts of its size.
    let (up, down) = (2049.0 / 2048.0, 423.0 / 2048.0);
    let design = [
        (11.0, 15.0, 12.0),
        (12.0, 14.0, 12.0),
        (12.0, 15.0, 12.0),
        (12.0, 16.0, 13.0),
        (12.0, 18.0, 14.0),
        (12.0, 20.0, 15.0),
        (15.0, 18.0, 15.0),
        (18.0, 22.0, 19.0),
        (18.0, 24.0, 20.0),
        (28.0, 30.0, 27.0),
        (34.0, 38.0, 33.0),
    ];
    for (size, line, baseline) in design {
        let style = TextStyle {
            size,
            line,
            ..Look::built_in().text(Type::Body)
        };
        for scale in [1.0, 1.5, 2.0] {
            let wanted = f32::round(baseline * scale);
            assert_eq!(style.baseline(up, down, scale), wanted, "{size}/{line}");
        }
    }
}
