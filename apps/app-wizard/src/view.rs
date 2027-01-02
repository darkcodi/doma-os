//! The pages of the wizard, and the words on them.

use crate::app::{AppWizard, Check, Page, Step};
use doma_ask::words::{self, breakable};
use doma_toolkit::*;

pub const MAIN: &str = "app-wizard";

pub fn spec() -> WindowSpec {
    let [width, height] = Look::built_in().size.open.app_wizard;
    let mut spec = WindowSpec::new(MAIN, "Install an App", width, height).icon("app");
    spec.resizable = false;
    spec
}

/// Text with a name from a stranger in it. It can break anywhere, and is read out without the breaks.
fn said(text: impl Into<String>) -> View {
    let text = text.into();
    paragraph(breakable(&text)).name(text)
}

fn title(app: &AppWizard) -> String {
    let title = app.look.as_ref().map(|look| look.title.as_str());
    title.map_or_else(|| words::name(app.file()), words::app)
}

/// The same for a button or a box, which has one line.
fn short(app: &AppWizard) -> String {
    let title = app.look.as_ref().map(|look| look.title.as_str());
    words::short_app(title.unwrap_or_default())
}

fn version(text: Option<&String>) -> Option<String> {
    let text = words::cut(&words::clean(text?), 20, 6);
    (!text.is_empty()).then_some(text)
}

/// Cut more than elsewhere: the white strip has room for one line.
fn file(app: &AppWizard) -> String {
    let file = app.look.as_ref().map_or(app.file(), |look| &look.file);
    words::cut(&words::clean(file), 32, 14)
}

pub fn page(app: &AppWizard) -> View {
    match app.page {
        Page::Reading => wizard(
            banner("software", "Looking at the file", "Nothing of it runs yet."),
            goes_on(app, "Reading"),
            foot(false, "Next >", false, true),
        ),
        Page::Ask => ask(app),
        Page::Installing => {
            let what = match (app.is_here(), app.installed().is_some()) {
                (true, _) => format!("Adding {} to your profile", title(app)),
                (false, true) => format!("Updating {}", title(app)),
                (false, false) => format!("Installing {}", title(app)),
            };
            wizard(
                strip("software", what, "You can go on working meanwhile.".into()),
                goes_on(app, "Installing"),
                foot(false, "Next >", false, !app.stops),
            )
        }
        Page::Failed(step) => failed(app, step),
        Page::Ready => wizard_cover(ready(app), foot(false, "Finish", !app.opens, false)),
    }
}

fn foot(back: bool, next: &str, can: bool, can_cancel: bool) -> [View; 3] {
    let [back, next, cancel] = wizard_buttons("wizard", back, next, can);
    [back, next, cancel.enabled(can_cancel)]
}

fn strip(picture: &str, what: String, more: String) -> View {
    banner(picture, what, more)
}

fn goes_on(app: &AppWizard, name: &str) -> View {
    let (text, percent) = &app.says;
    let text = match (app.stops, text.is_empty()) {
        (true, _) => "Stopping…".to_owned(),
        (false, true) => format!("{name} {}", file(app)),
        (false, false) => words::cut(&words::clean(text), 120, 40),
    };
    column([
        said(text).id("wizard.says"),
        progress(
            "wizard.progress",
            name,
            percent.map(|percent| f64::from(percent) / 100.0),
        ),
    ])
    .gap(8.0)
}

fn ask(app: &AppWizard) -> View {
    let Some(look) = &app.look else {
        return spacer();
    };
    let new = version(look.version.as_ref());
    let old = app
        .installed()
        .and_then(|there| version(there.version.as_ref()));
    let (picture, what, more, text, next) = if app.is_here() {
        let next = if app.add { "Add" } else { "Open" };
        let more = match new {
            Some(new) => format!("Version {new} came from exactly this file."),
            None => "It came from exactly this file.".into(),
        };
        let text = match app.is_all_done() {
            true => "It is in the Start menu and in your profile. There is nothing to install.",
            false => "It is in the Start menu. There is nothing to install.",
        };
        (
            "software",
            format!("You have {} already", title(app)),
            more,
            text,
            next,
        )
    } else if app.installed().is_some() {
        let more = match (old, new) {
            (Some(old), Some(new)) if old == new => {
                format!("You have version {old}. This is another file of it.")
            }
            (Some(old), Some(new)) => {
                format!("You have version {old}. This file is version {new}.")
            }
            _ => "You have it from another file.".into(),
        };
        let text = "The new version takes the place of the old one. Its settings, its sign-ins and what you allowed stay.";
        (
            "updates",
            format!("Update {}?", title(app)),
            more,
            text,
            "Update",
        )
    } else {
        let more = match new {
            Some(new) => format!("Version {new}, from {}", file(app)),
            None => format!("From {}", file(app)),
        };
        let text =
            "It goes into the Start menu. It asks before it uses your files or the internet.";
        (
            "software",
            format!("Install {}?", title(app)),
            more,
            text,
            "Install",
        )
    };
    let mut parts = vec![paragraph(text)];
    if !app.is_all_done() {
        parts.push(gap(4.0));
        parts.extend(profile(app));
    }
    wizard(
        strip(picture, what, more),
        column(parts).gap(7.0),
        foot(false, next, app.can_go_on() && !app.opens, true),
    )
}

/// The box for the profile, the address, what is there, and what that means.
fn profile(app: &AppWizard) -> Vec<View> {
    let is_in = app.installed().is_some_and(|there| there.address.is_some());
    let what = match is_in {
        true => "Update it in my profile, too".to_owned(),
        false => format!("Add {} to my profile, for my other computers", short(app)),
    };
    let field = text_field("wizard.address", app.address.as_str())
        .name("Address of the file")
        .enabled(app.add);
    let mut parts = vec![
        check_box("wizard.add", what, app.add),
        text("Address of the file:"),
        field,
    ];
    parts.extend(checked(app));
    // If the address has another trouble, that one has to be solved first, and there is room for one.
    let has_trouble = matches!(app.check, Check::Odd | Check::Not(_));
    if let Some((old, new)) = app.other_site().filter(|_| !has_trouble) {
        let text = format!(
            "This is another site. Until now it came from {}, and this is {}.",
            words::host(&old),
            words::host(&new)
        );
        parts.push(sign("warning", said(text).id("wizard.site")));
    }
    parts.push(spacer());
    let means = match (app.add, app.installed()) {
        (true, _) if has_trouble => None,
        (true, None) => Some(
            "Your profile gets the address and the checksum of the file. A computer that finds another file there doesn't install it.".to_owned(),
        ),
        (true, Some(_)) => None,
        (false, Some(_)) if is_in => {
            Some("Only this computer gets the new version. Your profile keeps the old one.".to_owned())
        }
        (false, _) => Some(format!(
            "{} is then only on this computer. You can add it to your profile later: open this file again.",
            title(app)
        )),
    };
    parts.extend(means.map(|means| said(means).id("wizard.means")));
    parts
}

fn sign(picture: &str, words: View) -> View {
    row([icon(picture, 16.0), words.grow()])
        .gap(6.0)
        .align(Align::Center)
}

fn checked(app: &AppWizard) -> Option<View> {
    if !app.add {
        return None;
    }
    let plain = |text: &str| label("wizard.check", text).wrapped();
    Some(match &app.check {
        Check::Nothing if app.address.is_empty() => {
            plain("Paste the address that you downloaded it from.").soft()
        }
        Check::Nothing | Check::Runs => plain("Comparing it with your file…").soft(),
        Check::Same => sign("ok", plain("The same file is there.")),
        Check::Odd => sign(
            "warning",
            plain("It has to begin with https:// and can't have a name or a password in it."),
        ),
        Check::Not(why) => {
            let why = words::cut(&words::clean(why), 120, 30);
            let again = button("wizard.again", "Try again").rigid();
            row([sign("warning", said(why).id("wizard.check")).grow(), again])
                .gap(8.0)
                .align(Align::Center)
        }
    })
}

fn failed(app: &AppWizard, step: Step) -> View {
    let name = title(app);
    let what = match step {
        Step::Read => "This file can't be installed".to_owned(),
        Step::Install if app.is_here() => format!("{name} isn't in your profile"),
        Step::Install if app.installed().is_some() => format!("{name} wasn't updated"),
        Step::Install => format!("{name} wasn't installed"),
        Step::Open => format!("{name} doesn't open"),
    };
    let why = words::cut(&words::clean(&app.trouble), 400, 100);
    wizard(
        strip("warning", what, file(app)),
        column([said(why).id("wizard.trouble")]),
        foot(step == Step::Install, "Try again", !app.opens, true),
    )
}

fn ready(app: &AppWizard) -> View {
    let name = title(app);
    let (what, where_it_is) = match (app.installed(), app.is_here()) {
        (_, true) => (format!("{name} is in your profile"), ""),
        (Some(_), _) => (
            format!("{name} is updated"),
            "The new version is in your profile, too.",
        ),
        (None, _) => (
            format!("{name} is installed"),
            "It is in the Start menu and in your profile.",
        ),
    };
    let text = match (app.add, app.installed()) {
        (true, _) => format!(
            "{where_it_is} Commit and push it in Your changes, and your other computers can get it."
        ),
        (false, Some(_)) => "Only this computer has the new version.".into(),
        (false, None) => "It is in the Start menu of this computer.".into(),
    };
    column([
        text_of_heading(what),
        gap(4.0),
        paragraph(text.trim_start()).id("wizard.ready"),
        check_box("wizard.open", format!("Open {} now", short(app)), app.open),
        spacer(),
    ])
    .gap(7.0)
}

fn text_of_heading(what: String) -> View {
    said(what).text(Type::Heading).role(Kit::Heading)
}
