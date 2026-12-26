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
use doma_share::ui::{self, foot};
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

/// From 0 to 100.
#[track_caller]
fn how_far(id: &str, percent: u8) -> View {
    progress(id, "How far it is", f64::from(percent) / 100.0)
}

/// The bar on top of a preview, and the line between it and the picture. The stripes of the window's frame go on in it, without
/// a border in between, and so does the light line on top of them.
#[derive(Debug, PartialEq)]
struct Bar;

impl Control for Bar {
    fn lay(&self, _: &View, _: &Look) -> Lay {
        Lay {
            flow: Some(Flow::Row),
            align: Some(Align::Center),
            shrink: Some(0.0),
            ..Lay::default()
        }
    }

    fn draw(&self, cx: &mut DrawCx) {
        let mut stripes = cx.look.surface(Part::FramePreview, State::Rest).clone();
        stripes.shadow.clear();
        stripes.ring.clear();
        stripes.border = Default::default();
        stripes.outer = Default::default();
        let light = stripes.inner.top;
        stripes.inner = Default::default();
        stripes.inner.top = light;
        stripes.radius = 0.0;
        let mut ops = Vec::new();
        surface(&stripes, cx.rect(), cx.scale(), &mut ops);
        // The top of the well that the picture lies in. The compositor draws its sides, in the frame.
        let line = px(cx.look.size.window.well, cx.scale());
        let below = cx.rect().inset_by(0, cx.rect().height - line, 0, 0);
        if let Some(color) = cx.look.surface(Part::WellPreview, State::Rest).border.top {
            ops.push(Op::Fill { rect: below, color });
        }
        for op in ops {
            cx.push(op);
        }
    }
}

fn framed(look: &Look) -> f32 {
    let window = &look.size.window;
    2.0 * (window.border + window.frame + window.well)
}

pub fn all_windows(about: &About) -> Vec<WindowSpec> {
    let look = Look::built_in();
    let open = &look.size.open;
    let mut list = Vec::new();
    if about.is_about_open() {
        list.push(
            WindowSpec::framed(windows::ABOUT, "About Doma", open.about).min_size(430.0, 440.0),
        );
    }
    for desktop in about.desktops() {
        let key = desktop.key;
        let title = desktop.whose.desktop();
        if desktop.review {
            let spec =
                WindowSpec::framed(format!("{}{key}", windows::REVIEW), &title, [560.0, 480.0]);
            list.push(spec.min_size(500.0, 320.0));
        }
        if desktop.preview.is_some() {
            // The frame with stripes: on top it is only a line, because the bar is in the window.
            let (window, stripes) = (&look.size.window, look.size.preview.frame);
            let side = window.border + stripes + window.well;
            let spec = WindowSpec::new(
                format!("{}{key}", windows::PREVIEW),
                &title,
                open.preview[0] - 2.0 * side,
                open.preview[1] - window.border - side,
            );
            // Not `temporary` as well: that would take the place of the frame with stripes, whose tab is hatched, too.
            list.push(spec.min_size(640.0, 400.0));
        }
        if desktop.using.is_some() {
            let key = format!("{}{key}", windows::USE);
            let spec = WindowSpec::framed(key, "Use on This Machine", [520.0, 470.0]);
            list.push(spec.min_size(460.0, 320.0));
        }
    }
    let parent = about.is_about_open().then_some(windows::ABOUT);
    if about.dialog().is_some() {
        let width = open.source[0] - framed(look);
        list.push(question_window(
            windows::SOURCE,
            "Open a profile",
            parent,
            width,
        ));
    }
    if about.origin().is_some() {
        let width = open.origin[0] - framed(look);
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
        let mut spec = match &question.topic {
            Topic::Choosing(chooser) => {
                let mut spec = question_window(
                    windows::QUESTION,
                    &chooser.title,
                    parent.as_deref(),
                    ui::CHOOSER.0,
                );
                spec.size = Extent::Fixed(ui::CHOOSER.0, ui::CHOOSER.1);
                spec.resizable = true;
                spec
            }
            _ => {
                let width = look.size.alert.width - framed(look);
                question_window(windows::QUESTION, words.title, parent.as_deref(), width)
            }
        };
        spec.min_size = (0.0, 0.0);
        list.push(spec);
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
    let look = cx.look();
    let soft = |words: &str| text(words).soft();
    let machine = beside.machine.clone().unwrap_or_default();
    let mono = |id: &str, words: String| label(id, words).soft().text(Type::Mono).rigid();
    let version = row([
        label("about.version", about.version()).text(Type::Number),
        mono("about.build-revision", about.revision()),
    ]);
    let facts = [
        (
            "Computer",
            "about.computer",
            machine.computer(about.computer()),
        ),
        (
            "Graphics",
            "about.graphics",
            beside
                .machine
                .as_ref()
                .map(Machine::graphics)
                .unwrap_or_default(),
        ),
    ];
    let facts = facts.into_iter().flat_map(|(name, id, value)| {
        [soft(name).text_right(), label(id, value).text(Type::Number)]
    });
    let facts = [soft("Version").text_right(), version.gap(10.0)]
        .into_iter()
        .chain(facts);

    let source = |name: &str, words: [View; 2], change: &str| {
        row([
            column([text(name).strong(), row(words).gap(10.0)]).grow(),
            button(change, "Change…"),
        ])
        .gap(10.0)
        .min_height(36.0)
    };
    let mut sources = Vec::new();
    if let Some(trouble) = about.trouble() {
        sources.push(
            row([
                ui::trouble("about.trouble", &plain(&trouble.text)).grow(),
                button(ids::TRY_AGAIN, "Try again"),
            ])
            .gap(10.0)
            .paddings(0.0, 0.0, 8.0, 0.0),
        );
    }
    let (build, from) = about.build();
    sources.push(source(
        "Doma build",
        [
            label("about.build", build).soft().rigid(),
            label("about.build-from", from.as_str())
                .soft()
                .text(Type::Mono)
                .tooltip(from)
                .grow(),
        ],
        ids::CHANGE_BUILD,
    ));
    sources.extend(about.newer(cx.now()).map(newer_view));
    if let Some(next) = about.next_build() {
        let words = label("about.next-build", next.text.as_str()).tooltip(next.text.as_str());
        let words = match (next.failed, next.can_activate) {
            (true, _) => words.ink(Paint::No),
            (_, true) => words.ink(Paint::Yes),
            _ => words.soft(),
        };
        let mut parts = vec![words.grow()];
        if let Some(percent) = next.percent {
            parts.push(how_far("about.progress", percent).width(74.0));
        }
        if next.can_activate {
            parts.push(button(ids::ACTIVATE, "Activate"));
        }
        sources.push(row(parts).gap(10.0).min_height(26.0));
        sources.extend(
            next.restart
                .map(|restart| label("about.needs-restart", restart).soft().wrapped()),
        );
    }
    sources.push(separator().margins(8.0, 0.0, 8.0, 0.0));
    let (message, revision) = about.profile();
    sources.push(source(
        "System profile",
        [
            label("about.profile", message).soft(),
            mono("about.profile-revision", revision),
        ],
        ids::CHANGE_PROFILE,
    ));

    let sizes = &look.size.alert;
    let side = View::new()
        .surface(Part::AlertStrip)
        .width(sizes.strip_wide)
        .rigid();
    let body = column([
        column([
            text("Doma").text(Type::About),
            soft("Commit, push and share your desktop."),
        ]),
        grid([Track::Fit, Track::Share(1.0, 0.0.into())], facts)
            .gap(12.0)
            .line_gap(3.0),
        group("about.sources", "Sources", sources),
        spacer(),
        foot(
            look,
            View::new(),
            [
                button(ids::OPEN, "Open someone’s desktop…"),
                button(ids::SHARE, "Share…"),
            ],
        ),
    ])
    .gap(12.0)
    .paddings(18.0, 16.0, 14.0, 34.0)
    .grow();
    stack([
        row([side, body]).align(Align::Stretch),
        icon("doma", 64.0).at(16.0, sizes.icon_top),
    ])
    .id(ids::ABOUT_WINDOW)
    .name("About Doma")
    .accepts(&[FILES])
}

/// What is new, and what can be done about it.
fn newer_view(newer: Newer) -> View {
    let mut buttons = Vec::new();
    if newer.others {
        buttons.push(button(ids::VERSIONS, "Other versions…").with_menu());
    }
    buttons.push(spacer());
    if newer.check {
        buttons.push(button(ids::CHECK, "Check now"));
    }
    if newer.update {
        buttons.push(button(ids::UPDATE, "Update").on_return());
    }
    let mut parts = vec![
        label("about.newer", newer.title).strong().wrapped(),
        label("about.newer-text", newer.text)
            .soft()
            .wrapped()
            .busy(newer.busy),
    ];
    if buttons.len() > 1 {
        parts.push(row(buttons).gap(8.0).margins(9.0, 0.0, 0.0, 0.0));
    }
    column(parts).paddings(9.0, 0.0, 1.0, 0.0)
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

pub fn origin_view(about: &About, dialog: &OriginDialog, cx: &ViewCx) -> View {
    let look = cx.look();
    let inside = |view: View, top: f32, bottom: f32| view.paddings(top, 0.0, bottom, 21.0);
    let field = |id: &str, name: &str, value: &str| {
        text_field(id, value).name(name).text(Type::Mono).grow()
    };
    let named = |name: &str, view: View| [text(name).soft(), view];
    let branch = |id: &str| {
        let (branches, chosen) = about.branches(dialog.source);
        named(
            "Branch",
            drop_down(id, Some(chosen), branches).name("Branch"),
        )
    };
    let repository = || {
        let field = field(ids::REPOSITORY, "Repository", &dialog.repository);
        named("Repository", field.hint("owner/name").tells_leave())
    };
    let lines = |lines: Vec<View>| {
        let lines = grid(
            [Track::Is(78.0.into()), Track::Share(1.0, 0.0.into())],
            lines,
        );
        inside(lines.gap(8.0).line_gap(7.0).align(Align::Center), 8.0, 3.0)
    };
    let one = |source, name: String, note: &str| {
        let chosen = dialog.source == source;
        let mut parts = vec![
            radio(radio_of(source), RichText::new().strong(&name), chosen),
            inside(paragraph(note).soft(), 1.0, 0.0),
        ];
        if chosen {
            parts.extend(match source {
                Source::Releases => None,
                Source::Branch => Some(lines(branch(ids::BRANCH).into())),
                Source::ForkReleases => Some(lines(repository().into())),
                Source::ForkBranch => {
                    let both = repository().into_iter().chain(branch(ids::THEIR_BRANCH));
                    Some(lines(both.collect()))
                }
                Source::Folder => {
                    let field = field(ids::FOLDER_PATH, "Folder", &dialog.folder);
                    let browse = button(ids::FOLDER_BROWSE, "Browse…");
                    Some(inside(row([field, browse]).gap(8.0), 8.0, 3.0))
                }
            });
            if let Some(remark) = about.remark() {
                let words = match remark.trouble {
                    true => ui::trouble("origin.status", &remark.text),
                    false => label("origin.status", remark.text).soft().wrapped(),
                };
                parts.push(inside(words.busy(remark.busy), 4.0, 0.0));
            }
            if source.is_fork() {
                let trust = "Only choose somebody you trust. They decide what runs here.";
                parts.push(inside(paragraph(trust), 4.0, 0.0));
            }
        }
        column(parts).paddings(0.0, 0.0, 9.0, 0.0)
    };
    let own = doma_profile::repository_name(doma_profile::OFFICIAL_REPOSITORY);
    let sources = [
        one(
            Source::Releases,
            "Official releases".into(),
            &format!("Finished versions from {own}."),
        ),
        one(
            Source::Branch,
            about.branch_words(Source::Branch),
            "The newest changes, before they are released. Less tested.",
        ),
        one(
            Source::ForkReleases,
            "Fork releases".into(),
            "Finished versions from somebody else’s repository.",
        ),
        one(
            Source::ForkBranch,
            about.branch_words(Source::ForkBranch),
            "The newest changes from somebody else’s repository.",
        ),
        one(
            Source::Folder,
            "Folder".into(),
            "Source on this computer. It is compiled here.",
        ),
    ];
    let title = "Where does Doma come from?";
    let mut parts = vec![
        text(title).text(Type::Lead),
        radios("origin.sources", title, sources).margins(9.0, 0.0, 0.0, 0.0),
    ];
    let state = match &dialog.step {
        OriginStep::Choosing => "Nothing is installed yet.",
        OriginStep::Waiting => "Looking for the newest one",
        OriginStep::Working if dialog.source == Source::Folder => "Reading it",
        OriginStep::Working => "Changing your profile",
        OriginStep::Failed(failure) => {
            parts.push(ui::trouble("origin.trouble", &plain(&failure.text)));
            "Nothing is installed yet."
        }
    };
    let busy = matches!(dialog.step, OriginStep::Waiting | OriginStep::Working);
    dialog_in(
        look.size.open.origin[1],
        "doma",
        [column(parts)],
        [
            label("origin.state", state).soft().busy(busy).grow(),
            button(ids::ORIGIN_CANCEL, "Cancel").on_escape(),
            button(ids::USE_ORIGIN, "Use this source")
                .enabled(about.can_use_source())
                .when(!about.is_typing(), View::on_return),
        ],
        look,
    )
    .name(title)
}

// Open a profile

pub fn source_view(dialog: &SourceDialog, cx: &ViewCx) -> View {
    let look = cx.look();
    let title = "Where is it?";
    let words = "A link, a repository, a folder, a bundle or a single file. Opening one never runs anything.";
    let mut parts = vec![
        text(title).strong(),
        paragraph(words).soft().margins(5.0, 0.0, 9.0, 0.0),
        row([
            text_field(ids::ADDRESS, dialog.address.as_str())
                .name("Address")
                .text(Type::Mono)
                .first_focus()
                .grow(),
            button(ids::BROWSE, "Browse…"),
        ])
        .gap(8.0),
    ];
    let below = match &dialog.step {
        SourceStep::Typing => paragraph("Trying it means trusting its author.").soft(),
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
                radios("source.computers", "Which computer", which),
            ])
            .gap(2.0)
        }
    };
    parts.push(below.margins(9.0, 0.0, 0.0, 0.0));
    dialog_in(
        look.size.open.source[1],
        "toml",
        [column(parts)],
        [
            button(ids::CANCEL, "Cancel").on_escape(),
            // The review comes next, and nothing starts before that.
            button(ids::GO, "Try").on_return().enabled(dialog.can_go()),
        ],
        look,
    )
    .id(ids::SOURCE_WINDOW)
    .name(title)
    .accepts(&[FILES])
}

/// A question in a window that is at least this high, with its frame.
fn dialog_in(
    height: f32,
    icon: &str,
    content: impl IntoIterator<Item = View>,
    foot: impl IntoIterator<Item = View>,
    look: &Look,
) -> View {
    dialog(icon, content, foot).min_height(height - framed(look))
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
    let around = 2.0 * (12.0 + 1.0 + 9.0) + sizes.scroll.width + sizes.icon_medium + 9.0;
    let room = cx.window_size().0 - around;
    let strong = look.text(Type::Strong);
    let folded = |words: &str| fold(words, room, strong.size);
    let heights = lines.iter().map(|line| match line {
        Line::Heading(_) => 24.0,
        Line::Sensitive { text, .. } => 45.0 + strong.line * (folded(text).len() - 1) as f32,
        _ => 22.0,
    });
    let side = look.size.list.item_padding;
    let plain_row = |icon_name: &str, words: &str, detail: &str| {
        row([
            icon(icon_name, look.size.icon_small),
            text(words).grow(),
            text(detail).soft(),
        ])
        .gap(look.size.list.gap)
        .paddings(0.0, side, 0.0, side)
        .name(words)
        .tooltip(words)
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
                .align(Align::End)
                .paddings(0.0, side, 2.0, side)
                .name(*words)
                .role(Kit::Heading),
            Line::Sensitive {
                text: words,
                meaning,
            } => row([
                icon("warn", look.size.icon_medium),
                column(
                    folded(words)
                        .into_iter()
                        .map(|line| text(line).strong())
                        .chain([text(*meaning).soft()]),
                )
                .grow(),
            ])
            .gap(9.0)
            .paddings(0.0, 9.0, 0.0, 9.0)
            .name(words.as_str())
            .tooltip(words.as_str())
            .value("sensitive")
            .surface(Part::Warning),
            Line::Difference { text, icon } => plain_row(line_icon(icon), text, ""),
            Line::File { name, detail, acts } => {
                let picture = match acts {
                    true => "warn",
                    false => doma_share::view::file_icon(name),
                };
                plain_row(picture, name, detail).role(Role::File)
            }
            Line::Missing(words) => plain_row("info", words, ""),
            Line::Gone(path) => plain_row("warn", path, "Take the entry out in Explorer"),
            Line::Same => plain_row("info", "It is the same as yours.", ""),
        };
        view.id(format!("{id}.{n}"))
    });
    list.surface(Part::Sunk).margins(1.0, 1.0, 1.0, 1.0)
}

pub fn review_view(about: &About, desktop: &Desktop, beside: &Beside, cx: &ViewCx) -> View {
    let look = cx.look();
    let opened = &desktop.opened;
    let lines = lines(opened, For::Try);
    let shown = beside.pictures.get(&desktop.key);
    let picture = match (&desktop.picture, shown) {
        (Load::Ready(()), Some(picture)) => image(picture.clone(), Fit::Fill)
            .id("review.picture")
            .name("Its wallpaper")
            .size(144.0, 90.0),
        // Without a picture of its own, a setup has Doma's.
        (Load::Ready(()), None) => row([icon("doma", look.size.icon_desk)])
            .justify(Justify::Center)
            .size(144.0, 90.0),
        (Load::Loading, _) => View::new().size(144.0, 90.0),
        (Load::Failed(_), _) => row([icon("image", look.size.icon)])
            .justify(Justify::Center)
            .size(144.0, 90.0),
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
    let mut facts = vec![
        label("review.name", plain(&opened.name)).text(Type::Title),
        row([
            label("review.source", from).soft().cut_middle(),
            text(plain(revision)).soft().text(Type::Mono).rigid(),
        ])
        .gap(10.0),
    ];
    if about.has_two_builds(desktop) {
        let theirs = format!("On its own build, {}", build_words(&desktop.made_with));
        let mine = about.my_build().map(build_words).unwrap_or_default();
        facts.push(spacer());
        let on = desktop.on;
        facts.push(radios(
            "review.build",
            "Run it on",
            [
                radio(ids::THEIRS, theirs, on == Build::Theirs).disabled(desktop.changing),
                radio(ids::MINE, format!("On yours, {mine}"), on == Build::Mine)
                    .disabled(desktop.changing),
            ],
        ));
    } else {
        facts.push(
            label(
                "review.build",
                format!("Made with {}", build_words(&opened.build)),
            )
            .soft(),
        );
    }
    let below = match &desktop.trouble {
        Some(failure) => ui::trouble("review.trouble", &plain(&failure.text)),
        None if desktop.changing => text("Putting it together with the other build")
            .soft()
            .busy(true),
        None => {
            let trust = match &desktop.whose {
                Whose::Person(name) => format!("Trying it means trusting {name}."),
                _ => "Trying it means trusting its author.".into(),
            };
            paragraph(format!("{trust} {}", about.what_it_can_read())).soft()
        }
    };
    let at = beside.at.get(&(desktop.key, false)).copied();
    column([
        row([
            picture
                .surface(Part::Picture)
                .margins(1.0, 1.0, 1.0, 1.0)
                .rigid(),
            column(facts).gap(3.0).grow(),
        ])
        .align(Align::Stretch)
        .gap(14.0)
        .rigid(),
        lines_view(ids::LINES, &lines, at, cx),
        below.rigid(),
        foot(
            look,
            View::new(),
            [
                button(ids::SAVE_AS, "Save Profile As…"),
                button(ids::USE, "Use on This Machine…").enabled(!desktop.changing),
                button(ids::TRY, "Try")
                    .on_return()
                    .enabled(!desktop.changing),
            ],
        )
        .paddings(2.0, 12.0, 0.0, 0.0)
        .rigid(),
    ])
    .gap(10.0)
    .padding(12.0)
}

// Use on This Machine

pub fn use_view(
    desktop: &Desktop,
    using: &Using,
    this: Option<&str>,
    beside: &Beside,
    cx: &ViewCx,
) -> View {
    let look = cx.look();
    let whose = &desktop.whose;
    let lines = lines(&desktop.opened, For::Use);
    let at = beside.at.get(&(desktop.key, true)).copied();
    let asking = matches!(using.state, UseState::Reviewing | UseState::Failed(_));
    let title = match &using.state {
        UseState::Done { .. } => format!("{} is yours now.", capital(&whose.setup())),
        _ => format!("This makes {} your own.", whose.setup()),
    };
    let mut parts = vec![
        column([
            paragraph(title).strong(),
            paragraph(match &using.state {
                UseState::Done { needs_restart: true } => {
                    "It is one change that you can commit or undo. A part of it starts with the next restart."
                }
                UseState::Done { .. } => "It is one change that you can commit or undo.",
                _ => "Your files, hardware settings and passwords stay. The version you have now stays in History.",
            })
            .soft(),
        ])
        .gap(4.0)
        .rigid(),
        lines_view(ids::USE_LINES, &lines, at, cx),
    ];
    if !using.computers.is_empty() && !matches!(using.state, UseState::Done { .. }) {
        let mut rows = vec![text("On which computers?").strong()];
        rows.extend(using.computers.iter().map(|name| {
            let words = RichText::new().plain(&plain(name));
            let words = match this == Some(name) {
                true => words.soft("   This one"),
                false => words,
            };
            check_box(
                format!("{}{name}", ids::USE_COMPUTER),
                words,
                using.chosen.contains(name),
            )
            .disabled(!asking)
        }));
        rows.push(
            paragraph("All of them share one list of versions, so the others get its versions of their apps, too.")
                .soft()
                .small(),
        );
        parts.push(column(rows).gap(1.0).rigid());
    }
    let before = match &using.state {
        UseState::Working(job) => {
            let words = job
                .as_ref()
                .map(|j| plain(&j.text))
                .filter(|t| !t.is_empty());
            let waiting = job.as_ref().is_some_and(|j| j.state == JobState::Waiting);
            let words = label(
                "use.status",
                words.unwrap_or_else(|| "Getting ready".into()),
            )
            .busy(!waiting);
            let mut parts = vec![words.grow()];
            if let Some(percent) = job.as_ref().and_then(|j| j.percent) {
                parts.push(how_far("use.progress", percent).width(120.0));
            }
            row(parts).gap(10.0)
        }
        UseState::Failed(failure) => ui::trouble("use.trouble", &plain(&failure.text)),
        _ => View::new(),
    };
    let buttons = match &using.state {
        UseState::Done { .. } => vec![
            button(ids::USE_CHANGES, "Your changes"),
            button(ids::USE_CANCEL, "Close").on_return().on_escape(),
        ],
        UseState::Working(_) => vec![button(ids::USE_CANCEL, "Close").on_escape()],
        _ => vec![
            // The answer that does no harm is the one that `Return` gives.
            button(ids::USE_CANCEL, "Cancel").on_escape().on_return(),
            button(ids::USE_NOW, "Use on This Machine").enabled(using.can_confirm()),
        ],
    };
    parts.push(
        foot(look, before, buttons)
            .paddings(2.0, 12.0, 0.0, 0.0)
            .rigid(),
    );
    column(parts).gap(10.0).padding(12.0)
}

fn capital(words: &str) -> String {
    let mut letters = words.chars();
    let first = letters.next().into_iter().flat_map(char::to_uppercase);
    first.chain(letters).collect()
}

// The preview

pub fn preview_view(desktop: &Desktop, preview: &Preview, beside: &Beside, cx: &ViewCx) -> View {
    let look = cx.look();
    let whose = desktop.whose.desktop();
    let viewer = beside.viewers.get(&desktop.key);
    let inside = viewer.is_some_and(Viewer::has_the_keys);
    let light = |words: String| text(words).ink(Paint::SelectInk);
    let mut bar = vec![text("Preview").text(Type::Lead).ink(Paint::SelectInk)];
    match &preview.state {
        // The design has these words. Once the way out was taken, they say how to get in again.
        PreviewState::Running(_) if inside => {
            let words = format!("of {whose}. Every key goes to it. To get out, press");
            let way_out = [
                light(words),
                key_caps("Ctrl", ""),
                light("+".into()),
                key_caps("Alt", ""),
                light("or click outside.".into()),
            ];
            bar.push(row(way_out).gap(3.0).grow());
        }
        PreviewState::Running(_) => {
            bar.push(
                light(format!(
                    "of {whose}. Click into it, and every key goes there."
                ))
                .grow(),
            );
        }
        _ => bar.push(light(format!("of {whose}")).grow()),
    }
    let ready = preview.state != PreviewState::Unknown;
    bar.push(button(ids::PREVIEW_SAVE_AS, "Save Profile As…").enabled(ready));
    bar.push(button(ids::PREVIEW_USE, "Use on This Machine…").enabled(ready));
    let bar = View::of("preview.bar", Kit::Toolbar, Bar)
        .child(row(bar).gap(look.size.preview.gap).grow())
        .name("Preview")
        .paddings(0.0, 0.0, look.size.window.well, 0.0)
        .height(look.size.preview.bar + look.size.window.well);

    let message = |words: View, more: Option<View>| {
        column(std::iter::once(words).chain(more))
            .justify(Justify::Center)
            .align(Align::Center)
            .gap(12.0)
            .padding(40.0)
            .grow()
    };
    let content = match (&preview.state, viewer) {
        (PreviewState::Starting { text, percent }, _) => message(
            label("preview.status", text.as_str()).busy(true),
            percent.map(|p| how_far("preview.progress", p).width(220.0)),
        ),
        (PreviewState::Running(_), Some(viewer)) => {
            let above = look.size.preview.bar + look.size.window.well;
            viewer.view(ids::PREVIEW_SCREEN, &whose, above, cx)
        }
        (PreviewState::Running(_), None) => message(
            label("preview.status", "It runs in a window of its own."),
            None,
        ),
        (PreviewState::Stopped(failure), _) => problem(
            "preview.status",
            "The preview has stopped",
            format!(
                "{} Files you made in it are still there.",
                plain(&failure.text)
            ),
            button(ids::PREVIEW_CLOSE, "Close"),
        ),
        (PreviewState::Ended, _) => problem(
            "preview.status",
            "The preview has ended",
            "",
            button(ids::PREVIEW_CLOSE, "Close"),
        ),
        (PreviewState::Unknown, _) => message(
            label("preview.status", "Waiting for Doma’s service to come back").busy(true),
            None,
        ),
    };
    column([bar, content])
}

// Questions

pub fn question_view(about: &About, question: &Question, cx: &ViewCx) -> View {
    let look = cx.look();
    if let Topic::Choosing(chooser) = &question.topic {
        return ui::chooser_view(chooser, cx);
    }
    let words = about.words(question);
    let mut parts = vec![paragraph(words.text.as_str()).strong()];
    if let Topic::Files {
        list: Load::Ready(files),
        taking,
        ..
    } = &question.topic
        && files.len() > 1
    {
        let rows = files.iter().map(|(file, take)| {
            row([
                check_box(
                    format!("{}{}", ids::TAKE, file.path),
                    plain(doma_share::words::place(&file.path)),
                    *take,
                )
                .disabled(*taking)
                .grow(),
                text(size(file.size)).soft(),
            ])
            .paddings(0.0, 7.0, 0.0, 7.0)
        });
        // Six rows show, and the rest scrolls.
        let height = files.len().min(6) as f32 * look.size.check.row + 6.0;
        parts.push(
            scroll("alert.files", column(rows).paddings(2.0, 0.0, 2.0, 0.0))
                .surface(Part::Sunk)
                .margins(1.0, 1.0, 1.0, 1.0)
                .height(height),
        );
    }
    parts.push(paragraph(words.more.as_str()).soft());
    if let Some(trouble) = &words.trouble {
        parts.push(ui::trouble("alert.trouble", trouble));
    }
    let last = words.buttons.len().saturating_sub(1);
    let buttons = words.buttons.iter().enumerate().map(|(at, b)| {
        button(format!("{}{}", ids::ALERT, b.id), b.text)
            .enabled(b.enabled)
            .when(b.default, View::on_return)
            // The first button is the one that changes nothing.
            .when(
                at == 0 && last > 0 && ["cancel", "stay"].contains(&b.id),
                View::on_escape,
            )
    });
    dialog(words.icon, [column(parts).gap(7.0)], buttons)
}
