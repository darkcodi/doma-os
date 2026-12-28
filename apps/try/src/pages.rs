//! How the pages of the wizard look.

use crate::computer::{Check, Help, checks, obstacles};
use crate::window::{APP, Download, MAIN, Page, SETTINGS, Try, ids};
use crate::words;
use crate::work::Stage;
use doma_toolkit::*;

/// With its frame. Doma's own desktop draws that around the window.
const SIZE: (f32, f32) = (500.0, 380.0);

pub(crate) fn main_window(own_frame: bool) -> WindowSpec {
    let sizes = &Look::built_in().size.window;
    let (across, down) = match own_frame {
        true => (0.0, 0.0),
        false => (
            2.0 * sizes.frame,
            2.0 * sizes.frame + sizes.title + sizes.title_below,
        ),
    };
    let window = WindowSpec::new(MAIN, APP.name, SIZE.0 - across, SIZE.1 - down);
    WindowSpec {
        resizable: false,
        ..window.icon("doma").own_frame(own_frame)
    }
}

pub(crate) fn view(app: &Try, window: &str, cx: &ViewCx) -> View {
    let is_main = window != SETTINGS;
    let inside = match is_main {
        true => page(app),
        false => restart(),
    };
    match app.own_frame {
        true => own_frame(window, "doma", APP.name, cx.is_active(), is_main, inside),
        false => inside,
    }
}

fn page(app: &Try) -> View {
    match app.page {
        Page::First => first(app),
        Page::Computer => computer(app),
        Page::Download => download(app),
        Page::Save => save(app),
        Page::Ready => ready(app),
        Page::Starting => starting(app),
        Page::Failed => failed(app),
    }
}

/// Back, Next and Cancel.
fn foot(app: &Try, can_go_back: bool) -> [View; 3] {
    let [back, next, cancel] = wizard_buttons("try", can_go_back, "Next >", app.can_go_on());
    [back, next, cancel.enabled(app.can_cancel())]
}

fn title(words: &str) -> View {
    text(words).text(Type::Heading).id(ids::TITLE)
}

fn first(app: &Try) -> View {
    let size = words::gigabytes(app.work.image().size);
    let steps = [
        format!("1.  Doma is downloaded: {size}"),
        "2.  You save your work".into(),
        "3.  All programs close, and Doma starts".into(),
    ];
    wizard_cover(
        column([
            title("Try Doma"),
            gap(2.0),
            paragraph("This starts Doma on this computer, without a USB drive."),
            text("What happens:"),
            column(steps.map(text)).gap(4.0).margins(0.0, 0.0, 0.0, 10.0),
            paragraph("Your Linux and your files stay as they are. Restart the computer, and everything is back."),
            spacer(),
            text("Click Next to go on."),
        ])
        .gap(9.0),
        foot(app, false),
    )
}

fn list(checks: Vec<Check>) -> View {
    let line = |check: Check| {
        let (sign, value) = match check.is_fine {
            true => ("ok", text(check.value.as_str())),
            false => ("error", text(check.value.as_str()).strong()),
        };
        let value = value.id(format!("try.check.{}", check.id));
        row([icon(sign, 16.0), text(check.name).width(136.0), value])
            .gap(8.0)
            .align(Align::Center)
    };
    column(checks.into_iter().map(line))
        .gap(6.0)
        .padding(9.0)
        .surface(Part::Sunk)
}

fn computer(app: &Try) -> View {
    let Some(computer) = &app.computer else {
        return wizard(
            banner(
                "laptop",
                "This computer",
                "Nothing is changed by looking at it.",
            ),
            column([text("One moment.").id(ids::STATUS)]),
            foot(app, true),
        );
    };
    let image = app.work.image();
    let obstacles = obstacles(computer, image);
    let banner = match obstacles.is_empty() {
        true => banner(
            "laptop",
            "This computer can do it",
            "Nothing is in the way.",
        ),
        false => banner(
            "laptop",
            "This computer can't do it yet",
            "Nothing was changed.",
        ),
    };
    // The list shows all of them. What helps against the first one is said here, and the others come after it.
    let first = obstacles.first();
    let words = first.map(|first| paragraph(first.words.as_str()).id(ids::WHY));
    let mut below: Vec<View> = words.into_iter().collect();
    if obstacles.is_empty() {
        let size = words::gigabytes(image.size);
        below.push(paragraph(format!(
            "The next step downloads Doma: {size}. You can go on working meanwhile."
        )));
    }
    below.push(spacer());
    if let Some(trouble) = &app.trouble {
        below.push(paragraph(trouble.as_str()).id(ids::STATUS));
    }
    let help = first.and_then(|first| first.help);
    below.extend(help.map(|help| {
        let words = match help {
            Help::Settings => "Restart into These Settings…",
            Help::UsbDrive => "How to Use a USB Drive",
            Help::LookAgain => "Look Again",
        };
        row([button(ids::HELP, words).rigid(), spacer()])
    }));
    let list = list(checks(computer, image));
    wizard(
        banner,
        column(std::iter::once(list).chain(below)).gap(10.0),
        foot(app, true),
    )
}

fn download(app: &Try) -> View {
    let bar = |part| progress(ids::BAR, "Downloading Doma", part);
    let status = |words: &str| paragraph(words).id(ids::STATUS);
    let (banner, all) = match &app.download {
        Download::Failed(why) => (
            banner(
                "error",
                "The download stopped",
                "What is there already stays.",
            ),
            vec![
                status(why),
                paragraph(
                    "Look at what is in the way, and then try again. It goes on from where it was.",
                ),
                spacer(),
                row([button(ids::AGAIN, "Try Again").rigid(), spacer()]),
            ],
        ),
        Download::There(_) => (
            banner("ok", "Doma is downloaded", "Nothing is missing or changed."),
            vec![
                gap(6.0),
                bar(1.0),
                status(&words::gigabytes(app.work.image().size)),
                gap(8.0),
                paragraph("Nothing has closed so far. With the next step, you save your work."),
            ],
        ),
        going => {
            let (part, words) = match going {
                Download::Arriving(now) => (
                    now.have as f64 / now.size.max(1) as f64,
                    words::progress(now),
                ),
                Download::Checking => (1.0, "Checking the download".into()),
                _ => (0.0, String::new()),
            };
            (
                banner(
                    "downloads",
                    "Downloading Doma",
                    "You can go on working meanwhile.",
                ),
                vec![
                    gap(6.0),
                    bar(part),
                    status(&words),
                    gap(8.0),
                    paragraph("If the connection breaks, the download goes on from where it was."),
                    paragraph("After that, Doma checks that nothing is missing or changed."),
                ],
            )
        }
    };
    wizard(banner, column(all).gap(8.0), foot(app, true))
}

fn save(app: &Try) -> View {
    wizard(
        banner(
            "warning",
            "Save your work",
            "With the next step, all programs close.",
        ),
        column([
            paragraph("Look at your other windows now, and save what you still need."),
            paragraph("Not every program asks before it closes, and what isn't saved is lost."),
            gap(4.0),
            check_box(ids::SAVED, "I have saved my work", app.has_saved),
        ])
        .gap(9.0),
        foot(app, true),
    )
}

fn ready(app: &Try) -> View {
    let [back, _, cancel] = foot(app, true);
    // Not for `Return`: whoever goes through the pages with that key alone never starts Doma by accident.
    let start = button(ids::START, "Start Doma").margins(0.0, 4.0, 0.0, 0.0);
    wizard_cover(
        column([
            title("Ready to start Doma"),
            gap(2.0),
            paragraph("Click Start Doma, and your Linux asks for your password. Then all programs close, the screen is dark for a moment, and Doma is there."),
            paragraph("If you like it, install it from there: the icon Install Doma is on the desktop."),
            paragraph("If you don't, restart the computer, and your Linux is back."),
        ])
        .gap(9.0),
        [back, start, cancel],
    )
}

fn starting(app: &Try) -> View {
    let (part, status, more) = match app.stage {
        Stage::Password => (0.0, "Your Linux asks for your password.", ""),
        Stage::Preparing(percent) => (
            f64::from(percent) / 100.0,
            "Doma is being prepared. Your programs are still open.",
            "",
        ),
        Stage::SigningOut => (
            1.0,
            "You are being signed out. If a program asks about your work, answer it.",
            "If nothing happens, sign out yourself. Your Linux may ask for your password again then. Leave that as it is: Doma starts by itself.",
        ),
        Stage::Loading => (
            1.0,
            "Doma is being loaded into memory. Then all programs close.",
            "",
        ),
        Stage::Starting => (1.0, "All programs are closing.", ""),
    };
    let status = match (app.can_cancel(), app.stage) {
        (true, _) | (_, Stage::Starting) => status,
        // It belongs to the other Linux, and this window waits for it.
        (false, Stage::Password) => "Close the window that asks for your password, too.",
        (false, _) => "Everything is put back as it was.",
    };
    wizard(
        banner("doma", "Starting Doma", "This can take some minutes."),
        column([
            gap(6.0),
            progress(ids::BAR, "Starting Doma", part),
            paragraph(status).id(ids::STATUS),
            gap(8.0),
            paragraph(more),
        ])
        .gap(8.0),
        foot(app, false),
    )
}

fn failed(app: &Try) -> View {
    wizard(
        banner(
            "error",
            "Doma didn't start",
            "Your Linux and your files are as they were.",
        ),
        column([paragraph(app.why.as_str()).id(ids::STATUS)]),
        foot(app, true),
    )
}

fn restart() -> View {
    alert(
        "try.settings",
        "warning",
        "Restart into these settings now?",
        "Save your work first. All programs close, and what isn't saved is lost.\n\nIf Windows is on this computer, too, have its recovery key ready. It may ask for it once Secure Boot is off.",
        [
            button(ids::RESTART, "Restart"),
            button(ids::NOT_YET, "Not Yet").on_return().on_escape(),
        ],
    )
}
