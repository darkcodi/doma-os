//! What Doma Update looks like: a large sign, a sentence, and one button that does everything. The rest folds out. Reads the
//! model and decides nothing.

use crate::app::UpdatesApp;
use crate::model::{Button, Fresh, Line, Link, Phase, Sign, Window};
use doma_changes::parts::alert_view;
use doma_software::parts;
use doma_toolkit::{
    Align, Extent, List, Look, Paint, Part, Selection, Type, View, ViewCx, WindowSpec, button,
    column, gap, icon, label, link, paragraph, progress, row, spacer, status_bar, text,
};

pub const MAIN: &str = "updates";
pub const QUESTION: &str = "question";
/// About a restart.
pub const ALERT: &str = "alert";
pub const LIST: &str = "updates.list";
/// Two lines for each of them.
const ROW: f32 = 38.0;

pub fn windows(app: &UpdatesApp) -> Vec<WindowSpec> {
    let [width, _] = Look::built_in().size.open.updates;
    let main = WindowSpec {
        size: Extent::FitHeight(width),
        resizable: false,
        ..WindowSpec::new(MAIN, "Doma Update", width, 0.0)
    };
    let question = app
        .model
        .question()
        .map(|_| WindowSpec::alert(QUESTION, "Keep this version?", MAIN));
    let alert = app.model.alert();
    let alert = alert.map(|alert| WindowSpec::alert(ALERT, alert.title.as_str(), MAIN));
    std::iter::once(main).chain(question).chain(alert).collect()
}

pub fn view(app: &UpdatesApp, window: &str, cx: &ViewCx) -> View {
    let model = &app.model;
    match window {
        QUESTION => {
            return model
                .question()
                .map_or_else(View::new, |version| parts::keep_version(version, true));
        }
        ALERT => return model.alert().map_or_else(View::new, alert_view),
        _ => {}
    }
    let window = model.window(cx.now());
    let details = model.has_details() && !window.rows.is_empty();
    let content = [
        Some(head(&window)),
        window.news.as_ref().map(news),
        Some(foot(&window, details)),
        details.then(|| self::details(app, &window, cx)),
    ];
    column([
        column(content.into_iter().flatten())
            .gap(12.0)
            .paddings(14.0, 12.0, 12.0, 12.0),
        status(&window),
    ])
}

fn head(window: &Window) -> View {
    let sign = match window.sign {
        Sign::Doma => "updates",
        Sign::Good => "ok",
        Sign::Restart => "restart",
        Sign::Warning => "warning",
        Sign::Error => "error",
    };
    let title = label("updates.title", window.title.as_str()).text(Type::Heading);
    let bar = window.progress.map(|percent| {
        let part = percent.map(|percent| f64::from(percent) / 100.0);
        progress("updates.progress", window.title.as_str(), part).margins(5.0, 0.0, 4.0, 0.0)
    });
    let under = window.under.iter().enumerate().map(|(at, sentence)| {
        let id = match at {
            0 => "updates.under".into(),
            _ => format!("updates.under.{at}"),
        };
        label(id, sentence.as_str()).wrapped()
    });
    let link = window.link.map(|to| {
        let (id, words) = match to {
            Link::Compile => ("updates.compile", "Compile it on this computer"),
            Link::Storage => ("updates.storage", "See what takes up the disk"),
        };
        link(id, words).margins(3.0, 0.0, 0.0, 0.0)
    });
    let lines = [title].into_iter().chain(bar).chain(under).chain(link);
    row([icon(sign, 48.0), column(lines).gap(1.0).grow()])
        .align(Align::Start)
        .gap(14.0)
}

/// Can be read while it downloads.
fn news(news: &Fresh) -> View {
    let all = news
        .has_page
        .then(|| link("updates.news", "Read all").rigid());
    let title = label("updates.news.title", news.title.as_str())
        .strong()
        .grow();
    let title = row([title].into_iter().chain(all)).margins(0.0, 0.0, 3.0, 0.0);
    let point = |words: &String| {
        row([text("\u{2022}").rigid(), paragraph(words.as_str()).grow()])
            .align(Align::Start)
            .gap(6.0)
    };
    let more = news.more.as_ref();
    let more = more.map(|more| text(more.as_str()).soft().margins(0.0, 0.0, 0.0, 12.0));
    column(
        [title]
            .into_iter()
            .chain(news.lines.iter().map(point))
            .chain(more),
    )
    .gap(2.0)
    .paddings(8.0, 10.0, 9.0, 10.0)
    .surface(Part::Sunk)
}

/// The ID and the words of a button.
pub fn button_of(button: Button) -> (&'static str, &'static str) {
    match button {
        Button::Install => ("updates.install", "Install"),
        Button::Stop => ("updates.stop", "Stop"),
        Button::Finish => ("updates.finish", "Finish"),
        Button::TryAgain => ("updates.retry", "Try again"),
        Button::LookAgain => ("updates.look-again", "Look again"),
        Button::AskAgain => ("updates.try-again", "Try again"),
        Button::Undo => ("updates.undo", "Undo"),
        Button::Restart => ("updates.restart", "Restart now"),
        Button::Later => ("updates.later", "Later"),
        Button::Close => ("updates.close", "Close"),
    }
}

fn foot(window: &Window, open: bool) -> View {
    let details = (!window.rows.is_empty()).then(|| {
        let words = if open { "<< Details" } else { "Details >>" };
        button("updates.details", words).expanded(open)
    });
    let buttons = window.buttons.iter().map(|own| {
        let (id, words) = button_of(*own);
        let view = button(id, words);
        match own {
            // Nobody stops anything by accident.
            Button::Stop => view.enabled(window.can_stop),
            Button::Undo => view,
            Button::Later => view.on_escape(),
            Button::Close => view.on_return().on_escape(),
            _ => view.on_return().first_focus(),
        }
    });
    row(details.into_iter().chain([spacer()]).chain(buttons)).gap(6.0)
}

fn details(app: &UpdatesApp, window: &Window, cx: &ViewCx) -> View {
    let rows = &window.rows;
    // As high as they are, and from some on it scrolls.
    let [_, most] = cx.look().size.open.updates;
    let height = (rows.len() as f32 * ROW + 4.0).min(most);
    let list = List::new(LIST, rows.len())
        .name("Updates")
        .row_height(ROW)
        .selection(&Selection::maybe(app.model.selected()))
        .show(cx, |at| line(&rows[at], app.model.selected() == Some(at)))
        .bar_when_needed()
        .surface(Part::Sunk)
        .height(height)
        .rigid();
    // The words are pieces of one line, because one of them is a link.
    let way_back = row([
        icon("info", 16.0),
        gap(6.0),
        text("If something is worse afterwards, the version before is in ").rigid(),
        link("updates.history", "History")
            .align_self(Align::Center)
            .rigid(),
        text(".").rigid(),
    ]);
    let way_back = (window.phase != Phase::Unfinished).then_some(way_back);
    column([list].into_iter().chain(way_back)).gap(9.0)
}

fn line(line: &Line, selected: bool) -> View {
    let (ink, soft) = match selected {
        true => (Paint::SelectInk, Paint::SelectInkSoft),
        false => (Paint::Ink, Paint::InkSoft),
    };
    let first = row([
        text(line.title.as_str()).strong().ink(ink).rigid(),
        text(line.versions.as_str()).ink(ink).grow(),
        text(line.size.as_str()).ink(ink).rigid(),
    ])
    .gap(6.0);
    row([
        icon(parts::known(icon_of(line), "archive"), 16.0),
        column([first, text(line.about.as_str()).ink(soft)]).grow(),
    ])
    .align(Align::Start)
    .gap(6.0)
    .paddings(2.0, 8.0, 1.0, 6.0)
    .id(format!("updates.item.{}", line.name))
    .name(line.title.as_str())
    .value(line.versions.as_str())
    .tooltip(line.about.as_str())
}

/// The parts of the system have no icon of their own name.
fn icon_of(line: &Line) -> &str {
    match line.name.as_str() {
        "openssl" | "openssh" | "cryptsetup" => "lock",
        "mesa" => "displays",
        "pipewire" | "wireplumber" => "speaker",
        "networkmanager" | "wpa_supplicant" => "wifi",
        "bluez" => "bluetooth",
        "ffmpeg" => "video",
        "linux" | "linux_latest" | "systemd" | "glibc" | "linux-firmware" => "computer",
        "sudo" => "key",
        "tailscale" | "curl" => "web",
        "xwayland" => "app",
        name => name,
    }
}

/// When it was looked at last, and where Doma comes from: small, and a click away from doing something about it.
fn status(window: &Window) -> View {
    let looks = window.phase != Phase::Looking && !window.buttons.contains(&Button::LookAgain);
    let again = (looks && window.can_look).then(|| link("updates.check", "Look again").rigid());
    let looked = label("updates.looked", window.looked.as_str()).rigid();
    let looked = row([looked].into_iter().chain(again)).gap(6.0);
    let origin = (!window.origin.is_empty()).then(|| {
        row([
            text("Doma comes from").rigid(),
            link("updates.origin", window.origin.as_str()),
        ])
        .gap(4.0)
    });
    status_bar([looked].into_iter().chain(origin)).rigid()
}
