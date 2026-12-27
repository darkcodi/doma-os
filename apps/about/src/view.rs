//! The windows of About Doma, as in the design.

use crate::machine::Machine;
use crate::model::{
    About, Build, Desktop, For, Icon as LineIcon, Key as Which, Line, Newer, OriginDialog,
    OriginStep, Preview, PreviewState, Question, Source, SourceDialog, SourceStep, Topic, UseState,
    Using, Whose, build_words, lines,
};
use crate::picture::Pixels;
use crate::viewer::Viewer;
use doma_bus::types::JobState;
use doma_share::ask::Load;
use doma_share::fold::fold;
use doma_share::ui;
use doma_share::view::app_icon;
use doma_share::words::{address, plain, short_revision, size};
use doma_toolkit::*;
use std::collections::HashMap;
use std::sync::Arc;

/// The control IDs, all in one place. Those of the design come from there.
pub mod ids {
    pub const CHANGE_BUILD: &str = "about.change-build";
    pub const CHANGE_PROFILE: &str = "about.change-profile";
    pub const OPEN: &str = "about.open-someones";
    pub const SHARE: &str = "about.share";
    pub const ACTIVATE: &str = "about.activate";
    pub const TRY_AGAIN: &str = "about.try-again";
    pub const VERSIONS: &str = "about.versions";
    pub const CHECK: &str = "about.check";
    pub const UPDATE: &str = "about.update";
    pub const STOP: &str = "about.stop";

    pub const OFFICIAL: &str = "origin.official";
    pub const MAIN: &str = "origin.main";
    pub const FORK: &str = "origin.fork";
    pub const FORK_MAIN: &str = "origin.forkMain";
    pub const FOLDER: &str = "origin.folder";
    pub const BRANCH: &str = "origin.branch";
    pub const REPOSITORY: &str = "origin.repo";
    pub const THEIR_BRANCH: &str = "origin.their-branch";
    pub const FOLDER_PATH: &str = "origin.dir";
    pub const FOLDER_BROWSE: &str = "origin.browse";
    pub const ORIGIN_CANCEL: &str = "origin.cancel";
    pub const USE_ORIGIN: &str = "origin.use";

    pub const ADDRESS: &str = "source.address";
    pub const BROWSE: &str = "source.browse";
    pub const COMPUTER: &str = "source.computer.";
    pub const CANCEL: &str = "source.cancel";
    pub const GO: &str = "source.try";
    /// The windows that a profile can be dropped on.
    pub const ABOUT_WINDOW: &str = "about.window";
    pub const SOURCE_WINDOW: &str = "source.window";

    pub const LINES: &str = "review.list";
    pub const THEIRS: &str = "review.build.theirs";
    pub const MINE: &str = "review.build.mine";
    pub const SAVE_AS: &str = "review.save-as";
    pub const USE: &str = "review.use";
    pub const TRY: &str = "review.try";

    pub const USE_LINES: &str = "use.list";
    pub const USE_COMPUTER: &str = "use.computer.";
    pub const USE_CANCEL: &str = "use.cancel";
    pub const USE_NOW: &str = "use.confirm";
    pub const USE_CHANGES: &str = "use.show-changes";

    pub const PREVIEW_SAVE_AS: &str = "preview.save-as";
    pub const PREVIEW_USE: &str = "preview.use";
    pub const PREVIEW_SCREEN: &str = "preview.screen";
    pub const PREVIEW_KEYS: &str = "preview.keys";
    pub const PREVIEW_CLOSE: &str = "preview.close";

    pub const ALERT: &str = "alert.";
    pub const TAKE: &str = "alert.take.";
}

/// The keys of the windows.
pub mod windows {
    pub const ABOUT: &str = "about";
    pub const SOURCE: &str = "source";
    pub const ORIGIN: &str = "origin";
    pub const QUESTION: &str = "question";
    pub const REVIEW: &str = "review-";
    pub const USE: &str = "use-";
    pub const PREVIEW: &str = "preview-";
}

/// What the view shows besides the model.
#[derive(Default)]
pub struct Beside {
    pub machine: Option<Machine>,
    /// The wallpapers of opened profiles.
    pub pictures: HashMap<Which, Arc<Picture>>,
    /// The row the keyboard is at, by list and desktop.
    pub at: HashMap<(Which, bool), usize>,
    pub viewers: HashMap<Which, Viewer>,
}

/// Multiplied with their alpha, as the toolkit draws them.
pub fn to_picture(pixels: &Pixels) -> Arc<Picture> {
    let one = |p: &[u8; 4]| {
        let by = |c: u8| ((c as u16 * p[3] as u16 + 127) / 255) as u8;
        [by(p[0]), by(p[1]), by(p[2]), p[3]]
    };
    Arc::new(Picture {
        width: pixels.width,
        height: pixels.height,
        pixels: pixels.rgba.as_chunks::<4>().0.iter().map(one).collect(),
    })
}

/// The two lines around something sunken.
const SUNK: f32 = 2.0;

/// From 0 to 100.
#[track_caller]
fn how_far(id: &str, percent: u8) -> View {
    progress(id, "How far it is", f64::from(percent) / 100.0)
}

pub fn all_windows(about: &About) -> Vec<WindowSpec> {
    let look = Look::built_in();
    let open = &look.size.open;
    let mut list = Vec::new();
    if about.is_about_open() {
        list.push(question_window(
            windows::ABOUT,
            "About Doma",
            None,
            open.about[0],
        ));
    }
    for desktop in about.desktops() {
        let key = desktop.key;
        let title = desktop.whose.desktop();
        if desktop.review {
            let key = format!("{}{key}", windows::REVIEW);
            list.push(WindowSpec::new(key, &title, 520.0, 453.0).min_size(500.0, 320.0));
        }
        if desktop.preview.is_some() {
            let key = format!("{}{key}", windows::PREVIEW);
            let [width, height] = open.preview;
            let title = format!("Preview of {title}");
            list.push(WindowSpec::new(key, title, width, height).min_size(480.0, 320.0));
        }
        if desktop.using.is_some() {
            let key = format!("{}{key}", windows::USE);
            let spec = WindowSpec::new(key, "Use on This Machine", 500.0, 443.0);
            list.push(spec.min_size(460.0, 360.0));
        }
    }
    let parent = about.is_about_open().then_some(windows::ABOUT);
    if about.dialog().is_some() {
        let width = open.source[0];
        list.push(question_window(
            windows::SOURCE,
            "Open a profile",
            parent,
            width,
        ));
    }
    if about.origin().is_some() {
        let width = open.origin[0];
        list.push(question_window(
            windows::ORIGIN,
            "Doma build",
            parent,
            width,
        ));
    }
    if let Some(question) = about.question() {
        let words = about.words(question);
        let parent = parent_of(about, question);
        let parent = parent.as_deref();
        list.push(match &question.topic {
            Topic::Choosing(chooser) => ui::chooser_window(windows::QUESTION, chooser, parent),
            _ => {
                let width = look.size.message.width;
                question_window(windows::QUESTION, words.title, parent, width)
            }
        });
    }
    list
}

/// A question in front of its window, or a window of its own if there is none.
fn question_window(key: &str, title: &str, parent: Option<&str>, width: f32) -> WindowSpec {
    match parent {
        Some(parent) => WindowSpec::dialog(key, title, parent, width),
        None => {
            let mut spec = WindowSpec::new(key, title, width, 0.0).min_size(0.0, 0.0);
            spec.size = Extent::FitHeight(width);
            spec.resizable = false;
            spec
        }
    }
}

fn parent_of(about: &About, question: &Question) -> Option<String> {
    let Some(desktop) = about.desktop(question.key) else {
        let origin = about.origin().map(|_| windows::ORIGIN.into());
        return origin.or_else(|| about.dialog().map(|_| windows::SOURCE.into()));
    };
    let start = if desktop.preview.is_some() {
        windows::PREVIEW
    } else if desktop.review {
        windows::REVIEW
    } else if desktop.using.is_some() {
        windows::USE
    } else {
        return None;
    };
    Some(format!("{start}{}", desktop.key))
}

// About Doma

pub fn about_view(about: &About, beside: &Beside, cx: &ViewCx) -> View {
    let machine = beside.machine.clone().unwrap_or_default();
    let graphics = beside.machine.as_ref().map(Machine::graphics);
    let version = row([
        label("about.version", about.version()).rigid(),
        label("about.build-revision", about.revision()).soft(),
    ])
    .gap(8.0);
    let facts = [
        ("Version", version),
        (
            "Computer",
            label("about.computer", machine.computer(about.computer())),
        ),
        (
            "Graphics",
            label("about.graphics", graphics.unwrap_or_default()),
        ),
    ];
    let facts = facts.into_iter().flat_map(|(what, is)| [text(what), is]);

    // A name in bold, what it is now, and a button at the right. As long as nobody knows what it is, the name stands on
    // the line of the button.
    let look = cx.look();
    let is_known = !about.build().0.is_empty();
    let source = |name: &str, now: [View; 2], change: &str| {
        let name = text(name).strong();
        let words = match is_known {
            true => column([name, row(now).gap(0.0)]),
            false => column([name.height(look.size.control)])
                .min_height(2.0 * look.text(Type::Body).line),
        };
        row([words.grow(), button(change, "Change…")])
            .align(Align::Start)
            .gap(10.0)
    };
    let mut sources = Vec::new();
    if let Some(trouble) = about.trouble() {
        sources.push(
            row([
                ui::trouble("about.trouble", &plain(&trouble.text)).grow(),
                button(ids::TRY_AGAIN, "Try again"),
            ])
            .align(Align::Start)
            .gap(10.0)
            .margins(0.0, 0.0, 10.0, 0.0),
        );
    }
    let (build, from) = about.build();
    let comma = if from.is_empty() { "" } else { ", " };
    sources.push(source(
        "Doma build",
        [
            row([label("about.build", build), text(comma)])
                .gap(0.0)
                .rigid(),
            label("about.build-from", from.as_str())
                .cut_middle()
                .tooltip(from),
        ],
        ids::CHANGE_BUILD,
    ));
    sources.extend(about.newer(cx.now()).map(newer_view));
    if let Some(next) = about.next_build() {
        let words = label("about.next-build", next.text.as_str()).tooltip(next.text.as_str());
        let words = match next.failed {
            true => words.ink(Paint::No),
            false => words,
        };
        let mut parts = vec![words.grow()];
        if let Some(percent) = next.percent {
            parts.push(how_far("about.progress", percent).width(90.0));
        }
        if next.can_activate {
            parts.push(button(ids::ACTIVATE, "Activate"));
        }
        sources.push(
            row(parts)
                .gap(10.0)
                .min_height(23.0)
                .margins(8.0, 0.0, 0.0, 0.0),
        );
        sources.extend(
            next.restart
                .map(|restart| label("about.needs-restart", restart).wrapped()),
        );
    }
    sources.push(separator().margins(10.0, 0.0, 10.0, 0.0));
    let (message, revision) = about.profile();
    let revision_words = match revision.is_empty() {
        true => View::new(),
        false => row([text(", "), label("about.profile-revision", revision)])
            .gap(0.0)
            .rigid(),
    };
    sources.push(source(
        "System profile",
        [
            label("about.profile", message.as_str()).tooltip(message),
            revision_words,
        ],
        ids::CHANGE_PROFILE,
    ));

    let body = column([
        text("Doma").text(Type::Heading),
        text("Commit, push and share your desktop."),
        grid(
            [Track::Is(76.0.into()), Track::Share(1.0, 0.0.into())],
            facts,
        )
        .line_gap(2.0)
        // The title of the box takes 7 more.
        .margins(12.0, 0.0, 13.0, 0.0),
        group("about.sources", "Sources", sources),
        spacer(),
        buttons([
            button(ids::OPEN, "Open someone’s desktop…"),
            button(ids::SHARE, "Share…"),
        ])
        .margins(12.0, 0.0, 0.0, 0.0),
    ])
    .grow();
    row([icon("doma", 64.0).align_self(Align::Start).rigid(), body])
        .align(Align::Stretch)
        .gap(16.0)
        .paddings(14.0, 12.0, 12.0, 14.0)
        .min_height(cx.look().size.open.about[1])
        .id(ids::ABOUT_WINDOW)
        .name("About Doma")
        .accepts(&[FILES])
}

/// What is new, and what can be done about it.
fn newer_view(newer: Newer) -> View {
    let mut all = Vec::new();
    if newer.others {
        all.push(button(ids::VERSIONS, "Other versions…").with_menu());
    }
    if newer.check {
        all.push(button(ids::CHECK, "Check now"));
    }
    if newer.update {
        all.push(button(ids::UPDATE, "Update"));
    }
    if let Some(can) = newer.stop {
        all.push(button(ids::STOP, "Stop").enabled(can));
    }
    let mut parts = vec![
        label("about.newer", newer.title).wrapped(),
        label("about.newer-text", newer.text)
            .wrapped()
            .busy(newer.busy),
    ];
    if let Some(percent) = newer.percent {
        parts.push(how_far("about.getting", percent).margins(6.0, 0.0, 0.0, 0.0));
    }
    if !all.is_empty() {
        parts.push(buttons(all).margins(8.0, 0.0, 0.0, 0.0));
    }
    column(parts).margins(8.0, 0.0, 0.0, 0.0)
}

// Doma build

pub fn radio_of(source: Source) -> &'static str {
    match source {
        Source::Releases => ids::OFFICIAL,
        Source::Branch => ids::MAIN,
        Source::ForkReleases => ids::FORK,
        Source::ForkBranch => ids::FORK_MAIN,
        Source::Folder => ids::FOLDER,
    }
}

pub fn origin_view(about: &About, dialog: &OriginDialog) -> View {
    let source = dialog.source;
    let own = doma_profile::repository_name(doma_profile::OFFICIAL_REPOSITORY);
    let sources = [
        (
            Source::Releases,
            "Official releases".into(),
            format!("Finished versions from {own}."),
        ),
        (
            Source::Branch,
            about.branch_words(Source::Branch),
            "The newest changes, before they are released. Less tested.".into(),
        ),
        (
            Source::ForkReleases,
            "Fork releases".into(),
            "Finished versions from somebody else’s repository.".into(),
        ),
        (
            Source::ForkBranch,
            about.branch_words(Source::ForkBranch),
            "The newest changes from somebody else’s repository.".into(),
        ),
        (
            Source::Folder,
            "Folder".into(),
            "Source on this computer. It is compiled here.".into(),
        ),
    ];
    let sources = sources.map(|(one, name, about): (Source, String, String)| {
        column([
            radio(radio_of(one), name, source == one),
            note(about).margins(0.0, 0.0, 0.0, 19.0),
        ])
    });

    // All fields keep their places. Those that the choice doesn't need are off.
    let has_branch = matches!(source, Source::Branch | Source::ForkBranch);
    let (branches, chosen) = about.branches(source);
    let branch = match source {
        Source::ForkBranch => ids::THEIR_BRANCH,
        _ => ids::BRANCH,
    };
    let branch = match has_branch {
        true => drop_down(branch, Some(chosen), branches),
        false => drop_down(branch, None, Vec::<String>::new()).disabled(true),
    };
    let fields = form([
        line(
            "Repository:",
            text_field(ids::REPOSITORY, dialog.repository.as_str())
                .name("Repository")
                .hint("owner/name")
                .tells_leave()
                .enabled(source.is_fork())
                .grow(),
        ),
        line("Branch:", branch.name("Branch").grow()),
        line(
            "Folder:",
            row([
                text_field(ids::FOLDER_PATH, dialog.folder.as_str())
                    .name("Folder")
                    .enabled(source == Source::Folder)
                    .grow(),
                button(ids::FOLDER_BROWSE, "Browse…").enabled(source == Source::Folder),
            ])
            .gap(6.0)
            .grow(),
        ),
    ]);

    let mut remarks = Vec::new();
    if let Some(remark) = about.remark() {
        let words = match remark.trouble {
            true => ui::trouble("origin.status", &remark.text),
            false => label("origin.status", remark.text).wrapped(),
        };
        remarks.push(words.busy(remark.busy));
    }
    if source.is_fork() {
        remarks.push(paragraph(
            "Only choose somebody you trust. They decide what runs here.",
        ));
    }
    let state = match &dialog.step {
        OriginStep::Choosing => "Nothing is installed yet.",
        OriginStep::Waiting => "Looking for the newest one",
        OriginStep::Working if source == Source::Folder => "Reading it",
        OriginStep::Working => "Changing your profile",
        OriginStep::Failed(failure) => {
            remarks.push(ui::trouble("origin.trouble", &plain(&failure.text)));
            "Nothing is installed yet."
        }
    };
    let busy = matches!(dialog.step, OriginStep::Waiting | OriginStep::Working);
    let title = "Where does Doma come from?";
    doma_toolkit::dialog(
        "doma",
        [
            text(title).margins(0.0, 0.0, 10.0, 0.0),
            radios("origin.sources", title, sources).gap(6.0),
            fields.margins(14.0, 0.0, 8.0, 0.0),
            column(remarks).min_height(32.0),
        ],
        [
            label("origin.state", state).soft().busy(busy).grow(),
            button(ids::USE_ORIGIN, "Use this source")
                .enabled(about.can_use_source())
                .when(!about.is_typing(), View::on_return),
            button(ids::ORIGIN_CANCEL, "Cancel").on_escape(),
        ],
    )
    .name(title)
}

// Open a profile

pub fn source_view(dialog: &SourceDialog) -> View {
    let below = match &dialog.step {
        SourceStep::Typing => note("Trying it means trusting its author."),
        SourceStep::Reading => label("source.status", "Reading it").soft().busy(true),
        SourceStep::Failed(failure) => ui::trouble("source.trouble", &plain(&failure.text)),
        SourceStep::Which { computers, chosen } => {
            let which = computers.iter().map(|name| {
                radio(
                    format!("{}{name}", ids::COMPUTER),
                    plain(name),
                    chosen.as_ref() == Some(name),
                )
            });
            column([
                text("It holds several computers. Which one do you want?"),
                radios("source.computers", "Which computer", which).margins(4.0, 0.0, 0.0, 0.0),
            ])
        }
    };
    let words = "A link, a repository, a folder, a bundle or a single file. Opening one never runs anything.";
    let above = row([
        icon("share", 32.0).rigid(),
        paragraph(words).align_self(Align::Center).grow(),
    ])
    .align(Align::Start)
    .gap(14.0);
    let field = text_field(ids::ADDRESS, dialog.address.as_str())
        .name("Address")
        .first_focus()
        .grow();
    column([
        above,
        row([
            text("Address:").width(56.0).rigid(),
            column([field, below.margins(6.0, 0.0, 0.0, 0.0)]).grow(),
        ])
        .align(Align::Start)
        .margins(14.0, 0.0, 0.0, 0.0),
        spacer(),
        buttons([
            // The review comes next, and nothing starts before that.
            button(ids::GO, "Try").on_return().enabled(dialog.can_go()),
            button(ids::CANCEL, "Cancel").on_escape(),
            button(ids::BROWSE, "Browse…"),
        ])
        .margins(14.0, 0.0, 0.0, 0.0),
    ])
    .paddings(14.0, 12.0, 12.0, 12.0)
    .min_height(165.0)
    .id(ids::SOURCE_WINDOW)
    .name("Where is it?")
    .accepts(&[FILES])
}

// How it differs

fn line_icon(icon: &LineIcon) -> &str {
    use LineIcon as I;
    match icon {
        I::App(name) => app_icon(name),
        I::Shortcut => "shortcuts",
        I::Service => "services",
        I::Picture => "image",
        I::Folder => "folder",
        I::File => "file",
        I::Doma => "doma",
        I::Other => "settings",
    }
}

fn lines_view(id: &str, lines: &[Line], at: Option<usize>, cx: &ViewCx) -> View {
    let look = cx.look();
    let sizes = &look.size;
    // What is left for the words of a warning: without the edges of the window, the scroll bar, and the sign.
    let around = 2.0 * (12.0 + 2.0 + 5.0) + sizes.scroll.width + sizes.icon_small + 6.0;
    let room = cx.window_size().0 - around;
    let folded = |words: &str| fold(words, room, look.text(Type::Body).size);
    let heights = lines.iter().map(|line| match line {
        Line::Heading(_) => 22.0,
        Line::Sensitive { text, .. } => ui::remark_height(1 + folded(text).len()),
        _ => sizes.row,
    });
    let plain_row = |icon_name: &str, words: &str, detail: &str| {
        row([named(icon_name, words, false).grow(), text(detail).rigid()])
            .gap(8.0)
            .paddings(0.0, 5.0, 0.0, 2.0)
            .name(words)
            // Its end is cut off.
            .when(folded(words).len() > 1, |row| row.tooltip(words))
    };
    let list = ui::TallList {
        id,
        name: "How it differs from yours",
        heights: heights.collect(),
        at,
    };
    let list = list.show(cx, |n| {
        let view = match &lines[n] {
            Line::Heading(words) => row([text(*words).strong()])
                .align(Align::Center)
                .paddings(2.0, 5.0, 0.0, 5.0)
                .name(*words)
                .role(Kit::Heading),
            Line::Sensitive {
                text: words,
                meaning,
            } => {
                let lines = folded(words).into_iter().map(text);
                ui::remark("warning", lines.chain([text(*meaning).soft()]), None)
                    .surface(Part::Warning)
                    .name(words.as_str())
                    .value("sensitive")
            }
            Line::Difference { text, icon } => plain_row(line_icon(icon), text, ""),
            Line::File { name, detail, acts } => {
                let picture = match acts {
                    true => "warning",
                    false => doma_share::view::file_icon(name),
                };
                plain_row(picture, name, detail).role(Role::File)
            }
            Line::Missing(words) => plain_row("info", words, ""),
            Line::Gone(path) => plain_row("warning", path, "Take the entry out in Explorer"),
            Line::Same => plain_row("info", "It is the same as yours.", ""),
        };
        view.id(format!("{id}.{n}"))
    });
    list.surface(Part::Sunk)
}

pub fn review_view(about: &About, desktop: &Desktop, beside: &Beside, cx: &ViewCx) -> View {
    let opened = &desktop.opened;
    let lines = lines(opened, For::Try);
    let shown = beside.pictures.get(&desktop.key);
    let sign = |name: &str| {
        row([icon(name, 32.0)])
            .justify(Justify::Center)
            .size(144.0, 90.0)
    };
    let picture = match (&desktop.picture, shown) {
        (Load::Ready(()), Some(picture)) => image(picture.clone(), Fit::Fill)
            .id("review.picture")
            .name("Its wallpaper")
            .size(144.0, 90.0),
        // Without a picture of its own, a setup has Doma's.
        (Load::Ready(()), None) => sign("doma"),
        (Load::Loading, _) => View::new().size(144.0, 90.0),
        (Load::Failed(_), _) => sign("image"),
    };
    let from = plain(&match opened.source.starts_with(['/', '~']) {
        true => {
            let path = doma_share::service::shorten(&opened.source);
            doma_share::words::place(&path).to_string()
        }
        false => address(&opened.source),
    });
    let revision = opened
        .revision
        .as_deref()
        .map(short_revision)
        .unwrap_or_default();
    let revision = match revision.is_empty() {
        true => View::new(),
        false => text(format!(", {}", plain(revision))).rigid(),
    };
    let mut facts = vec![
        text("From:"),
        row([
            label("review.source", from.as_str())
                .cut_middle()
                .tooltip(from),
            revision,
        ])
        .gap(0.0),
    ];
    if about.has_two_builds(desktop) {
        let theirs = format!("Its own build, {}", build_words(&desktop.made_with));
        let mine = about.my_build().map(build_words).unwrap_or_default();
        let on = desktop.on;
        facts.push(text("Run it on:").align_self(Align::Start));
        facts.push(radios(
            "review.build",
            "Run it on",
            [
                radio(ids::THEIRS, theirs, on == Build::Theirs).disabled(desktop.changing),
                radio(ids::MINE, format!("Your build, {mine}"), on == Build::Mine)
                    .disabled(desktop.changing),
            ],
        ));
    } else {
        facts.push(text("Made with:"));
        facts.push(label("review.build", build_words(&opened.build)));
    }
    let name = label("review.name", plain(&opened.name)).text(Type::Heading);
    let facts = column([
        name,
        grid(
            [Track::Is(76.0.into()), Track::Share(1.0, 0.0.into())],
            facts,
        )
        .line_gap(2.0)
        .margins(8.0, 0.0, 0.0, 0.0),
    ]);
    let below = match &desktop.trouble {
        Some(failure) => ui::trouble("review.trouble", &plain(&failure.text)),
        None if desktop.changing => text("Putting it together with the other build").busy(true),
        None => {
            let trust = match &desktop.whose {
                Whose::Person(name) => format!("Trying it means trusting {name}."),
                _ => "Trying it means trusting its author.".into(),
            };
            paragraph(format!("{trust} {}", about.what_it_can_read()))
        }
    };
    let at = beside.at.get(&(desktop.key, false)).copied();
    column([
        row([picture.surface(Part::Picture).rigid(), facts.grow()])
            .align(Align::Start)
            .gap(14.0)
            .rigid(),
        lines_view(ids::LINES, &lines, at, cx),
        below.rigid(),
        buttons([
            button(ids::TRY, "Try")
                .on_return()
                .enabled(!desktop.changing),
            button(ids::USE, "Use on This Machine…").enabled(!desktop.changing),
            button(ids::SAVE_AS, "Save Profile As…"),
        ]),
    ])
    .gap(10.0)
    .padding(12.0)
}

// Use on This Machine

/// The page of a wizard that has only this one.
pub fn use_view(
    desktop: &Desktop,
    using: &Using,
    this: Option<&str>,
    beside: &Beside,
    cx: &ViewCx,
) -> View {
    let whose = &desktop.whose;
    let lines = lines(&desktop.opened, For::Use);
    let at = beside.at.get(&(desktop.key, true)).copied();
    let asking = matches!(using.state, UseState::Reviewing | UseState::Failed(_));
    let (title, more) = match &using.state {
        UseState::Done { needs_restart } => (
            format!("{} is yours now.", capital(&whose.setup())),
            match needs_restart {
                true => {
                    "It is one change that you can commit or undo. A part of it starts with the next restart."
                }
                false => "It is one change that you can commit or undo.",
            },
        ),
        _ => (
            format!("This makes {} your own.", whose.setup()),
            "Your files, hardware settings and passwords stay. The version you have now stays in History.",
        ),
    };
    let mut page = vec![lines_view(ids::USE_LINES, &lines, at, cx)];
    if !using.computers.is_empty() && !matches!(using.state, UseState::Done { .. }) {
        let boxes = using.computers.iter().map(|name| {
            let words = match this == Some(name) {
                true => format!("{} (this one)", plain(name)),
                false => plain(name),
            };
            let id = format!("{}{name}", ids::USE_COMPUTER);
            check_box(id, words, using.chosen.contains(name)).disabled(!asking)
        });
        let words = "All of them share one list of versions, so the others get its versions of their apps, too.";
        let boxes = [column(boxes), note(words).margins(6.0, 0.0, 0.0, 0.0)];
        page.push(group("use.computers", "On which computers?", boxes).margins(8.0, 0.0, 0.0, 0.0));
    }
    match &using.state {
        UseState::Working(job) => {
            let words = job
                .as_ref()
                .map(|j| plain(&j.text))
                .filter(|t| !t.is_empty())
                .unwrap_or_else(|| "Getting ready".into());
            let waiting = job.as_ref().is_some_and(|j| j.state == JobState::Waiting);
            page.push(label("use.status", words).busy(!waiting));
            let percent = job.as_ref().and_then(|j| j.percent);
            page.extend(percent.map(|percent| how_far("use.progress", percent)));
        }
        UseState::Failed(failure) => {
            page.push(ui::trouble("use.trouble", &plain(&failure.text)));
        }
        _ => {}
    }
    let last = match &using.state {
        UseState::Done { .. } => vec![
            button(ids::USE_CHANGES, "Your changes"),
            button(ids::USE_CANCEL, "Close").on_return().on_escape(),
        ],
        UseState::Working(_) => vec![button(ids::USE_CANCEL, "Close").on_escape()],
        _ => vec![
            button(ids::USE_NOW, "Use on This Machine").enabled(using.can_confirm()),
            // The answer that does no harm is the one that `Return` gives.
            button(ids::USE_CANCEL, "Cancel").on_escape().on_return(),
        ],
    };
    wizard(banner("share", title, more), column(page).gap(8.0), last)
}

fn capital(words: &str) -> String {
    let mut letters = words.chars();
    let first = letters.next().into_iter().flat_map(char::to_uppercase);
    first.chain(letters).collect()
}

// The preview

pub fn preview_view(desktop: &Desktop, preview: &Preview, beside: &Beside, cx: &ViewCx) -> View {
    let whose = desktop.whose.desktop();
    let viewer = beside.viewers.get(&desktop.key);
    let ready = preview.state != PreviewState::Unknown;
    let tools = tool_bar([
        tool(ids::PREVIEW_SAVE_AS, "save")
            .words("Save Profile As…")
            .enabled(ready),
        tool(ids::PREVIEW_USE, "computer")
            .words("Use on This Machine…")
            .enabled(ready),
    ])
    .name("Preview");
    // Once the way out was taken, the words say how to get in again.
    let keys = match &preview.state {
        PreviewState::Running(_) if viewer.is_some_and(Viewer::has_the_keys) => {
            "Every key goes to the preview. To get out, press Ctrl+Alt or click outside."
        }
        PreviewState::Running(_) => "Click into the preview, and every key goes there.",
        _ => "",
    };
    let status = status_bar([label(ids::PREVIEW_KEYS, keys)]);

    let message = |words: View, more: Option<View>| {
        column(std::iter::once(words).chain(more))
            .justify(Justify::Center)
            .align(Align::Center)
            .gap(12.0)
            .padding(40.0)
            .grow()
    };
    let stopped = |what: &str, more: String| {
        let close = button(ids::PREVIEW_CLOSE, "Close");
        problem("preview.status", what, more, close)
    };
    let content = match (&preview.state, viewer) {
        (PreviewState::Starting { text, percent }, _) => message(
            label("preview.status", text.as_str()).busy(true),
            percent.map(|p| how_far("preview.progress", p).width(220.0)),
        ),
        (PreviewState::Running(_), Some(viewer)) => {
            let sizes = &cx.look().size;
            let edges = 2.0 * SUNK;
            let bars = sizes.tool.bar + sizes.list.status;
            viewer.view(ids::PREVIEW_SCREEN, &whose, (edges, bars + edges), cx)
        }
        (PreviewState::Running(_), None) => message(
            label("preview.status", "It runs in a window of its own."),
            None,
        ),
        (PreviewState::Stopped(failure), _) => {
            let more = "Files you made in it are still there.";
            let more = format!("{} {more}", plain(&failure.text));
            stopped("The preview has stopped", more)
        }
        (PreviewState::Ended, _) => stopped("The preview has ended", String::new()),
        (PreviewState::Unknown, _) => message(
            label("preview.status", "Waiting for Doma’s service to come back").busy(true),
            None,
        ),
    };
    let content = row([content])
        .align(Align::Stretch)
        .surface(Part::Sunk)
        .grow();
    column([tools, content, status])
}

// Questions

pub fn question_view(about: &About, question: &Question, cx: &ViewCx) -> View {
    if let Topic::Choosing(chooser) = &question.topic {
        return ui::chooser_view(chooser, cx);
    }
    let words = about.words(question);
    let all = words.buttons.iter().map(|b| {
        button(format!("{}{}", ids::ALERT, b.id), b.text)
            .enabled(b.enabled)
            .when(b.default, |view| view.on_return().first_focus())
            // The one that changes nothing.
            .when(["cancel", "stay", "ok"].contains(&b.id), View::on_escape)
    });
    let mut rows = Vec::new();
    if let Topic::Files {
        list: Load::Ready(files),
        taking,
        ..
    } = &question.topic
        && files.len() > 1
    {
        rows.extend(files.iter().map(|(file, take)| {
            row([
                check_box(
                    format!("{}{}", ids::TAKE, file.path),
                    plain(doma_share::words::place(&file.path)),
                    *take,
                )
                .disabled(*taking)
                .grow(),
                // In the type of the check box, so that the words of both stand on one line.
                text(size(file.size)).text(Type::Control),
            ])
            .height(cx.look().size.row)
            .paddings(0.0, 5.0, 0.0, 3.0)
        }));
    }
    if rows.is_empty() && words.trouble.is_none() {
        return alert("alert", words.icon, words.text, words.more.as_str(), all);
    }
    let mut parts = vec![paragraph(words.text.as_str())];
    if !rows.is_empty() {
        // Eight rows show, and the rest scrolls.
        let height = rows.len().min(8) as f32 * cx.look().size.row + 2.0 * SUNK;
        parts.push(
            scroll("alert.files", column(rows))
                .surface(Part::Sunk)
                .height(height),
        );
    }
    parts.push(paragraph(words.more.as_str()));
    parts.extend(
        words
            .trouble
            .as_deref()
            .map(|trouble| ui::trouble("alert.trouble", trouble)),
    );
    doma_toolkit::dialog(words.icon, [column(parts).gap(8.0)], all).role(Kit::AlertDialog)
}
