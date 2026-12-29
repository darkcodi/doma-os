//! The message remains visible while pictures arrive. The dialog and the
//! downloader use exactly the same URL parser. No site is resolved here.
use super::Window;
use crate::{app::pictures::Pictures, fetch};
use doma_toolkit::*;

pub fn strip(pictures: &Pictures, cx: &ViewCx) -> Option<View> {
    let size = &cx.look().size;
    let unit = size.unit;
    let total = pictures.links.len();
    if total == pictures.images.len() {
        return None;
    }
    let (words, action) = if let Some(batch) = &pictures.active {
        (
            row([
                text(format!("Loading pictures... {} of {total}", batch.done)).rigid(),
                progress(
                    "pictures.percent",
                    "Loading pictures",
                    batch.done as f64 / total as f64,
                )
                .grow(),
            ])
            .gap(unit * 2.0)
            .align(Align::Center),
            button("pictures.cancel", "Cancel"),
        )
    } else if pictures.failed {
        let count = total - pictures.images.len();
        let note = if count == 1 {
            "One picture couldn't be loaded. You can still read the message.".to_owned()
        } else {
            format!("{count} pictures couldn't be loaded. You can still read the message.")
        };
        (paragraph(note), button("pictures.retry", "Try again"))
    } else {
        (
            paragraph(
                "External pictures are blocked. Loading them may tell the sender you opened this message.",
            ),
            button("pictures.get", "Get pictures..."),
        )
    };
    Some(
        row([icon("image", size.icon_small), words.grow(), action.rigid()])
            .surface(Part::Tip)
            .gap(2.0 * unit)
            .align(Align::Center)
            .paddings(unit * 1.5, unit * 2.0, unit * 1.5, unit * 2.0)
            .rigid(),
    )
}

pub fn confirm(app: &Window, remember: bool, cx: &ViewCx) -> View {
    let size = &cx.look().size;
    let unit = size.unit;
    let Some(preview) = &app.preview else {
        return View::new();
    };
    let mut hosts = Vec::new();
    for url in preview.pictures.missing() {
        if let Some(host) = fetch::host(url)
            && !hosts.contains(&host)
        {
            hosts.push(host);
        }
    }
    let list = column(
        hosts
            .iter()
            .enumerate()
            .map(|(index, host)| label(format!("pictures.host.{index}"), host).rigid()),
    )
    .gap(unit * 0.75)
    .paddings(unit, unit * 1.5, unit, unit * 1.5);
    let list = scroll_both("pictures.hosts", list)
        .name("Picture sites")
        .bar_when_needed()
        .height(size.row * hosts.len().clamp(1, 5) as f32 + unit * 3.)
        .surface(Part::Sunk);
    let mut choices = vec![radio("pictures.only", "Only this message", !remember).first_focus()];
    if app.prefs.current.is_some()
        && let Some(sender) = preview.message.render_sender()
    {
        let title = format!("Always for {sender}");
        choices.push(radio_with(
            "pictures.remember",
            &title,
            text(&title).tooltip(&title).cut_end(),
            remember,
        ));
    }
    let words = column([
        paragraph("Load external pictures for this message?").strong(),
        column([text("The pictures come from these sites:"), list]).gap(unit),
        paragraph("Loading pictures may tell the sender when you opened this message and roughly where you are."),
        radios("pictures.scope", "Load pictures for", choices).gap(unit * 1.5),
    ]).gap(unit*2.5);
    dialog(
        "mail",
        [words],
        [
            button("pictures.allow", "Load pictures")
                .disabled(hosts.is_empty())
                .on_return(),
            button("pictures.cancel", "Cancel").on_escape(),
        ],
    )
}
