//! Firefox looks like Doma from its first window on, in a home folder where it has never been (`nix/firefox`,
//! `services/firefox-look`). Nothing here knows where Firefox has its parts, only their colors and edges. So this passes with
//! any version of it that still has the names from the style sheets, and otherwise says which part looks like Mozilla's again.

use doma_machines::*;
use std::thread::sleep;

/// A page without a script, in a color that nothing else has.
const PAGE: &str = "/run/boats.html";
const GREEN: [u8; 3] = [0xc0, 0xf0, 0xd0];
/// The same for a bar in the style sheet of the person.
const PINK: [u8; 3] = [0xf0, 0xc0, 0xd8];

const PROFILES: &str = "/home/amber/.config/mozilla/firefox";
const SERVICE: &str = "systemctl --user show -P ActiveState doma-firefox-look";

/// How long a part has to get its look once the page is there.
const A_WHILE: Duration = Duration::from_secs(20);

/// A color from `look.toml`.
fn doma(name: &str) -> [u8; 3] {
    color(&fact(name))
}

fn color(text: &str) -> [u8; 3] {
    let digits = |at: usize| u8::from_str_radix(&text[at..at + 2], 16).expect("two digits");
    [digits(1), digits(3), digits(5)]
}

/// The places and colors of an icon's pixels. Its file has a row of boxes for each color.
fn icon(name: &str) -> BTreeMap<(usize, usize), [u8; 3]> {
    let paths = Regex::new(r#"<path fill="(#\w{6})" d="([^"]+)""#).expect("it is right");
    let boxes = Regex::new(r"M(\d+) (\d+)h(\d+)v(\d+)").expect("it is right");
    let mut pixels = BTreeMap::new();
    for path in paths.captures_iter(&fact(&format!("icon-{name}"))) {
        for part in boxes.captures_iter(&path[2]) {
            let [x, y, width, height] = [1, 2, 3, 4].map(|at| part[at].parse().expect("a number"));
            for (x, y) in
                (x..x + width).flat_map(|x: usize| (y..y + height).map(move |y: usize| (x, y)))
            {
                pixels.insert((x, y), color(&path[1]));
            }
        }
    }
    assert!(pixels.len() > 20, "nobody can read the icon {name}");
    pixels
}

// --- What is in a picture

fn share(picture: &Picture, color: [u8; 3]) -> f64 {
    let there = picture.pixels().filter(|one| *one == color).count();
    there as f64 / (picture.width * picture.height).max(1) as f64
}

/// How many pixels in this row have the color.
fn in_row(picture: &Picture, y: usize, color: [u8; 3]) -> usize {
    let row = 0..picture.width;
    row.filter(|x| picture.at(*x, y) == color).count()
}

/// The row where a sunk field begins that takes up a third of the width: one line of `shadow`, one of `dark`, and white.
fn sunk_field(picture: &Picture) -> Option<usize> {
    let [shadow, dark, doc] = ["shadow", "dark", "doc"].map(doma);
    (2..picture.height).find(|y| {
        let is_edge =
            |x: &usize| [y - 2, y - 1, *y].map(|y| picture.at(*x, y)) == [shadow, dark, doc];
        (0..picture.width).filter(is_edge).count() > picture.width / 3
    })
}

/// Whether something grey is raised and at least this high: `shadow` and `dark` are to the right of it.
fn has_raised_edge(picture: &Picture, height: usize) -> bool {
    let edge = ["face", "shadow", "dark"].map(doma);
    (2..picture.width).any(|x| {
        let is_edge = |y: &usize| [x - 2, x - 1, x].map(|x| picture.at(x, *y)) == edge;
        (0..picture.height).filter(is_edge).count() >= height
    })
}

/// Whether this icon of Doma is anywhere, pixel by pixel.
fn has_icon(picture: &Picture, name: &str) -> bool {
    let icon = icon(name);
    let (width, height) = (
        picture.width.saturating_sub(16),
        picture.height.saturating_sub(16),
    );
    let mut places = (0..=height).flat_map(|top| (0..=width).map(move |left| (left, top)));
    places.any(|(left, top)| {
        icon.iter()
            .all(|((x, y), color)| picture.at(left + x, top + y) == *color)
    })
}

/// Whether a line is selected: a bar that is as high as one.
fn has_selection(picture: &Picture) -> bool {
    let is_selected = |y: &usize| in_row(picture, *y, doma("select")) > 80;
    (0..picture.height).filter(is_selected).count() >= 12
}

/// Nobody takes these bars for those of a normal window: they are mostly in other colors than Doma's grey, as Firefox draws them,
/// or a large part is purple.
fn is_private(bars: &Picture, normal: &Picture) -> bool {
    let face = |picture: &Picture| share(picture, doma("face"));
    let is_drawn = share(bars, doma("doc")) < 0.5;
    is_drawn && face(bars) < face(normal) / 2.0 || purple(bars) > purple(normal) + 0.1
}

/// How much is of any purple, light or dark: more blue than red, and more red than green.
fn purple(picture: &Picture) -> f64 {
    let is_purple = |[red, green, blue]: &[u8; 3]| {
        *blue > red.saturating_add(30) && *red > green.saturating_add(8)
    };
    picture.pixels().filter(is_purple).count() as f64 / (picture.width * picture.height) as f64
}

// --- Firefox

fn all_windows() -> Vec<Value> {
    let mut all = windows();
    all.retain(|window| text(&window["app"]).contains("firefox"));
    all
}

/// The one in front.
fn window() -> Option<Value> {
    let mut all = all_windows().into_iter();
    all.find(|window| window["active"] == true)
}

/// What is inside of its window right now.
fn inside() -> Picture {
    let window = window().expect("there is no window of Firefox");
    let side = |name: &str| window["bounds"][name].as_f64().unwrap_or_default() as usize;
    let picture = machine().pixels();
    let (x, y) = (side("x"), side("y"));
    let (width, height) = (side("width"), side("height"));
    picture.part(
        x,
        y,
        width.min(picture.width - x),
        height.min(picture.height - y),
    )
}

/// Opens the page, and returns how high the bars above it are.
fn open() -> usize {
    let session = "os.doma.Session /os/doma/Session os.doma.Session1";
    in_session(format!(
        "busctl --user call {session} Open sass firefox 1 file://{PAGE} ''"
    ));
    let mut bars = None;
    wait_until(PATIENCE, "Firefox doesn't show the page", || {
        if window().is_some() {
            let inside = inside();
            let is_page = |y: &usize| in_row(&inside, *y, GREEN) > inside.width * 9 / 10;
            bars = (0..inside.height).find(is_page);
        }
        bars.is_some()
    });
    bars.expect("it was there")
}

/// Until its last program has ended. Before that, another one would only say that Firefox is still open.
fn quit() {
    let app = text(&window().expect("it was there")["app"]).to_owned();
    close(&app, whole_window());
    machine().wait_until_fails_within("pgrep -u amber -f lib/firefox", PATIENCE);
}

// --- What has to look like Doma

type Part = (&'static str, fn(&Picture) -> bool);

/// Of the bars above the page. The address field parts them.
const BARS: &[Part] = &[
    ("the ground of the menu bar and the tabs", |bars| {
        let end = sunk_field(bars).unwrap_or(bars.height / 2);
        share(&bars.part(0, 0, bars.width, end), doma("face")) > 0.75
    }),
    ("the front tab", |bars| {
        let end = sunk_field(bars).unwrap_or(bars.height);
        has_raised_edge(&bars.part(0, 0, bars.width, end), 12)
    }),
    ("the ground of the bar with the address", |bars| {
        let begin = sunk_field(bars).unwrap_or(bars.height / 2);
        let bar = bars.part(0, begin, bars.width, bars.height - begin);
        share(&bar, doma("face")) > 0.6 * (1.0 - share(&bar, doma("doc")))
    }),
    ("the edge of the address field", |bars| {
        sunk_field(bars).is_some()
    }),
    ("the icon for Reload", |bars| has_icon(bars, "refresh")),
    ("the icon for a new tab", |bars| has_icon(bars, "new-tab")),
    ("the icon for Firefox's menu", |bars| has_icon(bars, "menu")),
];

/// Of the whole window with an open menu, and then with one of its lines marked.
const MENU: &[Part] = &[("the ground and the edge of a menu", |inside| {
    has_raised_edge(inside, 100)
})];
const MARKED: &[Part] = &[("the marked line in a menu", has_selection)];

/// Of what is below the bars.
const SETTINGS: &[Part] = &[
    ("the ground of its settings", |page| {
        share(page, doma("face")) > 0.6
    }),
    ("the chosen page in its settings", has_selection),
];

fn others(parts: &[Part], picture: &Picture) -> Vec<&'static str> {
    let others = parts
        .iter()
        .filter(|(_, is_like_doma)| !is_like_doma(picture));
    others.map(|(name, _)| *name).collect()
}

/// Waits until all of them do. Returns the names of those that never did.
fn like_mozilla(parts: &[Part], look: impl Fn() -> Picture) -> Vec<&'static str> {
    let begin = Instant::now();
    loop {
        let others = others(parts, &look());
        if others.is_empty() || begin.elapsed() > A_WHILE {
            return others;
        }
        sleep(Duration::from_millis(200));
    }
}

fn bars(height: usize) -> Picture {
    let inside = inside();
    inside.part(0, 0, inside.width, height)
}

/// Looks at everything before it complains, so that one run names all parts.
fn looks_like_doma(photos: &str) {
    let height = open();
    let mut others = like_mozilla(BARS, || bars(height));
    photo(&format!("{photos}-window"));

    // The menu bar is there, too, or nothing would open.
    press("alt-f");
    others.extend(like_mozilla(MENU, inside));
    press("down");
    others.extend(like_mozilla(MARKED, inside));
    photo(&format!("{photos}-menu"));
    press("esc");
    press("esc");
    wait_until(SOON, "the menu is still open", || {
        !has_raised_edge(&inside(), 100)
    });

    let before = bars(height);
    press("ctrl-l");
    // The address is marked. What comes earlier than that gets lost.
    wait_until(SOON, "nobody can type an address", || {
        bars(height) != before
    });
    machine().send_chars("about:preferences\n");
    wait_until(PATIENCE, "Firefox doesn't show its settings", || {
        let inside = inside();
        in_row(&inside, inside.height - 1, GREEN) == 0
    });
    // There is something to go back to now.
    others.extend(like_mozilla(
        &[("the icon for Back", |bars| has_icon(bars, "back"))],
        || bars(height),
    ));
    others.extend(like_mozilla(SETTINGS, || {
        let inside = inside();
        inside.part(0, height, inside.width, inside.height - height)
    }));
    photo(&format!("{photos}-settings"));
    let version = machine().succeed("firefox --version");
    assert!(
        others.is_empty(),
        "in {}, this looks like Mozilla's Firefox again, so nix/firefox needs a change: {}",
        version.trim(),
        others.join(", ")
    );
}

pub fn test() {
    machine().start();
    started();
    let page = "<!doctype html><title>Boats</title><body bgcolor='#c0f0d0'>Three boats</body>";
    machine().write_file(PAGE, page.as_bytes());
    start_fresh();

    subtest("The first window that Firefox ever opens looks like Doma");
    looks_like_doma("01-first");
    let own = machine().succeed(format!("ls -d {PROFILES}/*/chrome"));
    let own = own.trim();
    assert_eq!(own.lines().count(), 1, "{own}");
    let links = amber(format!(
        "readlink {own}/userChrome.css {own}/userContent.css"
    ));
    assert_eq!(
        links,
        "/etc/firefox/doma/userChrome.css\n/etc/firefox/doma/userContent.css\n"
    );

    subtest("So does the next one");
    quit();
    looks_like_doma("02-again");

    subtest("A private window looks like no other");
    let height = open();
    let normal = bars(height);
    press("ctrl-shift-p");
    wait_until(SOON, "there is no private window", || {
        all_windows().len() == 2 && window().is_some()
    });
    wait_until(A_WHILE, "a private window looks like a normal one", || {
        is_private(&bars(height), &normal)
    });
    photo("03-private");
    press("ctrl-shift-w");
    wait_until(SOON, "the private window is still open", || {
        all_windows().len() == 1 && window().is_some()
    });
    quit();

    subtest("A style sheet of the person stays, and Firefox has its colors");
    let sheet = "#nav-bar { background: #f0c0d8 !important }";
    amber(format!(
        "rm {own}/userChrome.css; echo {} > {own}/userChrome.css",
        quote(sheet)
    ));
    in_session("systemctl --user start doma-firefox-look");
    let height = open();
    wait_until(
        A_WHILE,
        "Firefox doesn't have the color of the person",
        || share(&bars(height), PINK) > 0.05,
    );
    // Without Doma's, only the grey is left, which comes from the preferences. So everything above does notice.
    let others = others(BARS, &bars(height));
    assert_eq!(
        others,
        BARS[1..].iter().map(|(name, _)| *name).collect::<Vec<_>>()
    );
    photo("04-own");
    quit();
    assert_eq!(amber(format!("cat {own}/userChrome.css")).trim(), sheet);

    subtest("systemd notices the last of many profiles, and nothing runs after that");
    // Each one comes when the program has just ended. systemd starts nothing more than five times in ten seconds by itself.
    amber(format!(
        "for n in $(seq 101 109); do mkdir {PROFILES}/later$n.x; sleep 1.2; done"
    ));
    for profile in ["later109.x", "later110.x"] {
        amber(format!("mkdir -p {PROFILES}/{profile}"));
        machine().wait_until_succeeds_within(
            format!("test -L {PROFILES}/{profile}/chrome/userChrome.css"),
            SOON,
        );
    }
    wait_until(SOON, "the program never ends", || {
        in_session(SERVICE).trim() == "inactive"
    });
    let state = in_session("systemctl --user show -P SubState doma-firefox-look.path");
    assert_eq!(state.trim(), "waiting");
}
