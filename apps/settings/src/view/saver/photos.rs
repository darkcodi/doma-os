//! **My photos**: which ones the screen saver shows.

use crate::desk::Desk;
use crate::page::Cx;
use crate::pages::saver::{Msg, Saver};
use crate::view::{chooser, parts};
use doma_toolkit::{
    Align, Event, Value, View, ViewCx, What, button, check_box, column, drop_down, group, row,
    spacer, text, text_field,
};

pub const WINDOW: &str = "display.photos";
pub const CHOOSER: &str = "display.photos-chooser";
pub const WIDE: f32 = 380.0;

const FILE: &str = "settings.photos.file";
const BROWSE: &str = "settings.photos.browse";
const EVERY: &str = "settings.photos.every";
const BELOW: &str = "settings.photos.below";
const RANDOM: &str = "settings.photos.random";
const CLOSE: &str = "settings.photos.close";
pub const THIS_FOLDER: &str = "settings.photos.this-folder";

/// `90 seconds`, `5 minutes`, `1 hour`.
fn every(seconds: u32) -> String {
    let (number, one) = match seconds {
        3600.. if seconds.is_multiple_of(3600) => (seconds / 3600, "hour"),
        60.. if seconds.is_multiple_of(60) => (seconds / 60, "minute"),
        _ => (seconds, "second"),
    };
    let end = if number == 1 { "" } else { "s" };
    format!("{number} {one}{end}")
}

pub fn window_view(page: &Saver, window: &str, desk: &Desk, cx: &ViewCx) -> View {
    if window == CHOOSER {
        let Some(chooser) = page.chooser() else {
            return View::new();
        };
        // The others can't be in the profile.
        let inside = chooser.folder().starts_with(&page.folders().home)
            && chooser.folder() != page.folders().home;
        let this = button(THIS_FOLDER, "Use this folder").enabled(inside);
        return chooser::view(chooser, page.folders(), vec![this], cx);
    }
    let Some(saver) = desk.setup().map(|setup| &setup.screen_saver) else {
        return View::new();
    };
    let several = !page.is_one_photo(desk);
    let file = row([
        text_field(FILE, page.path(desk))
            .name("Show this picture, or all in this folder")
            .profile_key("screen-saver.photos")
            .tells_leave()
            .first_focus()
            .grow(),
        button(BROWSE, "Browse…"),
    ])
    .gap(6.0)
    .align(Align::Center);
    let trouble = page.trouble_with_photos(desk);
    let trouble = trouble.map(|words| parts::warning("settings.photos.trouble", &words));
    let which = [text("Show this picture, or all in this folder:"), file];
    let (all, now) = page.every(desk);
    let words = "Show another one after";
    let next = row([
        text(words).width(132.0),
        drop_down(EVERY, Some(now), all.into_iter().map(every))
            .name(words)
            .profile_key("screen-saver.next-photo")
            .width(110.0)
            .enabled(several),
    ])
    .align(Align::Center);
    let content = group(
        "settings.photos.box",
        "Slide show",
        [
            column(which.into_iter().chain(trouble)).gap(4.0),
            next,
            check_box(
                BELOW,
                "Also those in the folders below it",
                saver.folders_below,
            )
            .profile_key("screen-saver.folders-below")
            .enabled(several),
            check_box(RANDOM, "In random order", saver.random)
                .profile_key("screen-saver.random")
                .enabled(several),
        ],
    )
    .gap(8.0);
    let [above, beside] = cx.look().size.sheet.around;
    column([content, row([spacer(), button(CLOSE, "Close").on_return()])])
        .gap(10.0)
        .paddings(above, beside, above, beside)
}

pub fn event(page: &mut Saver, event: &Event, desk: &Desk, cx: &mut Cx<Msg>) {
    match (event.id.as_str(), &event.what) {
        (FILE, What::Change(Value::Text(path))) => page.type_path(path),
        (FILE, What::Submit | What::Leave) => {
            page.commit_path(desk, cx);
        }
        (EVERY, What::Change(Value::Choice(at))) => page.set_every(*at, desk, cx),
        (BELOW, What::Change(Value::Bool(on))) => {
            page.set_switch("screen-saver.folders-below", *on, desk, cx);
        }
        (RANDOM, What::Change(Value::Bool(on))) => {
            page.set_switch("screen-saver.random", *on, desk, cx);
        }
        (BROWSE, What::Activate) => page.browse(desk, cx),
        (CLOSE, What::Activate) => page.close_photos(desk, cx),
        (_, What::Close | What::Cancel) => page.leave_photos(),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn times_are_in_words() {
        let words = [5, 60, 90, 300, 3600, 86400].map(super::every);
        let expected = [
            "5 seconds",
            "1 minute",
            "90 seconds",
            "5 minutes",
            "1 hour",
            "24 hours",
        ];
        assert_eq!(words, expected);
    }
}
