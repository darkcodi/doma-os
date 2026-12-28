//! The mock windows of app isolation: every window that the owner was shown on 28 December 2026, the chosen ones and the
//! others. `docs/APP_ISOLATION.md` and `docs/APP_ISOLATION_OPTIONS.md` show their pictures. All names and answers in them are
//! made up, and nothing here does anything.
//!
//! It writes one PNG for each window into a folder, at a scale of 200%:
//!
//! ```sh
//! DOMA_REVIEW=off cargo run -p doma-toolkit --example app_permissions -- /tmp/windows
//! for f in /tmp/windows/*.png; do magick "$f" -dither None -colors 128 -strip "PNG8:docs/images/app-isolation/${f##*/}"; done
//! ```
//!
//! `DOMA_REVIEW=off` turns the layout review off, because some of these windows were rejected for being too full.

use doma_toolkit::*;

const APP: AppInfo = AppInfo {
    id: "mock",
    name: "Doma",
};

/// What the frame adds to the width of a window, and the frame and its title to the height.
const FRAME: f32 = 8.0;
const TITLE: f32 = 27.0;

/// The picture's name, the title, the icon in the title, and the size of what is inside.
const WINDOWS: &[(&str, &str, &str, f32, f32)] = &[
    // The first page: nine questions.
    ("new-app-rule", "App Permissions", "programs", 430.0, 206.0),
    ("folder-three-buttons", "GIMP", "gimp", 430.0, 112.0),
    ("folder-choices", "GIMP", "gimp", 430.0, 246.0),
    (
        "internet-at-install",
        "Install Blender",
        "blender",
        430.0,
        288.0,
    ),
    (
        "internet-first-try",
        "Calculator Plus",
        "calculator",
        430.0,
        216.0,
    ),
    (
        "internet-addresses",
        "Blender Properties",
        "blender",
        480.0,
        330.0,
    ),
    ("open-other-app", "Telegram", "telegram", 430.0, 156.0),
    ("screen-choose", "OBS Studio", "obs", 430.0, 304.0),
    ("screen-refused", "Discord", "signal", 430.0, 104.0),
    ("app-page", "Blender Properties", "blender", 430.0, 400.0),
    ("cp-apps-table", "App Permissions", "programs", 660.0, 262.0),
    ("throwaway-computer", "Explorer", "computer", 430.0, 140.0),
    // The second page: six questions.
    ("ask-file", "GIMP", "gimp", 430.0, 142.0),
    ("ask-file-sentence", "GIMP", "gimp", 430.0, 122.0),
    ("ask-file-folder", "GIMP", "gimp", 430.0, 262.0),
    ("ask-file-small", "GIMP", "gimp", 430.0, 92.0),
    ("ask-file-more", "GIMP", "gimp", 430.0, 290.0),
    ("first-start-lists", "Blender", "blender", 430.0, 318.0),
    ("first-start", "Blender", "blender", 430.0, 292.0),
    ("ask-helper", "Kdenlive", "kdenlive", 430.0, 176.0),
    (
        "props-programs",
        "Kdenlive Properties",
        "kdenlive",
        480.0,
        300.0,
    ),
    (
        "props-internet",
        "Blender Properties",
        "blender",
        480.0,
        322.0,
    ),
    (
        "props-folders",
        "Blender Properties",
        "blender",
        480.0,
        322.0,
    ),
    ("cp-by-kind", "App Permissions", "programs", 620.0, 290.0),
    ("cp-one-list", "App Permissions", "programs", 620.0, 290.0),
    ("folder-apps", "Secret Properties", "folder", 430.0, 300.0),
    ("open-in-vm", "Explorer", "computer", 430.0, 158.0),
];

/// A balloon has no frame of a window.
const BALLOON: (&str, f32, f32) = ("blocked-balloon", 372.0, 64.0);

/// A question: an icon, what is asked, and buttons at the lower right.
fn ask(picture: &str, head: &str, body: Vec<View>, buttons: Vec<View>) -> View {
    let mut words = vec![paragraph(head).strong()];
    words.extend(body);
    column([
        row([icon(picture, 32.0), column(words).gap(9.0).grow()])
            .gap(14.0)
            .align(Align::Start)
            .grow(),
        row(std::iter::once(View::new().grow()).chain(buttons)).gap(6.0),
    ])
    .gap(12.0)
    .padding(12.0)
}

/// Round choices, each with an optional grey line below.
fn choose(name: &str, on: usize, words: &[(&str, &str)]) -> View {
    radios(
        format!("{name}.radios"),
        name.to_owned(),
        words.iter().enumerate().map(|(at, (what, more))| {
            let id = format!("{name}.{at}");
            if more.is_empty() {
                radio(id, *what, at == on)
            } else {
                column([
                    radio(id, *what, at == on),
                    note(*more).margins(0.0, 0.0, 0.0, 19.0),
                ])
            }
        }),
    )
    .gap(6.0)
}

fn b(name: &str) -> View {
    button(format!("b.{name}"), name)
}

fn drop_list(id: &str, words: &str, width: f32) -> View {
    drop_down(id.to_owned(), Some(0), [words.to_owned()]).width(width)
}

fn line_of(parts: Vec<View>) -> View {
    row(parts).gap(6.0)
}

/// A list with columns. The first column has an icon, and an answer of "No" is grey.
fn table(
    cx: &ViewCx,
    id: &str,
    heads: &[(&str, f32)],
    rows: &'static [&'static [&'static str]],
    pics: &'static [&'static str],
) -> View {
    let columns = Columns::new(
        heads
            .iter()
            .map(|(name, width)| Column::new(name.to_lowercase(), *name, *width)),
    );
    let list = List::new(id.to_owned(), rows.len())
        .columns(&columns)
        .selection(&Selection::one(1))
        .show(cx, |at| {
            let cells = rows[at].iter().enumerate().map(|(column, words)| {
                if column == 0 {
                    named(pics[at], *words, false)
                } else if *words == "No" {
                    text(*words).ink(Paint::InkOff)
                } else {
                    text(*words)
                }
            });
            columns
                .row(cx, cells.collect::<Vec<_>>())
                .id(format!("{id}.{at}"))
        })
        .bar_when_needed();
    column([list.grow()])
        .align(Align::Stretch)
        .surface(Part::Sunk)
}

/// A property sheet with these tabs.
fn tabs<const N: usize>(names: [&'static str; N], at: usize, parts: Vec<View>) -> View {
    sheet(
        "s",
        at,
        names,
        column(parts).gap(10.0),
        sheet_buttons("s", false),
    )
}

/// The tabs of an app's properties. The first page had no tab for programs yet.
const EARLY: [&str; 4] = ["General", "Internet", "Folders", "History"];
const TABS: [&str; 5] = ["General", "Internet", "Folders", "Programs", "History"];

/// What an app may do at its first start, as a list of answers.
fn answers(lines: &[(&str, &str)], width: f32) -> View {
    form(
        lines
            .iter()
            .enumerate()
            .map(|(at, (what, answer))| line(*what, drop_list(&format!("n{at}"), answer, width))),
    )
    .label_width(Track::Fit)
}

/// The windows of the first page.
fn first_page(window: &str, cx: &ViewCx) -> Option<View> {
    Some(match window {
        "new-app-rule" => column([
            group(
                "new",
                "What a new app may do",
                [choose(
                    "New apps",
                    1,
                    &[
                        (
                            "Nothing, and nobody asks me",
                            "You switch on what an app needs on its page.",
                        ),
                        (
                            "Nothing, but it can ask me",
                            "One question at a time, and no more after a second no.",
                        ),
                        (
                            "Everything, as on other computers",
                            "Doma still shows what the app uses.",
                        ),
                    ],
                )],
            ),
            row([View::new().grow(), b("OK").on_return(), b("Cancel")]).gap(6.0),
        ])
        .gap(12.0)
        .padding(12.0),
        "folder-three-buttons" => ask(
            "gimp",
            "GIMP wants to look into your Pictures folder.",
            vec![paragraph(
                "It could read, change and delete everything in there.",
            )],
            vec![
                b("Allow"),
                b("Only this time"),
                b("Don't allow").on_return(),
            ],
        ),
        "folder-choices" => ask(
            "gimp",
            "GIMP wants to look into your Pictures folder.",
            vec![
                choose(
                    "What it may do",
                    0,
                    &[
                        (
                            "Only files that I choose",
                            "The next window lets you pick them.",
                        ),
                        ("Read everything, change nothing", ""),
                        ("Read and change everything", ""),
                        (
                            "Show it an empty folder",
                            "For apps that don't work without a yes.",
                        ),
                    ],
                ),
                check_box("again", "Only until GIMP is closed", false),
            ],
            vec![b("OK").on_return(), b("Don't allow")],
        ),
        "internet-at-install" => ask(
            "blender",
            "Before Blender starts for the first time",
            vec![
                answers(
                    &[
                        ("Internet", "Ask me"),
                        ("Devices at home", "No"),
                        ("Your folders", "Ask me"),
                        ("Other programs", "Ask me"),
                        ("Camera", "No"),
                        ("Microphone", "No"),
                    ],
                    190.0,
                ),
                note("Its maker says that it needs: your folders, the graphics card."),
            ],
            vec![b("Install").on_return(), b("Cancel")],
        ),
        "internet-first-try" => ask(
            "calculator",
            "Calculator Plus wants to use the internet.",
            vec![
                paragraph("It is trying to reach stats.example.com."),
                choose(
                    "Internet",
                    0,
                    &[
                        ("No", "The app finds no connection, as on a plane."),
                        ("Only stats.example.com", ""),
                        ("Everything on the internet", ""),
                    ],
                ),
                check_box("again", "Only until it is closed", false),
            ],
            vec![b("OK").on_return()],
        ),
        "internet-addresses" => tabs(
            EARLY,
            1,
            vec![
                line_of(vec![
                    text("New addresses:"),
                    drop_list("new", "Ask me", 150.0),
                ]),
                table(
                    cx,
                    "addresses",
                    &[("Address", 210.0), ("Answer", 90.0), ("Last used", 110.0)],
                    &[
                        &["www.blender.org", "Yes", "Today 13:58"],
                        &["extensions.blender.org", "Yes", "Today 13:58"],
                        &["stats.example.com", "No", "Today 13:57"],
                        &["192.168.1.20 (home)", "No", "Yesterday"],
                    ],
                    &["web", "web", "web", "computers"],
                )
                .height(150.0),
                line_of(vec![b("Allow"), b("Don't allow"), b("Remove")]),
            ],
        ),
        "open-other-app" => ask(
            "telegram",
            "Telegram wants to open a page in Firefox.",
            vec![
                label("where", "https://doma.example/docs?from=telegram"),
                paragraph("The address can carry words from Telegram to that site."),
                check_box("again", "Don't ask again for Telegram and Firefox", false),
            ],
            vec![b("Open"), b("Don't open").on_return()],
        ),
        "screen-choose" => ask(
            "obs",
            "OBS Studio wants to record your screen.",
            vec![
                choose(
                    "What it sees",
                    1,
                    &[
                        ("Nothing", ""),
                        ("One window", ""),
                        ("The whole screen", "Passwords and balloons stay hidden."),
                    ],
                ),
                table(
                    cx,
                    "windows",
                    &[("Window", 270.0)],
                    &[&["Firefox: Doma"], &["Blender: scene.blend"], &["Terminal"]],
                    &["firefox", "blender", "terminal"],
                )
                .height(86.0),
                check_box("sound", "With sound", false),
            ],
            vec![b("Record").on_return(), b("Cancel")],
        ),
        "screen-refused" => ask(
            "signal",
            "Discord can't see your screen.",
            vec![paragraph(
                "You can allow it in Control Panel, on the page App Permissions.",
            )],
            vec![b("Open Control Panel"), b("OK").on_return()],
        ),
        "app-page" => tabs(
            EARLY,
            0,
            vec![
                row([
                    icon("blender", 32.0),
                    text("Blender").strong(),
                    View::new().grow(),
                    text("From nixpkgs"),
                ])
                .gap(12.0),
                separator(),
                answers(
                    &[
                        ("Internet", "Only 2 addresses"),
                        ("Devices at home", "No"),
                        ("Your folders", "Projects: read and change"),
                        ("Other programs", "Ask me"),
                        ("Screen", "Ask me each time"),
                        ("Clipboard", "Only when I paste"),
                        ("Camera", "No"),
                        ("Microphone", "No"),
                    ],
                    200.0,
                ),
                line_of(vec![b("Allow everything"), b("Forget all answers")]),
            ],
        ),
        "cp-apps-table" => column([
            paragraph("What each app may do. Double-click an app for more."),
            table(
                cx,
                "apps",
                &[
                    ("App", 128.0),
                    ("Internet", 86.0),
                    ("Folders", 108.0),
                    ("Programs", 80.0),
                    ("Screen", 70.0),
                    ("Camera", 66.0),
                    ("Microphone", 80.0),
                ],
                &[
                    &["Audacity", "No", "Music", "No", "No", "No", "Yes"],
                    &[
                        "Blender",
                        "2 addresses",
                        "Projects",
                        "Ask",
                        "Ask",
                        "No",
                        "No",
                    ],
                    &["Firefox", "Yes", "Downloads", "Ask", "Ask", "Ask", "Ask"],
                    &["GIMP", "No", "Pictures", "No", "Ask", "No", "No"],
                    &["OBS Studio", "Ask", "Videos", "No", "Ask", "Yes", "Yes"],
                    &[
                        "Telegram",
                        "Yes",
                        "Files I choose",
                        "Firefox",
                        "Ask",
                        "Ask",
                        "Ask",
                    ],
                    &[
                        "VS Codium",
                        "Yes",
                        "Everything",
                        "Everything",
                        "No",
                        "No",
                        "No",
                    ],
                ],
                &[
                    "audacity", "blender", "firefox", "gimp", "obs", "telegram", "vscodium",
                ],
            )
            .grow(),
            row([
                check_box("cam", "Camera off for all apps", false),
                check_box("mic", "Microphone off for all apps", false),
                View::new().grow(),
                b("Close"),
            ])
            .gap(16.0),
        ])
        .gap(10.0)
        .padding(12.0),
        "throwaway-computer" => ask(
            "computer",
            "Open free-converter.AppImage in a throwaway computer?",
            vec![paragraph(
                "It runs on a small computer inside of yours, without your files. When you close it, all of it is gone.",
            )],
            vec![b("Open there").on_return(), b("Open as usual"), b("Cancel")],
        ),
        _ => return None,
    })
}

/// The windows of the second page.
fn second_page(window: &str, cx: &ViewCx) -> Option<View> {
    let gimp = |body, buttons| {
        ask(
            "gimp",
            "GIMP wants to open sea.png in Pictures.",
            body,
            buttons,
        )
    };
    let first_start = |body| {
        ask(
            "blender",
            "Blender starts for the first time. What may it do?",
            body,
            vec![b("Start").on_return(), b("Cancel")],
        )
    };
    let later = "You can change all of it later in Blender's properties and in Control Panel.";
    Some(match window {
        "ask-file" => gimp(
            vec![
                check_box("change", "It may also change it", false),
                check_box("again", "Only until GIMP is closed", false),
            ],
            vec![
                b("Only this file").on_return(),
                b("All of Pictures"),
                b("Don't allow"),
            ],
        ),
        "ask-file-sentence" => gimp(
            vec![line_of(vec![
                text("It may"),
                drop_list("d1", "read", 92.0),
                drop_list("d2", "only this file", 112.0),
                drop_list("d3", "always", 104.0),
            ])],
            vec![b("Allow").on_return(), b("Don't allow")],
        ),
        "ask-file-folder" => gimp(
            vec![
                table(
                    cx,
                    "files",
                    &[("In Pictures", 190.0), ("GIMP may", 110.0)],
                    &[
                        &["Everything in here", "No"],
                        &["sea.png", "Read"],
                        &["harbor.png", "No"],
                        &["Holiday 2026", "No"],
                        &["Scans", "No"],
                    ],
                    &["pictures", "image", "image", "folder", "folder"],
                )
                .height(124.0),
                line_of(vec![
                    text("sea.png:"),
                    drop_list("d1", "Read", 130.0),
                    check_box("again", "Only until GIMP is closed", false),
                ]),
            ],
            vec![b("OK").on_return(), b("Don't allow")],
        ),
        "ask-file-small" => gimp(
            vec![],
            vec![
                b("Let it read the file").on_return(),
                b("Don't allow"),
                b("More >>"),
            ],
        ),
        "ask-file-more" => gimp(
            vec![
                choose(
                    "What",
                    0,
                    &[
                        ("Only this file", ""),
                        ("Files that I choose", ""),
                        ("All of Pictures", ""),
                        ("Show it an empty folder", ""),
                    ],
                ),
                separator(),
                choose("May", 0, &[("Read", ""), ("Read and change", "")]),
                separator(),
                line_of(vec![
                    text("For how long:"),
                    drop_list("d3", "Always", 170.0),
                ]),
            ],
            vec![b("OK").on_return(), b("Don't allow"), b("<< Less")],
        ),
        "first-start-lists" => first_start(vec![
            answers(
                &[
                    ("Internet", "Ask for each address"),
                    ("Devices at home", "No"),
                    ("Your folders", "Ask for each file or folder"),
                    ("Other programs", "Ask for each program"),
                    ("Screen", "Ask each time"),
                    ("Camera", "No"),
                    ("Microphone", "No"),
                ],
                200.0,
            ),
            note(later),
        ]),
        "first-start" => {
            let head = |words: &str| text(words).width(56.0).rigid();
            let mut rows = vec![row([
                text("").width(150.0).rigid(),
                head("No"),
                head("Ask"),
                head("Yes"),
            ])];
            // Which of the three is on at the start.
            let answers = [
                ("Internet", 1),
                ("Devices at home", 0),
                ("Your folders", 1),
                ("Other programs", 1),
                ("Screen", 1),
                ("Camera", 0),
                ("Microphone", 0),
            ];
            for (at, (what, on)) in answers.into_iter().enumerate() {
                let mark = |n: usize| {
                    row([radio(format!("r{at}.{n}"), "", n == on)])
                        .width(56.0)
                        .rigid()
                };
                rows.push(row([
                    text(what).width(150.0).rigid(),
                    mark(0),
                    mark(1),
                    mark(2),
                ]));
            }
            first_start(vec![column(rows).gap(6.0), note(later)])
        }
        "ask-helper" => ask(
            "kdenlive",
            "Kdenlive wants to start ffmpeg.",
            vec![
                label("line", "ffmpeg -i holiday.mp4 -vf scale=1920:-2 out.mp4"),
                paragraph("It came with Kdenlive, and can reach only what Kdenlive can."),
                check_box("again", "Don't ask again for Kdenlive and ffmpeg", false),
            ],
            vec![b("Allow").on_return(), b("Don't allow")],
        ),
        "props-programs" => tabs(
            TABS,
            3,
            vec![
                line_of(vec![
                    text("What came with it:"),
                    drop_list("d1", "Allow", 90.0),
                    text("Everything else:"),
                    drop_list("d2", "Ask me", 90.0),
                ]),
                table(
                    cx,
                    "programs",
                    &[
                        ("Program", 110.0),
                        ("From", 120.0),
                        ("Answer", 70.0),
                        ("Last started", 110.0),
                    ],
                    &[
                        &["ffmpeg", "Kdenlive", "Yes", "Today 13:58"],
                        &["melt", "Kdenlive", "Yes", "Today 13:58"],
                        &["bash", "Kdenlive", "Yes", "Today 13:40"],
                        &["Firefox", "Your apps", "No", "Yesterday"],
                    ],
                    &["terminal", "terminal", "terminal", "firefox"],
                )
                .height(118.0),
                line_of(vec![b("Allow"), b("Don't allow"), b("Ask me")]),
            ],
        ),
        "props-internet" => tabs(
            TABS,
            1,
            vec![
                line_of(vec![
                    text("Other addresses:"),
                    drop_list("d1", "Ask me", 130.0),
                ]),
                table(
                    cx,
                    "sites",
                    &[("Address", 200.0), ("Answer", 80.0), ("Last used", 110.0)],
                    &[
                        &["*.blender.org", "Yes", "Today 13:58"],
                        &["github.com", "Yes", "Yesterday"],
                        &["stats.example.com", "No", "Today 13:57"],
                        &["*.ads.example.com", "No", "Never"],
                    ],
                    &["web", "web", "web", "web"],
                )
                .height(118.0),
                line_of(vec![
                    text("Add:"),
                    text_field("add", "*.example.org").width(170.0),
                    b("Allow"),
                    b("Don't allow"),
                ]),
                line_of(vec![b("Change…"), b("Remove")]),
            ],
        ),
        "props-folders" => tabs(
            TABS,
            2,
            vec![
                line_of(vec![
                    text("Other files and folders:"),
                    drop_list("d1", "Ask me", 130.0),
                ]),
                table(
                    cx,
                    "places",
                    &[
                        ("File or folder", 190.0),
                        ("May", 116.0),
                        ("Last used", 100.0),
                    ],
                    &[
                        &["Projects", "Read and change", "Today 13:58"],
                        &["Pictures / sea.png", "Read", "Yesterday"],
                        &["Downloads", "Empty folder", "Monday"],
                        &["Secret", "No", "Monday"],
                    ],
                    &["projects", "image", "downloads", "folder"],
                )
                .height(118.0),
                line_of(vec![
                    b("Add file…"),
                    b("Add folder…"),
                    b("Change…"),
                    b("Remove"),
                ]),
            ],
        ),
        "cp-by-kind" => column([
            row([
                table(
                    cx,
                    "kinds",
                    &[("What", 150.0)],
                    &[
                        &["Internet"],
                        &["Folders and files"],
                        &["Other programs"],
                        &["Devices at home"],
                        &["Screen"],
                        &["Camera"],
                        &["Microphone"],
                        &["Clipboard"],
                    ],
                    &[
                        "internet",
                        "folder",
                        "programs",
                        "computers",
                        "display",
                        "webcam",
                        "microphone",
                        "note",
                    ],
                )
                .width(172.0)
                .rigid(),
                table(
                    cx,
                    "who",
                    &[("Folder or file", 150.0), ("App", 110.0), ("May", 116.0)],
                    &[
                        &["Documents", "LibreOffice", "Read and change"],
                        &["Pictures", "GIMP", "Read and change"],
                        &["Pictures / sea.png", "Telegram", "Read"],
                        &["Projects", "Blender", "Read and change"],
                        &["Projects", "VS Codium", "Read and change"],
                        &["Secret", "KeePassXC", "Read"],
                        &["Secret", "Telegram", "No"],
                    ],
                    &[
                        "documents",
                        "pictures",
                        "image",
                        "projects",
                        "projects",
                        "folder",
                        "folder",
                    ],
                )
                .grow(),
            ])
            .gap(8.0)
            .align(Align::Stretch)
            .grow(),
            row([
                b("Add…"),
                b("Change…"),
                b("Remove"),
                View::new().grow(),
                b("Close"),
            ])
            .gap(6.0),
        ])
        .gap(10.0)
        .padding(12.0),
        "cp-one-list" => column([
            line_of(vec![
                text("Search:"),
                text_field("find", "secret").width(150.0),
                text("App:"),
                drop_list("d1", "All", 110.0),
                text("What:"),
                drop_list("d2", "All", 110.0),
            ]),
            table(
                cx,
                "all",
                &[
                    ("App", 116.0),
                    ("What", 90.0),
                    ("Where", 150.0),
                    ("Answer", 110.0),
                    ("Since", 90.0),
                ],
                &[
                    &["KeePassXC", "Folder", "Secret", "Read", "3 December"],
                    &["Telegram", "Folder", "Secret", "No", "Yesterday"],
                    &[
                        "Terminal",
                        "Folder",
                        "Everything",
                        "Read and change",
                        "1 December",
                    ],
                    &[
                        "VS Codium",
                        "Folder",
                        "Everything",
                        "Read and change",
                        "1 December",
                    ],
                ],
                &["keepassxc", "telegram", "terminal", "vscodium"],
            )
            .grow(),
            row([b("Change…"), b("Remove"), View::new().grow(), b("Close")]).gap(6.0),
        ])
        .gap(10.0)
        .padding(12.0),
        "folder-apps" => tabs(
            ["General", "Apps", "Earlier versions"],
            1,
            vec![
                paragraph("These apps can reach this folder:"),
                table(
                    cx,
                    "folder",
                    &[("App", 130.0), ("May", 130.0), ("Last used", 100.0)],
                    &[
                        &["KeePassXC", "Read", "Today 13:58"],
                        &["Telegram", "No", "Yesterday"],
                        &["Terminal", "Read and change", "Today 09:12"],
                        &["VS Codium", "Read and change", "Never"],
                    ],
                    &["keepassxc", "telegram", "terminal", "vscodium"],
                )
                .height(118.0),
                line_of(vec![b("Add…"), b("Change…"), b("Remove")]),
                check_box("never", "No app may ask for this folder", false),
            ],
        ),
        "open-in-vm" => ask(
            "computer",
            "Open free-converter.AppImage in a VM?",
            vec![
                paragraph(
                    "It runs on a small computer inside of yours, without your files. When you close it, all of it is gone.",
                ),
                check_box("net", "With internet", false),
            ],
            vec![
                b("Open in VM").on_return(),
                b("Open without VM"),
                b("Cancel"),
            ],
        ),
        _ => return None,
    })
}

struct Mock;

impl App for Mock {
    type Msg = ();

    fn windows(&self) -> Vec<WindowSpec> {
        WINDOWS
            .iter()
            .map(|(key, title, _, width, height)| {
                WindowSpec::new(*key, *title, *width + FRAME, *height + TITLE)
            })
            .chain([WindowSpec::new(BALLOON.0, "", BALLOON.1, BALLOON.2)])
            .collect()
    }

    fn view(&self, window: &str, cx: &ViewCx) -> View {
        let inside = first_page(window, cx).or_else(|| second_page(window, cx));
        match (WINDOWS.iter().find(|(key, ..)| *key == window), inside) {
            (Some((_, title, picture, ..)), Some(inside)) => {
                framed(*picture, *title, inside).closes("close")
            }
            _ => balloon(
                "balloon",
                "info",
                "Krita couldn't read Documents",
                "You said no on Monday. Click here to change that.",
            )
            .tail_at(60.0),
        }
    }

    fn event(&mut self, _: Event, _: &mut Cx<()>) {}
}

fn main() -> std::io::Result<()> {
    let folder = std::env::args()
        .nth(1)
        .ok_or_else(|| std::io::Error::other("Name a folder for the pictures"))?;
    let folder = std::path::PathBuf::from(folder);
    std::fs::create_dir_all(&folder)?;
    let mut app = Harness::with(APP, 2.0, serde_json::Value::Null, Vec::new(), |_, _| Mock);
    let names = WINDOWS.iter().map(|window| window.0).chain([BALLOON.0]);
    for window in names {
        app.activate_window(window);
        write_png(
            &app.picture_of(window),
            folder.join(format!("{window}.png")),
        )?;
    }
    Ok(())
}
