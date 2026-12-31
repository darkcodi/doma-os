//! Pieces of windows that Your changes, History and the confirmation prompt share.

use crate::alert::{Alert, Button, Choice};
use crate::words::{breakable, short};
use doma_toolkit::*;

/// The room that the two buttons of [`visit_bar`] and everything around them take from its words.
const BESIDE_VISIT: f32 = 236.0;

/// About how wide a letter is.
const LETTER: f32 = 6.6;

/// Whether a text is probably too long for this much room, so that its end is cut off.
pub(crate) fn is_long(text: &str, room: f32) -> bool {
    text.chars().count() as f32 * LETTER > room
}

/// *You are looking at …*, with the two ways out. `app` begins the IDs: `changes.return` and `changes.keep`.
pub fn visit_bar(app: &str, title: &str, enabled: bool, cx: &ViewCx) -> View {
    const BEFORE: &str = "You are looking at ";
    // Two lines are enough to know it by. Whoever wants all of it rests the pointer there.
    let letters = ((cx.window_size().0 - BESIDE_VISIT).max(0.0) / LETTER) as usize * 2;
    let shown = short(title, letters.saturating_sub(BEFORE.len()).max(12));
    let words = RichText::new().plain(BEFORE).strong(&shown);
    let cut = shown != title;
    strip([
        icon("history", 16.0),
        rich(format!("{app}.visiting"), words)
            .wrapped()
            .value(title)
            .when(cut, |view| view.tooltip(title))
            .grow(),
        button(format!("{app}.return"), "Return").enabled(enabled),
        button(format!("{app}.keep"), "Keep this version").enabled(enabled),
    ])
}

/// Something the owner should know before anything else in the window.
pub fn notice(app: &str, text: &str, again: bool) -> View {
    let again = again.then(|| button(format!("{app}.again"), "Try again"));
    notice_with(app, text, again)
}

pub(crate) fn notice_with(app: &str, text: &str, action: Option<View>) -> View {
    let words = paragraph(text).id(format!("{app}.notice")).grow();
    strip([icon("warning", 16.0), words].into_iter().chain(action))
}

/// What there is to say about Firefox, one sentence below the other.
pub(crate) fn about_firefox(app: &str, sentences: &[String]) -> View {
    let words = sentences.iter().map(|text| paragraph(text.as_str()));
    let words = column(words).id(format!("{app}.firefox")).grow();
    strip([icon("firefox", 16.0), words])
}

/// A line below the tools, before the rest of the window.
fn strip(parts: impl IntoIterator<Item = View>) -> View {
    row(parts)
        .gap(6.0)
        .paddings(4.0, 8.0, 5.0, 8.0)
        .surface(Part::Strip)
        .rigid()
}

/// How far something is. The width is its own, because text beside it changes.
pub fn how_far(id: impl Into<String>, name: &str, percent: u8, width: f32) -> View {
    progress(id, name, f64::from(percent.min(100)) / 100.0)
        .value(percent.to_string())
        .width(width)
        .rigid()
}

/// A line in [`lines`].
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Item {
    pub text: String,
    /// The setting it is about.
    pub key: String,
    /// What must not be missed.
    pub strong: bool,
    /// It shows, however many there are. The others stand behind these.
    pub always: bool,
}

/// So many changes are listed, and all that show [in any case](Item::always). Nobody reads more of them, and each one has to be laid out.
const LISTED: usize = 300;

/// What would change, one change after the other. A long one goes on in the next line, because it can be a command, and
/// nobody should agree to one whose end is missing. What takes more room than `most` lines scrolls.
pub fn lines(id: &str, name: &str, items: &[Item], most: usize, cx: &ViewCx) -> View {
    let look = cx.look();
    let side = look.size.list.padding;
    // A single line is as high as in any other list.
    let above = 1.0;
    let line = |words: View| {
        row([words.grow()])
            .min_height(look.size.row)
            .paddings(above, side, above, side)
            .role(Kit::ListItem)
            .rigid()
    };
    let listed = LISTED.max(items.iter().filter(|item| item.always).count());
    let shown = items.iter().take(listed).map(|item| {
        line(paragraph(breakable(&item.text)).when(item.strong, View::strong))
            .name(item.text.as_str())
            .when(!item.key.is_empty(), |view| {
                view.profile_key(item.key.as_str())
            })
    });
    let left_out = items.len().saturating_sub(listed);
    let more = (left_out > 0).then(|| line(text(format!("and {left_out} more")).strong()));
    let around = look.size.list.top;
    scroll(
        id,
        column(shown.chain(more)).paddings(around, 0.0, around, 0.0),
    )
    .name(name)
    .role(Kit::List)
    .bar_when_needed()
    .surface(Part::Sunk)
    .max_height(most as f32 * look.size.row + 4.0 + 2.0 * around)
    .share(0.0)
    .rigid()
}

/// The icon of an app, by its name in nixpkgs: `signal-desktop` has the one of Signal.
pub fn app_icon(app: &str) -> &'static str {
    let name = app.rsplit('.').next().unwrap_or(app);
    let first = name.split(['-', '_']).next().unwrap_or(name);
    let known = |name: &str| doma_look::icon_names().find(|icon| *icon == name);
    known(name).or_else(|| known(first)).unwrap_or("app")
}

/// What a change is about, by its key in the profile: `shortcut.Super+B`.
pub fn change_icon(key: &str) -> &'static str {
    let table = key.split('.').next().unwrap_or(key);
    match table {
        "software" | "packages" => "software",
        "shortcut" => "shortcuts",
        "appearance" => "appearance",
        "display" | "displays" | "projection" => "displays",
        "wifi" | "network" => "wifi",
        "bluetooth" => "bluetooth",
        "services" | "service-start" => "services",
        "printing" => "print",
        "storage" => "storage",
        "keep" => "folder",
        "start-menu" => "programs",
        "taskbar" => "programs",
        "open-with" => "programs",
        "files" => "text",
        "file" => "toml",
        "secrets" => "key",
        // What somebody has chosen there.
        "in-firefox" => "firefox",
        "git" => "git",
        "computer" | "computers" => "computers",
        "account" => "person",
        "system" => "computer",
        "sound" => "speaker",
        "lock" | "doma" | "nix" | "next-start" => "updates",
        _ => "settings",
    }
}

pub fn alert_view(alert: &Alert) -> View {
    let buttons = alert.buttons.iter().map(|b| alert_button(alert, b));
    doma_toolkit::alert(
        "alert",
        alert.icon,
        alert.text.as_str(),
        alert.more.as_str(),
        buttons,
    )
}

fn alert_button(alert: &Alert, own: &Button) -> View {
    let view = button(alert.id(own), own.label.as_str());
    // The first focus is where `Return` is, so that both keys agree on what is safe.
    view.when(own.main, |view| view.on_return().first_focus())
        .when(own.choice == Choice::Nothing, View::on_escape)
}

/// The window with a diff: the lines, and what it is a diff of.
pub fn diff_window(diff: &str, empty: &str, footer: &str) -> View {
    let lines = if diff.is_empty() {
        column([paragraph(empty).id("diff.empty").soft()])
            .padding(12.0)
            .surface(Part::Diff)
            .grow()
    } else {
        diff_view("diff.lines", diff)
    };
    column([
        column([lines]).surface(Part::Sunk).grow(),
        status_bar([label("diff.footer", footer)]),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apps_have_an_icon() {
        for (app, icon) in [
            ("blender", "blender"),
            ("signal-desktop", "signal"),
            ("obs-studio", "obs"),
            ("kdePackages.kdenlive", "kdenlive"),
            ("something-nobody-drew", "app"),
            ("", "app"),
        ] {
            assert_eq!(app_icon(app), icon, "{app}");
        }
        for key in [
            "in-firefox.switch settings",
            "in-firefox.extension a@b.example",
        ] {
            assert_eq!(change_icon(key), "firefox");
        }
        assert!(doma_look::icon_names().any(|icon| icon == "firefox"));
    }
}
