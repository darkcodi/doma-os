//! The property sheets: General with the attributes, and Earlier versions.

use crate::model::{Earlier, Explorer, Of, Properties, Tick};
use crate::rules::{Lasting, Repo};
use crate::words::{self, Now};
use doma_toolkit::*;

/// The ID of the sheet. Its buttons are `properties.ok` and so on.
pub const SHEET: &str = "properties";
pub const VERSIONS: &str = "properties.versions";

/// Where the values stand beside their names.
const NAMES: f32 = 76.0;

/// As large as in the design, and higher where a file has more to say.
pub fn size(properties: &Properties) -> [f32; 2] {
    let [width, height] = Look::built_in().size.open.properties;
    match &properties.of {
        Of::Files if properties.has_rights() => [width, height + 48.0],
        Of::Files => [width, height],
        Of::Drive(_) => [width, 330.0],
        Of::Trash => [width, 200.0],
    }
}

pub fn sheet(files: &Explorer, properties: &Properties, cx: &ViewCx) -> View {
    let page = match (&properties.of, properties.tab, properties.one()) {
        (Of::Files, 1, Some(_)) => earlier(files, properties, cx),
        (Of::Files, ..) => general(files, properties, cx),
        (Of::Drive(id), ..) => drive(files, properties, id),
        (Of::Trash, ..) => trash(files),
    };
    let tabs = if properties.has_earlier() {
        vec!["General", "Earlier versions"]
    } else {
        vec!["General"]
    };
    let buttons = sheet_buttons(SHEET, files.has_wishes(properties));
    let fine = files.problem_of(properties).is_empty();
    let buttons = buttons.map(|button| match button.id.ends_with(".cancel") {
        true => button,
        false if fine => button,
        false => button.disabled(true),
    });
    doma_toolkit::sheet(SHEET, properties.tab, tabs, page, buttons)
}

/// The icon of what the sheet is about.
fn picture(files: &Explorer, properties: &Properties) -> View {
    let (name, temporary) = match properties.all.as_slice() {
        [one] => {
            let (lasting, repo) = files.state(&one.path);
            let name = match repo {
                _ if one.folder => files.home().icon(&one.path),
                Repo::Encrypted => crate::kinds::Kind::Key.icon(),
                _ => one.kind.icon(),
            };
            (name, lasting.is_temporary())
        }
        all if all.iter().all(|one| one.folder) => ("folder", false),
        _ => ("documents", false),
    };
    icon_as(Icon {
        name: name.into(),
        size: 32.0,
        temporary,
        dims: false,
    })
    .rigid()
}

/// Names and values. An empty value is left out. The ID of each is `properties.` and what it is called here.
fn lines<'a>(all: impl IntoIterator<Item = (&'a str, &'a str, String)>) -> View {
    let lines = all.into_iter().filter(|(_, _, value)| !value.is_empty());
    let lines = lines.map(|(id, name, value)| {
        row([
            text(name).width(NAMES).rigid(),
            label(format!("properties.{id}"), value).cut_middle().grow(),
        ])
        .height(16.0)
    });
    column(lines).gap(2.0).margins(9.0, 0.0, 8.0, 0.0).rigid()
}

/// `401 MB (420,478,976 bytes)`
fn whole_size(bytes: u64) -> String {
    format!(
        "{} ({})",
        words::size(bytes),
        words::counted(bytes, "byte", "bytes")
    )
}

fn general(files: &Explorer, properties: &Properties, cx: &ViewCx) -> View {
    let now = Now(cx.now().clone());
    let problem = files.problem_of(properties);
    let one = properties.one();
    let folders = properties.all.iter().filter(|one| one.folder).count() as u64;
    let alone = properties.all.len() as u64 - folders;
    let name = match one {
        Some(one) if files.has_name_field(properties) => {
            text_field("properties.name", properties.name.as_str())
                .name("Name")
                .select(0..crate::kinds::stem(&crate::home::name_of(&one.path)).0.len())
                .invalid(!problem.is_empty())
                .grow()
        }
        Some(one) => label("properties.name", files.home().title(&one.path)).grow(),
        None => {
            let mut what = Vec::new();
            if alone > 0 {
                what.push(words::counted(alone, "file", "files"));
            }
            if folders > 0 {
                what.push(words::counted(folders, "folder", "folders"));
            }
            label("properties.name", what.join(", ")).grow()
        }
    };
    let kinds: Vec<&str> = properties.all.iter().map(|one| one.kind.words()).collect();
    let kind = match kinds.as_slice() {
        [first, rest @ ..] if rest.iter().all(|kind| kind == first) => first.to_string(),
        _ => "Several types".into(),
    };
    let place = properties
        .all
        .first()
        .and_then(|one| one.path.parent())
        .map(|folder| crate::home::shown(folder.as_os_str()));
    let facts = properties.facts.as_ref();
    let more = if facts.is_none_or(|facts| facts.more) {
        " so far"
    } else {
        ""
    };
    let sum = facts.map(|facts| facts.sum).unwrap_or_default();
    // The folder itself isn't in it.
    let inside = sum.folders.saturating_sub(folders);
    let contains = match folders {
        0 => String::new(),
        _ => format!(
            "{}, {}{more}",
            words::counted(sum.files, "file", "files"),
            words::counted(inside, "folder", "folders")
        ),
    };
    let link = one.and_then(|one| one.link.as_ref());
    let changed = one.map_or(0, |one| one.changed);
    let changed = jiff::Timestamp::from_second(changed)
        .ok()
        .filter(|_| changed != 0);
    let mut parts = vec![
        row([picture(files, properties), name])
            .gap(14.0)
            .margins(0.0, 0.0, 11.0, 0.0)
            .rigid(),
        separator().rigid(),
        lines([
            ("kind", "Type:", kind),
            ("where", "Location:", place.unwrap_or_default()),
            (
                "link",
                "Leads to:",
                link.map(|to| to.display().to_string()).unwrap_or_default(),
            ),
            (
                "size",
                "Size:",
                match facts {
                    Some(_) => format!("{}{more}", whole_size(sum.bytes)),
                    None => "…".into(),
                },
            ),
            ("contains", "Contains:", contains),
            (
                "opens-with",
                "Opens with:",
                facts
                    .filter(|_| one.is_some())
                    .and_then(|facts| facts.opens_with.clone())
                    .unwrap_or_default(),
            ),
        ]),
        separator().rigid(),
    ];
    if let Some(changed) = changed {
        parts.push(lines([("changed", "Changed:", now.whole(changed))]));
        parts.push(separator().rigid());
    }
    if problem.is_empty() {
        if let Some(ticks) = files.ticks(properties) {
            parts.push(beside(
                "Attributes:",
                [
                    attribute("keep", "Keep after restart", &ticks.keep),
                    attribute("include", "Include in repository", &ticks.include),
                    attribute("encrypt", "Encrypt contents", &ticks.encrypted),
                ],
            ));
        }
    } else {
        parts.push(
            row([
                icon("warning", 16.0),
                paragraph(problem).id("properties.problem").grow(),
            ])
            .gap(6.0)
            .margins(9.0, 0.0, 0.0, 0.0),
        );
    }
    if properties.has_rights() {
        let (change, run) = properties.rights();
        parts.push(spacer());
        parts.push(separator().rigid());
        parts.push(beside(
            "Rights:",
            [
                check_box("properties.change", "Can be changed", change),
                check_box("properties.run", "Can run as a program", run),
            ],
        ));
    }
    column(parts).grow()
}

/// Check boxes with a word before them.
fn beside(name: &str, boxes: impl IntoIterator<Item = View>) -> View {
    let whole = column(boxes);
    let gap = if name == "Rights:" { 2.0 } else { 8.0 };
    row([text(name).width(NAMES).rigid(), whole.gap(gap).grow()])
        .align(Align::Start)
        .margins(9.0, 0.0, 0.0, 0.0)
        .rigid()
}

fn attribute(id: &str, words: &str, tick: &Tick) -> View {
    column([
        check_box(format!("properties.{id}"), words, tick.on)
            .partly(tick.partly)
            .disabled(tick.fixed),
        note(tick.note.as_str())
            .id(format!("properties.{id}.note"))
            .margins(0.0, 0.0, 0.0, 19.0),
    ])
}

fn earlier(files: &Explorer, properties: &Properties, cx: &ViewCx) -> View {
    let none = Vec::new();
    let earlier = properties.earlier.as_ref();
    let versions = match earlier.and_then(|earlier| earlier.versions.as_ref()) {
        Some(Ok(versions)) => versions,
        _ => &none,
    };
    let folder = properties.one().is_some_and(|one| one.folder);
    let (lasting, repo) = properties
        .one()
        .map_or((Lasting::Unknown, Repo::No), |one| files.state(&one.path));
    let has = !versions.is_empty();
    let about = match earlier {
        _ if folder && repo.is_in() => {
            "Every file in here has earlier versions of its own. Look at the properties of the file."
        }
        _ if !has && !repo.is_in() && lasting != Lasting::Unknown => {
            "Only what is included in your repository has earlier versions."
        }
        Some(Earlier {
            unsaved: Some(true),
            ..
        }) => {
            "The file you have now has changes that aren't committed, so Restore puts the earlier one beside it."
        }
        _ => "Restore replaces the file you have now. The one you have now stays in History.",
    };
    let now = Now(cx.now().clone());
    let columns = Columns::new([
        Column::new("date", "Date", 126.0).unsorted(),
        Column::new("size", "Size", 42.0).right().unsorted(),
        Column::new("computer", "Computer", 66.0).unsorted(),
        Column::new("message", "Committed with", 126.0).unsorted(),
    ]);
    let selected = earlier.map(|earlier| earlier.selected).filter(|_| has);
    let list = List::new(VERSIONS, versions.len())
        .name("Versions")
        .columns(&columns)
        .selection(&Selection::maybe(selected))
        .show(cx, |at| {
            let own = &versions[at];
            let time = own.version.time.parse();
            let time = time.map(|time| now.whole(time)).unwrap_or_default();
            let size = match own.size {
                0 => String::new(),
                bytes => words::size(bytes),
            };
            let message = own.version.message.lines().next().unwrap_or_default();
            columns
                .row(
                    cx,
                    [
                        row([item_name(time)]),
                        text(size),
                        text(own.version.computer.as_str()),
                        text(message),
                    ],
                )
                .id(format!("properties.version.{at}"))
                .name(own.version.message.as_str())
        })
        .bar_when_needed()
        .surface(Part::Sunk)
        .first_focus();
    let words = match earlier.map(|earlier| &earlier.versions) {
        Some(None) => "Looking for earlier versions…",
        Some(Some(Err(why))) => why.as_str(),
        Some(Some(Ok(_))) if !has && repo.is_in() => "The first one comes with your next commit.",
        _ => "",
    };
    let words = (!words.is_empty()).then(|| {
        row([label("properties.versions.note", words)
            .ink(Paint::InkOff)
            .wrapped()
            .grow()])
        .pinned(12.0, 27.0, 12.0, Len::Auto)
    });
    let can = has && earlier.is_some_and(|earlier| !earlier.busy);
    let one = |id: &str, words: &str| button(format!("properties.{id}"), words).enabled(can);
    column([
        row([
            picture(files, properties),
            paragraph(about).id("properties.about").grow(),
        ])
        .gap(14.0)
        .margins(0.0, 0.0, 12.0, 0.0)
        .rigid(),
        text("Versions:")
            .height(16.0)
            .margins(0.0, 0.0, 3.0, 0.0)
            .rigid(),
        stack([list].into_iter().chain(words)).grow(),
        buttons([
            one("view", "View"),
            one("copy", "Copy…"),
            one("restore", "Restore"),
        ])
        .margins(10.0, 0.0, 0.0, 0.0),
    ])
    .grow()
}

fn drive(files: &Explorer, properties: &Properties, id: &str) -> View {
    let Some(drive) = files.drives().iter().find(|drive| drive.id == id) else {
        return paragraph("This drive isn't there any more.");
    };
    let kind = match drive.icon {
        "sd-card" => "Memory card",
        "disc" => "Disc",
        _ => "USB drive",
    };
    let place = match &drive.mounted {
        Some(place) => crate::home::shown(place.as_os_str()),
        None if drive.locked => "Encrypted, and not open yet".into(),
        None => "Not open yet".into(),
    };
    let mut parts = vec![
        row([
            icon(drive.icon, 32.0).rigid(),
            label("properties.name", drive.title()).grow(),
        ])
        .gap(14.0)
        .margins(0.0, 0.0, 11.0, 0.0)
        .rigid(),
        separator().rigid(),
        lines([
            ("kind", "Type:", kind.into()),
            ("where", "Location:", place),
        ]),
        separator().rigid(),
    ];
    match properties.space {
        Some((all, free)) => {
            let used = all.saturating_sub(free);
            let amount = |id: &str, part: Option<Paint>, words: &str, bytes: u64| {
                let square = match part {
                    Some(paint) => View::of("", Role::None, Square(paint)),
                    None => View::new(),
                };
                row([
                    square.size(12.0, 12.0).rigid(),
                    text(words).width(76.0).rigid(),
                    label(
                        format!("properties.{id}"),
                        words::counted(bytes, "byte", "bytes"),
                    )
                    .text_right()
                    .grow(),
                    text(words::size(bytes)).text_right().width(70.0).rigid(),
                ])
                .gap(8.0)
                .height(18.0)
            };
            let part = used as f32 / all.max(1) as f32;
            parts.push(
                column([
                    amount("used", Some(Paint::Select), "Used:", used),
                    amount("free", Some(Paint::Light), "Free:", free),
                ])
                .margins(9.0, 0.0, 6.0, 0.0)
                .rigid(),
            );
            parts.push(separator().rigid());
            parts.push(
                amount("size", None, "Size:", all)
                    .margins(6.0, 0.0, 10.0, 0.0)
                    .rigid(),
            );
            parts.push(
                row([View::of("properties.full", Role::None, Pie(part)).size(140.0, 70.0)])
                    .justify(Justify::Center)
                    .rigid(),
            );
        }
        None => parts.push(lines([("size", "Size:", whole_size(drive.size))])),
    }
    column(parts).grow()
}

fn trash(files: &Explorer) -> View {
    let count = files.trash_count() as u64;
    column([
        row([
            icon(if count > 0 { "trash-full" } else { "trash" }, 32.0).rigid(),
            label("properties.name", "Trash").grow(),
        ])
        .gap(14.0)
        .margins(0.0, 0.0, 11.0, 0.0)
        .rigid(),
        separator().rigid(),
        lines([("contains", "Contains:", words::items(count))]),
        row([
            note("What is in here stays until you empty it.").grow(),
            button("properties.empty", "Empty the Trash").disabled(count == 0),
        ])
        .gap(8.0)
        .rigid(),
    ])
    .grow()
}

/// A small square in the color of a slice.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Square(Paint);

impl Control for Square {
    fn draw(&self, cx: &mut DrawCx) {
        let (rect, line) = (cx.rect(), cx.px(1.0));
        let (dark, inside) = (cx.look.color(Paint::Ink), cx.look.color(self.0));
        cx.fill(rect, dark);
        cx.fill(rect.inset(line), inside);
    }
}

/// How full a drive is: a round slab seen from the front, with the slice that is used.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Pie(f32);

impl Pie {
    /// The color at a place, as if it were cut out of paper. `None` beside it.
    fn at(self, x: f32, y: f32, size: (f32, f32), look: &Look) -> Option<Color> {
        let thick = size.1 * 0.16;
        let (rx, ry) = (size.0 / 2.0, (size.1 - thick) / 2.0);
        let across = (x - rx) / rx;
        let on = |y: f32| across * across + ((y - ry) / ry).powi(2);
        let line = look.color(Paint::Ink);
        let top = on(y);
        if top <= 1.0 {
            let edge = on(y - 1.0).max(on(y + 1.0));
            let beside = ((x - rx).abs() + 1.0) / rx;
            if edge.max(beside * beside + ((y - ry) / ry).powi(2)) > 1.0 {
                return Some(line);
            }
            return Some(look.color(self.slice(x - rx, (y - ry) * rx / ry)));
        }
        if across.abs() > 1.0 || y < ry {
            return None;
        }
        // The side below the front edge, in the darker color of the slice above it.
        let front = ry + ry * (1.0 - across * across).sqrt();
        if y > front + thick {
            return None;
        }
        if y > front + thick - 1.0 || across.abs() > 1.0 - 1.0 / rx {
            return Some(line);
        }
        let above = self.slice(x - rx, (front - ry) * rx / ry);
        let mut color = look.color(above);
        for part in [&mut color.r, &mut color.g, &mut color.b] {
            *part = (u16::from(*part) * 5 / 8) as u8;
        }
        Some(color)
    }

    /// Which slice is in this direction. The used one begins at the right and goes on below.
    fn slice(self, x: f32, y: f32) -> Paint {
        let around = y.atan2(x).rem_euclid(std::f32::consts::TAU) / std::f32::consts::TAU;
        if around < self.0 {
            Paint::Select
        } else {
            Paint::Light
        }
    }
}

impl Control for Pie {
    fn draw(&self, cx: &mut DrawCx) {
        let rect = cx.rect();
        let (width, height) = (rect.width.max(0) as u32, rect.height.max(0) as u32);
        let size = (width as f32, height as f32);
        let mut pixels = Vec::with_capacity((width * height) as usize);
        for y in 0..height {
            for x in 0..width {
                let color = self.at(x as f32 + 0.5, y as f32 + 0.5, size, cx.look);
                pixels.push(color.map_or([0; 4], |color| [color.r, color.g, color.b, 255]));
            }
        }
        let picture = Picture {
            width,
            height,
            pixels: pixels.into(),
        };
        cx.picture(std::sync::Arc::new(picture), rect);
    }
}
