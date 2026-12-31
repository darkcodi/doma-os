//! The property sheets: General with the attributes, Apps of a folder, and Earlier versions.

use super::window::{Extra, app_icon};
use crate::model::{Earlier, Explorer, Of, Openers, Properties, Protects, Reach, Tab, Tick};
use crate::rules::{Lasting, Repo};
use crate::words::{self, Now};
use doma_permission_windows::words as rights;
use doma_toolkit::*;

/// The ID of the sheet. Its buttons are `properties.ok` and so on.
pub const SHEET: &str = "properties";
pub const VERSIONS: &str = "properties.versions";
pub const APPS: &str = "properties.apps";

/// Where the values stand beside their names.
const NAMES: f32 = 76.0;

/// As large as in the design, and higher where a file has more to say.
pub fn size(files: &Explorer, properties: &Properties) -> [f32; 2] {
    let [width, height] = Look::built_in().size.open.properties;
    // The app that opens it, with its button.
    let opens = if properties.all.iter().any(|one| one.folder) {
        0.0
    } else {
        18.0
    };
    match &properties.of {
        Of::Files if properties.has_rights() => [width, height + opens + 48.0],
        Of::Files => [width, height + opens],
        Of::Drive(id) => {
            let drive = files.disk(id);
            let maker = drive.is_some_and(|drive| !drive.maker.is_empty());
            let room = drive.is_some_and(|drive| drive.is_local());
            let windows = drive.is_some_and(|drive| drive.windows);
            let shares = drive.is_some_and(|drive| !files.sharing(drive).is_empty());
            let lines = [maker, windows, shares].into_iter().filter(|line| *line);
            let room = if room { 32.0 } else { 0.0 };
            [width, 374.0 + 18.0 * lines.count() as f32 + room]
        }
        Of::Trash => [width, 200.0],
    }
}

pub fn sheet(
    files: &Explorer,
    key: &str,
    properties: &Properties,
    extra: &Extra,
    cx: &ViewCx,
) -> View {
    let page = match (&properties.of, properties.front(), properties.one()) {
        (Of::Files, Tab::Earlier, Some(_)) => earlier(files, properties, extra, cx),
        (Of::Files, Tab::Apps, Some(_)) => apps(properties.reach.as_ref(), extra, cx),
        (Of::Files, Tab::Protected, Some(_)) => protected(&files.protects(properties)),
        (Of::Files, ..) => general(files, key, properties, extra, cx),
        (Of::Drive(id), ..) => drive(files, properties, id, cx),
        (Of::Trash, ..) => trash(files),
    };
    let tabs = properties.tabs().iter().map(|tab| tab.name());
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
pub fn icon_of(files: &Explorer, properties: &Properties) -> &'static str {
    let all = properties.all.as_slice();
    match (&properties.of, all) {
        (Of::Trash, _) => "trash",
        (Of::Drive(id), _) => files.disk(id).map_or("storage", |drive| drive.icon),
        (Of::Files, [one]) if one.folder => files.home().icon(&one.path),
        (Of::Files, [one]) => match files.state(&one.path).1 {
            Repo::Encrypted => crate::kinds::Kind::Key.icon(),
            _ => one.kind.icon(),
        },
        (Of::Files, all) if all.iter().all(|one| one.folder) => "folder",
        (Of::Files, _) => "documents",
    }
}

fn picture(files: &Explorer, properties: &Properties, extra: &Extra) -> View {
    let one = properties.one();
    let icon = Icon {
        name: icon_of(files, properties).into(),
        size: 32.0,
        temporary: one.is_some_and(|one| files.state(&one.path).0.is_temporary()),
        dims: false,
    };
    match one {
        Some(one) => extra.logo.show(icon, &one.path, one.link.is_some()),
        None => icon_as(icon),
    }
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

/// The app that a double-click opens these files with, and the way to another one.
fn opens_with(openers: &Openers, extra: &Extra) -> View {
    let usual = openers
        .can
        .iter()
        .find(|app| Some(&app.id) == openers.usual.as_ref());
    let icon = usual.map(|app| app_icon(&app.icon, 16.0, extra.pictures));
    let name = match usual {
        Some(app) => app.name.as_str(),
        None if openers.can.is_empty() => "No app yet",
        None => "Several apps",
    };
    // Without a kind that all of them have, there is nothing to choose for.
    let change = openers.kind.is_some();
    row([text("Opens with:").width(NAMES).rigid()])
        .children(icon)
        .child(label("properties.opens-with", name).cut_middle().grow())
        .child(button("properties.change-app", "Change…").disabled(!change))
        .gap(4.0)
        .margins(0.0, 0.0, 8.0, 0.0)
        .rigid()
}

/// `401 MB (420,478,976 bytes)`
fn whole_size(bytes: u64) -> String {
    format!(
        "{} ({})",
        words::size(bytes),
        words::counted(bytes, "byte", "bytes")
    )
}

fn general(
    files: &Explorer,
    key: &str,
    properties: &Properties,
    extra: &Extra,
    cx: &ViewCx,
) -> View {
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
                // In the middle beside the icon, which is between two pixels.
                .margins(1.0, 0.0, 0.0, 0.0)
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
    // Of several items, the line at the top says what they are.
    let contains = match folders {
        0 => String::new(),
        _ if one.is_none() => String::new(),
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
        row([picture(files, properties, extra), name])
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
        ]),
    ];
    if let Some(openers) = files.openers(key) {
        parts.push(opens_with(openers, extra));
    }
    parts.push(separator().rigid());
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
        parts.push(separator().margins(9.0, 0.0, 0.0, 0.0).rigid());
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

fn earlier(files: &Explorer, properties: &Properties, extra: &Extra, cx: &ViewCx) -> View {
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
                        item_name(time).paddings(0.0, 0.0, 0.0, 3.0),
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
            picture(files, properties, extra),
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

/// Which apps can reach the folder, after `docs/images/app-isolation/folder-apps.png`.
fn apps(reach: Option<&Reach>, extra: &Extra, cx: &ViewCx) -> View {
    let rows = reach.map_or(&[][..], |reach| &reach.rows);
    // Most folders have answers of their own, and then nobody needs the column.
    let through = rows.iter().any(|row| row.through.is_some());
    let column_of = |id: &str, name: &str, width: f32| Column::new(id, name, width).unsorted();
    let columns = match through {
        false => Columns::new([
            column_of("app", "App", 130.0),
            column_of("may", "May", 130.0),
            column_of("last", "Last used", 86.0),
        ]),
        true => Columns::new([
            column_of("app", "App", 90.0),
            column_of("may", "May", 112.0),
            column_of("through", "Through", 76.0),
            column_of("last", "Last used", 82.0),
        ]),
    };
    let list = List::new(APPS, rows.len())
        .name("Apps")
        .columns(&columns)
        .selection(&Selection::maybe(reach.and_then(Reach::at)))
        .typing()
        .show(cx, |at| {
            let own = &rows[at];
            let answer = text(own.answer());
            let answer = match own.may {
                Some(doma_permissions::May::No) => answer.ink(Paint::InkOff),
                _ => answer,
            };
            let icon = app_icon(&own.icon, 16.0, extra.pictures);
            let mut cells = vec![named_with(icon, own.name.as_str()), answer];
            if through {
                cells.push(text(own.through.as_deref().unwrap_or_default()));
            }
            cells.push(text(rights::last(own.last, cx.now())));
            columns
                .row(cx, cells)
                .id(format!("{APPS}.{at}"))
                .role(Kit::ListItem)
                .name(own.name.as_str())
        })
        .bar_when_needed()
        .surface(Part::Sunk)
        .first_focus();
    let there = reach.is_some_and(|reach| reach.is_there() && reach.gone.is_none());
    let words = match reach.map(|reach| &reach.gone) {
        Some(Some(why)) => why.as_str(),
        _ if there && rows.is_empty() => "No app has an answer for this folder.",
        _ => "",
    };
    let words = (!words.is_empty()).then(|| {
        row([label("properties.apps.note", words)
            .ink(Paint::InkOff)
            .wrapped()
            .grow()])
        .pinned(27.0, 12.0, 12.0, Len::Auto)
    });
    let one = |id: &str, words: &str, can: bool| {
        button(format!("properties.apps.{id}"), words).enabled(there && can)
    };
    let closed = reach.map(Reach::closed).unwrap_or_default();
    let note = (!closed.note.is_empty()).then(|| {
        note(closed.note.as_str())
            .id("properties.apps.close-folder.note")
            .margins(2.0, 0.0, 0.0, 19.0)
    });
    let close = check_box(
        "properties.apps.close-folder",
        "No app may ask for this folder",
        closed.on,
    );
    column([
        paragraph("These apps can reach this folder:")
            .margins(0.0, 0.0, 6.0, 0.0)
            .rigid(),
        stack([list].into_iter().chain(words)).grow(),
        row([
            one("add", "Add…", true),
            one("change", "Change…", reach.is_some_and(Reach::can_change)),
            one("remove", "Remove", reach.is_some_and(Reach::can_remove)),
        ])
        .gap(6.0)
        .margins(10.0, 0.0, 10.0, 0.0)
        .rigid(),
        column(
            [close.enabled(there && !closed.fixed)]
                .into_iter()
                .chain(note),
        )
        .rigid(),
    ])
    .grow()
}

/// Which programs may open what is in the folder, if not all of them may.
fn protected(own: &Protects) -> View {
    let there = own.gone.is_none();
    let words = own.gone.as_deref().unwrap_or(&own.tick.note);
    let words = (!words.is_empty()).then(|| {
        note(words)
            .id("properties.protect.note")
            .margins(2.0, 0.0, 0.0, 19.0)
    });
    let tick = check_box(
        "properties.protect",
        "Only these programs may open what is in here:",
        own.tick.on,
    )
    .enabled(there && !own.tick.fixed);
    let tick = column([tick].into_iter().chain(words))
        .margins(0.0, 0.0, 8.0, 0.0)
        .rigid();
    let can = there && own.tick.on && !own.tick.fixed;
    column([
        tick,
        own.who.view("properties.protect.who", can).grow(),
        note("You can always open it in Explorer. All other programs are refused, also Claude Code and cargo.")
            .margins(8.0, 0.0, 0.0, 0.0)
            .rigid(),
        row([
            button("properties.protect.allow", "Allow a program…").enabled(can),
            button("properties.protect.list", "All protected files…").enabled(there),
        ])
        .gap(6.0)
        .margins(10.0, 0.0, 0.0, 0.0)
        .rigid(),
    ])
    .grow()
}

fn drive(files: &Explorer, properties: &Properties, id: &str, cx: &ViewCx) -> View {
    let Some(drive) = files.disk(id) else {
        return paragraph("This drive isn't there any more.");
    };
    let place = match &drive.mounted {
        // Its files are what the next line speaks of.
        _ if drive.is_local() => String::new(),
        Some(place) => crate::home::shown(place.as_os_str()),
        None if drive.locked => "Encrypted, and not open yet".into(),
        None => "Not open yet".into(),
    };
    let holds = match (drive.is_local(), drive.windows) {
        (true, _) => "Doma, your apps and your files",
        (_, true) => "Windows",
        _ => "",
    };
    let sharing = words::names(&files.sharing(drive));
    let mut parts = vec![
        row([
            super::disks::picture(drive, false, cx),
            label("properties.name", drive.title()).grow(),
        ])
        .gap(14.0)
        .margins(0.0, 0.0, 11.0, 0.0)
        .rigid(),
        separator().rigid(),
        lines([
            ("kind", "Type:", drive.kind().into()),
            ("maker", "Made by:", drive.maker.clone()),
            ("where", "Location:", place),
            ("holds", "Holds:", holds.into()),
            ("shares", "Same disk:", sharing),
        ]),
        separator().rigid(),
    ];
    match properties.space {
        Some((all, free)) => {
            let used = all.saturating_sub(free);
            let amount = |id: &str, part: Option<Paint>, words: &str, bytes: u64| {
                let square = part.map_or_else(View::new, swatch);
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
            parts.push(
                column([
                    amount("used", Some(Paint::Select), "Used:", used),
                    amount("free", Some(Paint::Doc), "Free:", free),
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
            let slices = [(Paint::Select, used), (Paint::Doc, free)];
            let pie = pie("properties.full", all, slices).name("How full it is");
            parts.push(row([pie]).justify(Justify::Center).rigid());
        }
        None if drive.size == 0 => {}
        None => parts.push(lines([("size", "Size:", whole_size(drive.size))])),
    }
    if drive.is_local() {
        let room = button("properties.room", "Make Room…");
        parts.push(spacer());
        parts.push(buttons([room]).rigid());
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
            // In the type of the button and not of a note, so that the words of both stand on one line.
            text("What is in here stays until you empty it.")
                .soft()
                .grow(),
            button("properties.empty", "Empty the Trash").disabled(count == 0),
        ])
        .gap(8.0)
        .rigid(),
    ])
    .grow()
}
