//! What each page shows.

use super::parts::{Tables, Tick, fill, form, group, progress, section, sign, tick};
use super::state_of;
use crate::engine::{
    App as Program, Disk, Installed, Part as Piece, Trouble, TroubleKind, Verdict,
};
use crate::ids;
use crate::model::{Load, Mark, Model, Outline, Page, Question, Source, Work};
use crate::words::{self, contents, count, size, some_of};
use doma_layouts::{Chooser, List as Layouts};
use doma_platform::network::{Link, Online, Security, signal_words};
use doma_toolkit::*;

/// What has the keyboard when a page opens. `Return` goes on from all of them, once the page is done.
pub fn first_field(model: &Model) -> &'static str {
    match model.page() {
        Page::Desktop if model.source == Source::Drive => ids::SOURCE_DRIVE,
        Page::Desktop => ids::SOURCE_REPOSITORY,
        Page::Keyboard => ids::KEYBOARD_WORDS,
        Page::TimeZone => ids::ZONE_FIND,
        Page::Repository => ids::REPOSITORY_ADDRESS,
        Page::Computer if model.known.is_none() => ids::COMPUTER_NAME,
        Page::Account if model.account_is_known() => ids::ACCOUNT_PASSWORD,
        Page::Account => ids::ACCOUNT_FULL_NAME,
        Page::Hardware
            if !model.hardware.is_waiting() && model.obstacle_on(Page::Hardware).is_some() =>
        {
            ids::HARDWARE_AGAIN
        }
        Page::Disk => ids::DISK_LIST,
        Page::Confirm if model.encrypted() => ids::CONFIRM_PASSPHRASE,
        _ => ids::NEXT,
    }
}

/// The field on this page with a passphrase, a password or a key that turned out to be wrong.
pub fn refused(model: &Model) -> Option<&'static str> {
    let wrong = |why: Option<&Trouble>| why.is_some_and(|w| w.kind == TroubleKind::WrongSecret);
    match model.page() {
        Page::Network if wrong(model.joining.trouble()) => Some(ids::NETWORK_PASSWORD),
        Page::Drive if wrong(model.secrets.trouble()) => Some(ids::SECRETS_KEY),
        _ => None,
    }
}

/// The whole window. `app` is where the keyboard is in the list of apps.
pub fn wizard_page(
    model: &Model,
    app: &Selection,
    tables: &Tables,
    layouts: (Option<&Chooser>, &str),
    cx: &ViewCx,
) -> View {
    let foot = foot(model);
    if model.installed.is_some() {
        return wizard_cover(done(model), foot);
    }
    if let Some(work) = &model.work {
        let (above, parts) = match &work.failed {
            None => working(model, work),
            Some(why) => failed(model, work, why),
        };
        return wizard(above, page(parts), foot);
    }
    let (above, parts) = match model.page() {
        Page::Desktop => {
            let title = text(words::TITLE).text(Type::Heading).role(Kit::Heading);
            let parts = std::iter::once(title)
                .chain(notice(model))
                .chain(desktop(model));
            return wizard_cover(page(parts), foot);
        }
        Page::Keyboard => keyboard(model, layouts, cx),
        Page::TimeZone => super::time::page(model, cx),
        Page::Network => network(model, tables, cx),
        Page::Repository => repository(model, tables, cx),
        Page::Computer => computer(model, app, cx),
        Page::Account => account(model),
        Page::Hardware => hardware(model),
        Page::Drive => drive(model),
        Page::Disk => disk(model, tables, cx),
        Page::Confirm => confirm(model),
    };
    wizard(above, page(notice(model).into_iter().chain(parts)), foot)
}

fn page(parts: impl IntoIterator<Item = View>) -> View {
    column(parts).gap(12.0)
}

/// What a page is about, and what is on it.
type Parts = (View, Vec<View>);

/// At the left what is true about the disks, at the right what ends this page.
fn foot(model: &Model) -> Vec<View> {
    let status = label(ids::STATUS, model.status())
        .value(if model.has_written() {
            "changed"
        } else {
            "untouched"
        })
        .soft()
        .grow();
    let mut foot = vec![status];
    foot.extend(buttons(model));
    foot
}

fn buttons(model: &Model) -> Vec<View> {
    if model.installed.is_some() {
        let waiting = model.restarting.is_waiting();
        return vec![
            button(ids::RESTART, "Restart")
                .on_return()
                .disabled(waiting),
            button(ids::CANCEL, "Close").on_escape().disabled(waiting),
        ];
    }
    if let Some(work) = &model.work {
        if work.failed.is_none() {
            let text = if work.stopping {
                "Stopping…"
            } else {
                "Stop…"
            };
            return vec![button(ids::CANCEL, text).disabled(work.stopping)];
        }
        return vec![
            button(ids::OTHER_DISK, "Choose a disk…"),
            button(ids::RETRY, "Try again").on_return(),
            button(ids::CANCEL, "Close").on_escape(),
        ];
    }
    let (words, why) = if model.page() == Page::Confirm {
        ("Install…", model.obstacle())
    } else {
        ("Next >", model.obstacle_on(model.page()))
    };
    let [back, mut next, cancel] =
        wizard_buttons(ids::WINDOW, model.has_back(), words, why.is_none());
    if model.page() == Page::Confirm {
        next = next.id(ids::CONFIRM_INSTALL);
    }
    if let Some(why) = why {
        next = next.tooltip(why);
    }
    // A button of the page itself can have `Return`.
    next.is_default = own_button(model).is_none();
    vec![back, next, cancel]
}

/// The button inside of a page that comes before **Next**, once something is typed for it. `Return` uses it then.
fn own_button(model: &Model) -> Option<&'static str> {
    let secrets = model.locked_secrets();
    match model.page() {
        Page::Network if model.can_join() => Some(ids::NETWORK_JOIN),
        Page::Repository
            if (model.versions.ready().is_none() || model.has_new_words())
                && !model.address.trim().is_empty() =>
        {
            Some(ids::REPOSITORY_CONNECT)
        }
        Page::Drive
            if secrets && model.secrets.ready().is_none() && !model.recovery_key.is_empty() =>
        {
            Some(ids::SECRETS_OPEN)
        }
        _ => None,
    }
}

/// A button inside of a page.
fn inner(model: &Model, id: &'static str, text: &str) -> View {
    button(id, text).when(own_button(model) == Some(id), View::on_return)
}

fn notice(model: &Model) -> Option<View> {
    let notice = model.notice()?;
    let mut parts = vec![
        icon("warning", 16.0),
        paragraph(notice.text).id(ids::NOTICE).grow(),
    ];
    if notice.about.is_some() {
        parts.push(link(ids::NOTICE_SHOW, "Show"));
    }
    Some(
        row(parts)
            .gap(8.0)
            .paddings(6.0, 8.0, 6.0, 8.0)
            .surface(Part::Tip)
            .rigid(),
    )
}

/// What went wrong with something, and what to do.
fn trouble<T>(id: &str, load: &Load<T>) -> Option<View> {
    let trouble = load.trouble()?;
    let words = [trouble.message.as_str(), trouble.fix.as_str()];
    let words: Vec<&str> = words
        .into_iter()
        .filter(|words| !words.is_empty())
        .collect();
    Some(
        row([
            icon("error", 16.0).rigid(),
            paragraph(words.join(" ")).id(id).value("failed").grow(),
        ])
        .align(Align::Start)
        .gap(8.0)
        .rigid(),
    )
}

fn problem(id: &str, words: Option<String>) -> View {
    field_note(id, words.unwrap_or_default())
}

fn titles(apps: &[Program]) -> String {
    some_of(
        &apps
            .iter()
            .map(|app| app.title.as_str())
            .collect::<Vec<_>>(),
        4,
    )
}

fn desktop(model: &Model) -> Vec<View> {
    let (name, about) = match &model.drive {
        Load::Ready(drive) => (drive.offer.name.clone(), {
            let apps = &drive.offer.apps;
            let mut about = format!("On this drive. {}", count(apps.len(), "app", "apps"));
            if !apps.is_empty() {
                about.push_str(&format!(": {}", titles(apps)));
            }
            about
        }),
        Load::Failed(_) => ("The desktop on this drive".into(), "Can't be read.".into()),
        _ => (
            "The desktop on this drive".into(),
            "Reading the drive…".into(),
        ),
    };
    let choice = |id: &str, picture: &str, name: String, about: String, on: bool| {
        let beside = row([
            icon(picture, 32.0),
            column([text(name.as_str()).strong(), paragraph(about).soft()]).grow(),
        ])
        .gap(8.0)
        // Around the words, not around the radio button, which keeps room for its circle.
        .align(Align::Start)
        .paddings(0.0, 0.0, 6.0, 0.0)
        .grow();
        radio_with(id, &name, beside, on)
    };
    let mut parts = vec![
        text("Which desktop goes onto this computer?"),
        radios(
            "installer.source",
            "Desktop",
            [
                choice(
                    ids::SOURCE_DRIVE,
                    "usb",
                    name,
                    about,
                    model.source == Source::Drive,
                )
                .value(state_of(&model.drive)),
                choice(
                    ids::SOURCE_REPOSITORY,
                    "git",
                    "Your own, from your repository".into(),
                    "Connects to your Git host and brings your setup back.".into(),
                    model.source == Source::Repository,
                ),
            ],
        ),
    ];
    if model.source == Source::Drive
        && let Some(trouble) = trouble(ids::SOURCE_PROBLEM, &model.drive)
    {
        parts.push(trouble);
        parts.push(row([button(ids::SOURCE_AGAIN, "Try again")]));
    }
    if let Some(missing) = model
        .drive
        .ready()
        .map(|drive| drive.missing)
        .filter(|missing| *missing > 0)
        && model.source == Source::Drive
    {
        parts.push(paragraph(format!(
            "{} have to be downloaded first, so this needs a network.",
            size(missing)
        )));
    }
    parts.push(spacer());
    parts.push(
        paragraph("You can cancel until the last question, and this computer stays as it was.")
            .soft(),
    );
    parts
}

/// Before the first password: what the keys write, here and on the new computer.
fn keyboard(model: &Model, (chooser, tried): (Option<&Chooser>, &str), cx: &ViewCx) -> Parts {
    let above = banner(
        "keyboard",
        "Choose your keyboard",
        "Passwords are typed with it, and later the passphrase of the disk.",
    );
    let Some(chooser) = chooser else {
        return (above, Vec::new());
    };
    // With a notice above it, there is less room.
    let high = if model.notice().is_some() { 40.0 } else { 76.0 };
    let mut parts = vec![chooser.search(), chooser.rows(high, cx)];
    if let Some(picture) = chooser.picture(390.0) {
        parts.push(row([spacer(), picture, spacer()]));
    }
    let field = text_field(ids::KEYBOARD_TRY, tried).name("Type here to try it");
    parts.push(row([text("Type here to try it:").rigid(), field.grow()]).gap(8.0));
    let name = chooser.name().unwrap_or_default();
    let shown = model.layout();
    let shown = chooser.chosen().unwrap_or(&shown);
    let first = model.first_layout_with(shown);
    let words = if first != *shown {
        let first = Layouts::here().name(&first);
        format!(
            "{name} has no Latin letters, so {first} comes first: for your login name and the passphrase. Super+Space changes over."
        )
    } else if model.layout_is_from_the_repository() && *shown == model.layout() {
        format!("{name} is from your repository. {}", chooser.yellow())
    } else {
        format!("{} You can add more layouts later.", chooser.yellow())
    };
    parts.push(paragraph(words).id(ids::KEYBOARD_NOTE).soft());
    (above, parts)
}

fn network(model: &Model, tables: &Tables, cx: &ViewCx) -> Parts {
    let above = banner(
        "wifi",
        "Connect to a network",
        match model.source {
            Source::Drive => "A part of this desktop has to be downloaded first.",
            Source::Repository => "Your desktop comes from your repository.",
        },
    );
    let networks = model.wifi_networks();
    let picked = networks
        .iter()
        .position(|wifi| Some(&wifi.id) == model.picked_network.as_ref());
    let has_wifi = model
        .network
        .as_ref()
        .is_some_and(|network| network.wifi.is_some());
    let connected = networks.iter().find(|wifi| wifi.link == Link::On);
    let state = match &model.network {
        None => "Looking for networks…".to_string(),
        Some(network) => match (network.online, connected) {
            (Online::SignIn, _) => {
                "This network wants a sign-in first. Open any web page in Firefox, then come back."
                    .into()
            }
            (Online::Yes | Online::Local, Some(wifi)) => format!("Connected through {}", wifi.name),
            (Online::Yes | Online::Local, None) => "Connected through a cable".into(),
            (Online::Connecting, _) => "Connecting…".into(),
            (Online::No, _) if !network.available => "The network service isn't running.".into(),
            (Online::No, _) if has_wifi => {
                "Not connected. Choose a network, or plug in a cable.".into()
            }
            (Online::No, _) => {
                "Not connected. There is no Wi-Fi in this computer, so plug in a cable.".into()
            }
        },
    };
    let mut parts = vec![
        paragraph(state)
            .id(ids::NETWORK_STATE)
            .value(if model.is_online() {
                "online"
            } else {
                "offline"
            }),
    ];
    if has_wifi {
        parts.push(
            List::new(ids::NETWORK_LIST, networks.len())
                .tells_use()
                .name("Wi-Fi networks")
                .columns(tables.get(ids::NETWORK_LIST))
                .selection(&Selection::maybe(picked))
                .show(cx, |at| {
                    let wifi = &networks[at];
                    let state = match (wifi.link, wifi.security) {
                        (Link::On, _) => "Connected",
                        (Link::Connecting, _) => "Connecting…",
                        _ if wifi.saved => "Known",
                        (_, Security::Open) => "Open",
                        (_, Security::Password) => "Needs a password",
                        (_, Security::Login) => "Needs a name and a password",
                    };
                    let secured = wifi.security != Security::Open;
                    let words = signal_words(wifi.waves, secured);
                    let waves = wifi
                        .waves
                        .map(|waves| icon(format!("tray-wifi-{}", waves.min(3)), 16.0));
                    let signs = row([sign(secured.then(|| icon("secured", 16.0))), sign(waves)])
                        .role(Kit::Image)
                        .tooltip(words.as_str())
                        .name(words);
                    let cells = [item_name(wifi.name.as_str()), signs, text(state)];
                    tables
                        .get(ids::NETWORK_LIST)
                        .row(cx, cells)
                        .id(ids::network(&wifi.id))
                        .name(wifi.name.as_str())
                        .value(if wifi.link == Link::On {
                            "connected"
                        } else {
                            ""
                        })
                })
                .surface(Part::Sunk)
                .bar_when_needed()
                .grow(),
        );
    }
    let look_again = button(ids::NETWORK_LOOK, "Look again").disabled(model.looking.is_waiting());
    let Some(wifi) = model.picked().filter(|wifi| wifi.link != Link::On) else {
        if has_wifi {
            parts.push(row([spacer(), look_again]));
        }
        return (above, parts);
    };
    let waiting = model.joining.is_waiting();
    let connect = inner(
        model,
        ids::NETWORK_JOIN,
        if waiting { "Connecting…" } else { "Connect" },
    )
    .enabled(model.can_join());
    let words = match wifi.security {
        Security::Password if !wifi.saved => {
            password_field(ids::NETWORK_PASSWORD, model.network_password.expose())
                .name("Password")
                .hint("Password")
                .grow()
        }
        Security::Login if !wifi.saved => {
            paragraph("Doma can't set up a network that wants a name of your own. Use another one.")
                .soft()
                .grow()
        }
        Security::Open => paragraph("Others nearby can read what isn't encrypted by itself.")
            .soft()
            .grow(),
        _ => text("This computer knows it.").soft().grow(),
    };
    let mut inside = vec![row([words, connect]).gap(9.0)];
    inside.extend(trouble("installer.network.problem", &model.joining));
    parts.push(group(
        "installer.network.picked",
        wifi.name.as_str(),
        inside,
    ));
    (above, parts)
}

fn repository(model: &Model, tables: &Tables, cx: &ViewCx) -> Parts {
    let key = match &model.key {
        Load::Ready(key) => key.clone(),
        Load::Failed(trouble) => trouble.message.clone(),
        _ => "Making a key…".into(),
    };
    let waiting = model.versions.is_waiting();
    // The words have opened the repository, so nobody has to add this key right now.
    let is_open = model.versions.ready().is_some() && !model.words.is_empty();
    let own_key = (!is_open).then(|| {
        group(
            "installer.key",
            "Key of this computer",
            [
                paragraph(
                    "Your Git host lets this computer in once it knows this key. Add it to your account there, or type your 24 words \
                     if they may read the repository.",
                ),
                row([
                    icon("key", 32.0),
                    column(
                        words::key_lines(&key)
                            .into_iter()
                            .map(|line| text(line).text(Type::Mono))
                            .collect::<Vec<_>>(),
                    )
                    .id(ids::REPOSITORY_KEY)
                    .role(Kit::Label)
                    .name(key.as_str())
                    .value(state_of(&model.key))
                    .grow(),
                    button(ids::REPOSITORY_COPY_KEY, "Copy").enabled(model.key.ready().is_some()),
                ])
                .gap(10.0),
            ],
        )
    });
    let mut parts = vec![
        row([
            text("Address:").rigid(),
            text_field(ids::REPOSITORY_ADDRESS, model.address.as_str())
                .name("Address")
                .hint("git@codeberg.org:you/doma-profile.git")
                .grow(),
            inner(
                model,
                ids::REPOSITORY_CONNECT,
                if waiting { "Connecting…" } else { "Connect" },
            )
            .enabled(!waiting && !model.address.trim().is_empty()),
        ])
        .gap(10.0),
        row([
            text("24 words:").rigid(),
            password_field(ids::REPOSITORY_WORDS, model.words.expose())
                .name("24 words")
                .hint("From your paper, if you have it here. They bring the entries of Doma Keys, too")
                .when(waiting, View::read_only)
                .grow(),
        ])
        .gap(10.0),
    ];
    parts.splice(0..0, own_key);
    parts.extend(keys_there(model));
    if let Some(trouble) = trouble(ids::REPOSITORY_STATE, &model.versions)
        .or_else(|| trouble(ids::REPOSITORY_STATE, model.repository_offer()))
    {
        parts.push(trouble);
        if !model.is_online() {
            parts.push(row([button(ids::NETWORK_SHOW, "Networks…")]));
        }
    }
    let versions = model.versions.ready().map_or(&[][..], Vec::as_slice);
    let picked = versions
        .iter()
        .position(|version| Some(&version.id) == model.version.as_ref());
    parts.push(
        List::new(ids::REPOSITORY_VERSIONS, versions.len())
            .name("Versions")
            .columns(tables.get(ids::REPOSITORY_VERSIONS))
            .selection(&Selection::maybe(picked))
            .show(cx, |at| {
                let version = &versions[at];
                let cells = [
                    item_name(version.message.as_str()),
                    text(version.when.as_str()),
                    text(version.computer.as_str()),
                ];
                tables
                    .get(ids::REPOSITORY_VERSIONS)
                    .row(cx, cells)
                    .id(ids::version(&version.id))
                    .name(version.message.as_str())
            })
            .surface(Part::Sunk)
            .bar_when_needed()
            .min_height(64.0)
            .grow(),
    );
    let above = banner(
        "git",
        "Where is your profile?",
        "Doma brings your desktop back from your Git host.",
    );
    (above, parts)
}

fn computer(model: &Model, app: &Selection, cx: &ViewCx) -> Parts {
    let Some(offer) = model.offer() else {
        let above = banner("computer", "Which computer is this?", "");
        return (above, vec![text("Reading the profile…").soft()]);
    };
    let known = &offer.computers[..];
    let above = match known {
        [] => banner(
            "computer",
            "What is this computer called?",
            "Other computers in your network see this name.",
        ),
        _ if offer.independent => banner(
            "computer",
            "Which computer is this?",
            "Start a new setup or bring one back from your repository.",
        ),
        [one] => banner(
            "computer",
            format!("This computer takes the place of {}", one.name),
            "It gets the name, the apps and the settings from your repository.",
        ),
        _ => banner(
            "computer",
            "Whose place does this computer take?",
            "It gets the name, the apps and the settings of that one.",
        ),
    };
    let mut parts = Vec::new();
    let name = row([
        text("Name:").rigid(),
        text_field(ids::COMPUTER_NAME, model.computer_name())
            .name("Name")
            .grow()
            .width(170.0),
        problem(ids::COMPUTER_NAME_PROBLEM, model.computer_name_problem()).grow(),
    ])
    .gap(10.0);
    if offer.independent && !known.is_empty() {
        parts.push(radios(
            "installer.computer.setup",
            "Setup",
            [
                radio(
                    ids::COMPUTER_NEW,
                    "Set up a new computer",
                    model.known.is_none(),
                ),
                radio(
                    ids::COMPUTER_REPLACE,
                    "Replace a computer in my repository",
                    model.known.is_some(),
                ),
            ],
        ));
    }
    if model.known.is_some() && (offer.independent || known.len() > 1) {
        let beside = |name: &str, about: String| {
            column([text(name).strong(), text(about).soft()])
                .paddings(0.0, 0.0, 6.0, 0.0)
                .grow()
        };
        let choices = known.iter().map(|known| {
            let on = model.known.as_ref() == Some(&known.name);
            let beside = beside(&known.name, known.detail.clone());
            radio_with(ids::computer(&known.name), &known.name, beside, on)
        });
        // As high as its lines. A few fit, and with more, only this part scrolls.
        let list =
            radios("installer.computer.which", "Computer", choices).paddings(6.0, 8.0, 0.0, 8.0);
        parts.push(
            scroll("installer.computers", list)
                .surface(Part::Sunk)
                .bar_when_needed()
                .max_height(154.0)
                .share(0.0)
                .rigid(),
        );
    }
    if let Some(name) = &model.known {
        let words = format!(
            "This replaces {name}. The old computer will no longer be able to push changes."
        );
        parts.push(paragraph(words).id(ids::COMPUTER_PLACE));
    } else {
        parts.push(name);
    }
    let apps = model.offered_apps();
    let title = if model.known.is_some() {
        "Its apps"
    } else {
        "Apps it should have"
    };
    let line = |at: usize| {
        let app = &apps[at];
        if model.known.is_some() {
            return row([text(app.title.as_str()).grow()])
                .paddings(0.0, 8.0, 0.0, 8.0)
                .id(ids::app(&app.name))
                .name(app.title.as_str());
        }
        let tick = Tick::view(
            ids::app(&app.name),
            app.title.as_str(),
            model.has_app(&app.name),
        );
        row([tick.grow()]).paddings(0.0, 8.0, 0.0, 8.0)
    };
    let nobody = Selection::none();
    let app = if model.known.is_some() { &nobody } else { app };
    let list = List::new(ids::COMPUTER_APPS, apps.len())
        .name(title)
        .selection(app)
        .show(cx, line)
        .surface(Part::Sunk)
        .bar_when_needed()
        .min_height(64.0)
        .grow();
    parts.push(column([text(format!("{title}:")), list]).gap(4.0).grow());
    (above, parts)
}

fn account(model: &Model) -> Parts {
    let mut pairs = Vec::new();
    if model.account_is_known() {
        let name = model.full_name();
        let who = if name.is_empty() {
            model.login().to_string()
        } else {
            format!("{name} ({})", model.login())
        };
        pairs.push(("Name:", label(ids::ACCOUNT_LOGIN, who).value(model.login())));
    } else {
        pairs.push((
            "Name:",
            text_field(ids::ACCOUNT_FULL_NAME, model.full_name())
                .name("Name")
                .hint("Your name")
                .grow(),
        ));
        pairs.push((
            "Short name:",
            text_field(ids::ACCOUNT_LOGIN, model.login())
                .name("Short name")
                .grow(),
        ));
        let shown = model
            .login_problem()
            .filter(|_| !model.full_name().is_empty() || !model.login().is_empty());
        pairs.push(("", problem(ids::ACCOUNT_LOGIN_PROBLEM, shown)));
    }
    let password = model
        .password_problem()
        .filter(|_| !model.password_again.is_empty());
    pairs.extend([
        (
            "Password:",
            password_field(ids::ACCOUNT_PASSWORD, model.password.expose())
                .name("Password")
                .grow(),
        ),
        (
            "Again:",
            password_field(ids::ACCOUNT_REPEAT, model.password_again.expose())
                .name("Password again")
                .grow(),
        ),
        (
            "",
            problem(ids::ACCOUNT_PASSWORD_PROBLEM, password.map(String::from)),
        ),
    ]);
    let above = banner(
        "person",
        "Who uses this computer?",
        "Doma makes an account with this name and password.",
    );
    let parts = vec![
        form(pairs).max_width(400.0),
        note(
            "You type the password to sign in and to unlock the screen. After that, Doma doesn't ask for it again.",
        ),
    ];
    (above, parts)
}

fn hardware(model: &Model) -> Parts {
    let found = model
        .hardware
        .ready()
        .map(|hardware| hardware.model.as_str());
    let above = banner(
        "laptop",
        "Does Doma run on this computer?",
        found.unwrap_or("Doma looks at what is in it."),
    );
    let mut parts = Vec::new();
    match &model.hardware {
        Load::Ready(hardware) => {
            let lines = hardware.checks.iter().map(|check| {
                let (mark, value) = match check.verdict {
                    Verdict::Fine => (tick(), "fine"),
                    Verdict::Careful => (icon("warning", 16.0), "careful"),
                    Verdict::Stops => (icon("error", 16.0), "stops"),
                };
                let mut words = vec![text(check.found.as_str())];
                if !check.fix.is_empty() {
                    words.push(paragraph(check.fix.as_str()).soft());
                }
                row([
                    mark.rigid(),
                    text(check.name.as_str()).width(136.0).rigid(),
                    column(words).grow(),
                ])
                .align(Align::Start)
                .gap(6.0)
                .paddings(2.0, 6.0, 2.0, 4.0)
                .id(ids::hardware(&check.key))
                .role(Kit::ListItem)
                .name(format!("{}: {}", check.name, check.found))
                .value(value)
            });
            let list = column(lines.collect::<Vec<_>>()).paddings(2.0, 0.0, 2.0, 0.0);
            parts.push(
                scroll(ids::HARDWARE_LIST, list)
                    .surface(Part::Sunk)
                    .bar_when_needed()
                    .grow(),
            );
        }
        Load::Failed(_) => {
            parts.extend(trouble(ids::HARDWARE_LIST, &model.hardware));
            parts.push(spacer());
        }
        _ => {
            let words = model
                .hardware
                .progress()
                .map(|progress| progress.text.clone())
                .unwrap_or_default();
            let words = if words.is_empty() {
                "Looking at the hardware…".into()
            } else {
                words
            };
            parts.push(label(ids::HARDWARE_LIST, words).value("waiting").soft());
            parts.push(spacer());
        }
    }
    parts.push(row([
        spacer(),
        button(ids::HARDWARE_AGAIN, "Check again").disabled(model.hardware.is_waiting()),
    ]));
    (above, parts)
}

fn drive(model: &Model) -> Parts {
    let far = model.needs_network();
    let above = if far {
        banner(
            "downloads",
            "Download and check everything",
            "Nothing is written to a disk of this computer.",
        )
    } else {
        banner(
            "usb",
            "Is everything on the drive in order?",
            "Doma checks every file before it installs one.",
        )
    };
    let mut parts = Vec::new();
    match &model.verified {
        Load::Ready(()) => parts.push(
            row([
                tick(),
                label(ids::DRIVE_STATE, "Everything is there and in order.")
                    .value("ready")
                    .grow(),
            ])
            .gap(8.0),
        ),
        Load::Failed(why) => {
            parts.extend(trouble(ids::DRIVE_STATE, &model.verified));
            let mut buttons = vec![button(ids::DRIVE_AGAIN, "Try again")];
            if why.kind == TroubleKind::Network {
                buttons.push(button(ids::NETWORK_SHOW, "Networks…"));
            }
            parts.push(row(buttons).gap(9.0));
        }
        load => {
            let progress_now = load.progress().cloned().unwrap_or_default();
            let words = if progress_now.text.is_empty() {
                "Checking…".into()
            } else {
                progress_now.text
            };
            parts.push(
                column([
                    label(ids::DRIVE_STATE, words).value("waiting"),
                    progress(ids::DRIVE_PROGRESS, "Check", progress_now.percent),
                ])
                .gap(6.0),
            );
        }
    }
    if far {
        let place =
            "The download goes to the free space of your drive, not to a disk of this computer.";
        let words = match model.source {
            Source::Drive => {
                format!("{place} This desktop then has the apps, so you can try them.")
            }
            Source::Repository => place.into(),
        };
        parts.push(note(words));
    }
    if model.locked_secrets() {
        let waiting = model.secrets.is_waiting();
        let mut inside = Vec::new();
        if model.secrets.ready().is_some() {
            inside.push(
                row([
                    tick(),
                    label(ids::SECRETS_STATE, "Open. This computer can read them.")
                        .value("ready")
                        .grow(),
                ])
                .gap(8.0),
            );
        } else {
            inside.push(paragraph(
                "Passwords and encrypted files in your repository are still locked. The recovery key opens them. \
                 You can also type it in later, in Control Panel.",
            ));
            inside.push(
                row([
                    password_field(ids::SECRETS_KEY, model.recovery_key.expose())
                        .name("Recovery key")
                        .hint("Recovery key")
                        .when(waiting, View::read_only)
                        .grow(),
                    inner(
                        model,
                        ids::SECRETS_OPEN,
                        if waiting { "Opening…" } else { "Open" },
                    )
                    .disabled(waiting || model.recovery_key.is_empty()),
                ])
                .gap(9.0),
            );
            inside.extend(trouble(ids::SECRETS_STATE, &model.secrets));
        }
        parts.push(group("installer.secrets", "Your secrets", inside));
    }
    if model.can_push() {
        let push = check_box(
            ids::REPOSITORY_PUSH,
            "Put this installation into it, with its hardware and its key",
            model.pushes(),
        );
        parts.push(group("installer.push", "Your repository", [push]));
    }
    (above, parts)
}

/// What the words have shown of Doma Keys.
fn keys_there(model: &Model) -> Vec<View> {
    let state = |words: String| label(ids::REPOSITORY_KEYS, words).wrapped();
    match &model.keys {
        Load::Idle => Vec::new(),
        Load::Waiting(..) => vec![state("Looking for the entries of Doma Keys…".into()).soft()],
        Load::Failed(_) => trouble(ids::REPOSITORY_KEYS, &model.keys)
            .into_iter()
            .collect(),
        Load::Ready(None) => {
            vec![state("This repository has no entries of Doma Keys.".into()).soft()]
        }
        Load::Ready(Some(there)) => {
            let mut said = count(there.entries, "entry", "entries");
            if !there.when.is_empty() {
                said.push_str(&format!(", last changed on {} by {}", there.when, there.by));
            }
            let computers: Vec<&str> = there.computers.iter().map(String::as_str).collect();
            let computers = format!(
                "{said}. They are for {}, and for this computer from now on.",
                some_of(&computers, 4)
            );
            let bring = check_box(
                ids::REPOSITORY_BRING,
                "These computers are all mine. Bring the entries of Doma Keys",
                model.wants_keys(),
            );
            let stranger = (!there.is_vouched).then(|| {
                paragraph(
                    "None of these computers has made this set. It could be from somebody else.",
                )
                .ink(Paint::Warn)
            });
            [state(computers), bring]
                .into_iter()
                .chain(stranger)
                .collect()
        }
    }
}

fn disk(model: &Model, tables: &Tables, cx: &ViewCx) -> Parts {
    let above = banner(
        "disk",
        "Where should Doma go?",
        "Doma takes the whole disk. It can't share one with another system.",
    );
    let mut parts = Vec::new();
    let disks = model.disks.ready().map_or(&[][..], Vec::as_slice);
    let picked = disks.iter().position(|disk| Some(disk) == model.disk());
    match &model.disks {
        Load::Failed(_) => parts.extend(trouble(ids::DISK_LIST, &model.disks)),
        Load::Ready(disks) if disks.is_empty() => {
            parts.push(label(ids::DISK_LIST, "There is no disk in this computer.").value("empty"));
        }
        _ => {}
    }
    if !disks.is_empty() || model.disks.is_waiting() {
        let columns = tables.get(ids::DISK_LIST);
        parts.push(
            List::new(ids::DISK_LIST, disks.len())
                .name("Disks")
                .columns(columns)
                .selection(&Selection::maybe(picked))
                .show(cx, |at| disk_row(&disks[at], at, columns, cx))
                .surface(Part::Sunk)
                .bar_when_needed()
                .min_height(80.0)
                .grow(),
        );
    }
    if let Some(disk) = model.disk() {
        parts.push(pieces(ids::DISK_NOW, "Now", &disk.parts, disk.bytes));
        match &model.plan {
            Load::Ready(plan) => parts.push(pieces(
                ids::DISK_PLAN,
                "Afterwards",
                &plan.parts,
                disk.bytes,
            )),
            Load::Failed(_) => parts.extend(trouble(ids::DISK_PLAN, &model.plan)),
            _ => parts.push(
                label(ids::DISK_PLAN, "Working out the plan…")
                    .value("waiting")
                    .soft(),
            ),
        }
    } else {
        parts.push(row([
            spacer(),
            button(ids::DISK_AGAIN, "Look again").disabled(model.disks.is_waiting()),
        ]));
    }
    (above, parts)
}

fn disk_row(disk: &Disk, at: usize, columns: &Columns, cx: &ViewCx) -> View {
    let fine = disk.refused.is_none();
    let now = disk.refused.clone().unwrap_or_else(|| contents(disk));
    let picture = if disk.removable { "usb" } else { "disk" };
    let cells = [
        named(picture, disk.model.as_str(), false),
        text(size(disk.bytes)),
        text(now),
    ];
    columns
        .row(
            cx,
            cells.map(|cell| cell.when(!fine, |cell| cell.ink(Paint::InkOff))),
        )
        .id(ids::disk(at))
        .name(format!("{}, {}", disk.model, size(disk.bytes)))
        .value(if fine { "" } else { "refused" })
}

/// A disk from its first part to its last, each with its name and its size, and as wide as its share.
fn pieces(id: &str, title: &str, parts: &[Piece], all: u64) -> View {
    // Beside the largest there is room to say what is in it.
    let most = parts.iter().map(|piece| piece.bytes).max();
    let of_all = |piece: &Piece| piece.bytes as f32 / all.max(1) as f32 * 100.0;
    // Even the smallest has room for its name, as long as there are few.
    let least = (310.0 / parts.len().max(1) as f32).clamp(24.0, 120.0);
    let words: Vec<String> = parts
        .iter()
        .map(|piece| {
            let what = format!("{}, {}", piece.name, size(piece.bytes));
            if piece.detail.is_empty() {
                what
            } else {
                format!("{what}: {}", piece.detail)
            }
        })
        .collect();
    let boxes = parts
        .iter()
        .zip(&words)
        .enumerate()
        .map(|(at, (piece, words))| {
            let strip = if piece.free {
                Paint::Shadow
            } else {
                Paint::Select
            };
            let mut about = size(piece.bytes);
            if Some(piece.bytes) == most && !piece.detail.is_empty() {
                about = format!("{about}. {}", piece.detail);
            }
            let inside = column([
                fill(strip).height(6.0),
                column([
                    text(piece.name.as_str()).when(!piece.free, View::strong),
                    text(about),
                ])
                .paddings(3.0, 5.0, 4.0, 5.0),
            ])
            .grow();
            let line = (at > 0).then(|| fill(Paint::Shadow).width(1.0));
            row(line.into_iter().chain([inside]))
                .align(Align::Stretch)
                .share(of_all(piece))
                .min_width(least)
                .clip()
                .tooltip(words.as_str())
        });
    let boxes: Vec<View> = if parts.is_empty() {
        vec![text("Nothing is on it.").paddings(0.0, 6.0, 0.0, 6.0)]
    } else {
        boxes.collect()
    };
    let words = if words.is_empty() {
        "Nothing is on it.".into()
    } else {
        words.join(" · ")
    };
    row([
        column([text(title), text(size(all))])
            .justify(Justify::Center)
            .paddings(0.0, 6.0, 0.0, 6.0)
            .width(84.0)
            .rigid()
            .surface(Part::HeaderCell),
        row(boxes).align(Align::Stretch).grow(),
    ])
    .align(Align::Stretch)
    .height(50.0)
    .rigid()
    .surface(Part::Sunk)
    .id(id)
    .role(Kit::Label)
    .name(words)
}

fn confirm(model: &Model) -> Parts {
    let offer = model.offer();
    let name = model
        .selected()
        .map(|computer| computer.title.as_str())
        .or_else(|| offer.map(|o| o.name.as_str()))
        .unwrap_or_default();
    let from = match model.source {
        Source::Drive => "from this drive".to_string(),
        Source::Repository => "from your repository".into(),
    };
    let computer = match &model.known {
        Some(name) => format!("{name}, in the place of the one before"),
        None => model.computer_name().to_string(),
    };
    let disk = model.disk();
    let gone = disk.map(contents).unwrap_or_default();
    let line = |words: String| text(words).grow();
    let mut pairs = vec![
        ("Desktop:", line(format!("{name}, {from}"))),
        ("Computer:", line(computer)),
        ("Signs in:", line(model.login().to_string())),
        (
            "Disk:",
            line(
                disk.map(|disk| format!("{}, {}", size(disk.bytes), disk.model))
                    .unwrap_or_default(),
            )
            .strong(),
        ),
        ("Erases:", line(gone).ink(Paint::No)),
    ];
    if let Some(version) = model.pushed_version() {
        let words = format!("“{version}” to your repository");
        pairs.push((
            "Pushes:",
            label(ids::CONFIRM_PUSH, words).value("pushes").grow(),
        ));
    }
    let keyboard = Layouts::here().name(&model.first_layout());
    let mut inside = vec![check_box(
        ids::CONFIRM_ENCRYPT,
        "Encrypt the disk, so that nobody can read it without the passphrase",
        model.encrypted(),
    )];
    if model.encrypted() {
        let shown = model
            .passphrase_problem()
            .filter(|_| !model.passphrase_again.is_empty())
            .map(String::from);
        let hint =
            shown.or_else(|| words::weak_passphrase(model.passphrase.expose()).map(String::from));
        inside.push(form([
            (
                "Passphrase:",
                password_field(ids::CONFIRM_PASSPHRASE, model.passphrase.expose())
                    .name("Passphrase")
                    .grow(),
            ),
            (
                "Again:",
                password_field(ids::CONFIRM_REPEAT, model.passphrase_again.expose())
                    .name("Passphrase again")
                    .grow(),
            ),
            ("", problem(ids::CONFIRM_PROBLEM, hint)),
        ]));
        let typed = format!(
            "You type it whenever the computer starts, with the keyboard layout {keyboard}. Nobody can recover it."
        );
        inside.push(note(typed));
    } else {
        inside.push(
            row([
                icon("warning", 16.0),
                text("Whoever has the disk can then read everything on it."),
            ])
            .gap(8.0),
        );
    }
    let above = banner(
        "installer",
        "Ready to install",
        "Look at it once more. The disk is erased after this page.",
    );
    let summary = form(pairs)
        .line_gap(2.0)
        .id(ids::CONFIRM_SUMMARY)
        .role(Kit::Group)
        .name("Summary");
    let parts = vec![
        column([summary])
            .paddings(6.0, 8.0, 6.0, 8.0)
            .surface(Part::Sunk)
            .rigid(),
        group("installer.encryption", "Encryption", inside),
    ];
    (above, parts)
}

fn working(model: &Model, work: &Work) -> Parts {
    let above = banner(
        "installer",
        "Installing Doma",
        "Leave the drive in and the computer switched on. This takes a few minutes.",
    );
    let now = if work.progress.text.is_empty() {
        "Beginning…"
    } else {
        work.progress.text.as_str()
    };
    let bar = column([
        label(ids::PROGRESS, now).value(work_value(work)),
        progress(
            ids::PROGRESS_BAR,
            words::step(work.step),
            work.progress.percent,
        ),
    ])
    .gap(6.0);
    (above, vec![steps(model), gap(4.0), bar])
}

/// What the installation does, with a tick beside what is done and an arrow beside what it is at.
fn steps(model: &Model) -> View {
    let lines = model.outline().into_iter().filter(|line| line.writes);
    column(lines.map(|line| step(&line)))
        .id(ids::STEPS)
        .role(Kit::List)
        .name("Steps")
        .rigid()
}

fn step(line: &Outline) -> View {
    let mark = match line.mark {
        Mark::Done => tick(),
        Mark::Trouble => icon("error", 16.0),
        Mark::Busy(_) => sign(Some(glyph("right"))),
        Mark::Ahead => sign(None),
    };
    row([
        mark,
        text(line.title).when(line.current, View::strong).grow(),
    ])
    .gap(6.0)
    .height(20.0)
    .id(ids::step(line.key))
    .role(Kit::ListItem)
    .name(line.title)
    .value(line.mark.value())
    .selected(line.current)
}

fn failed(model: &Model, work: &Work, why: &Trouble) -> Parts {
    let about = if model.has_written() {
        format!(
            "{} has been erased, and there is no complete system on it.",
            work.disk().model
        )
    } else {
        "This computer is as it was.".into()
    };
    let above = banner("error", "Doma isn't installed", about);
    let mut parts = vec![
        steps(model),
        column([paragraph(why.message.as_str())
            .id(ids::PROGRESS)
            .value("failed")])
        .children((!why.fix.is_empty()).then(|| paragraph(why.fix.as_str())))
        .gap(4.0)
        .rigid(),
    ];
    if !why.details.is_empty() {
        let show = if model.details {
            "Hide details"
        } else {
            "Show details"
        };
        parts.push(
            row([
                button(ids::DETAILS_SHOW, show),
                button(ids::DETAILS_COPY, "Copy"),
            ])
            .gap(6.0),
        );
        if model.details {
            parts.push(
                long_text(ids::DETAILS, why.details.as_str())
                    .name("Details")
                    .text(Type::Mono)
                    .grow(),
            );
        }
    }
    (above, parts)
}

fn work_value(work: &Work) -> &'static str {
    match (work.stopping, work.step) {
        (true, _) => "stopping",
        (_, crate::engine::Step::Partition) => "partition",
        (_, crate::engine::Step::SetUp) => "set-up",
        (_, crate::engine::Step::Install) => "install",
    }
}

fn done(model: &Model) -> View {
    let mut parts = vec![
        label("installer.done", "Doma is installed")
            .text(Type::Heading)
            .role(Kit::Heading)
            .value("done"),
        paragraph(format!(
            "{} is ready. Take the drive out when the screen goes dark.",
            model.computer_name()
        )),
    ];
    if model.encrypted() {
        parts.push(paragraph(
            "It starts with a question for the passphrase of the disk, and then for your password.",
        ));
    }
    if model
        .installed
        .as_ref()
        .is_some_and(|installed| installed.locked)
    {
        parts.push(section(ids::LOCKED, "Your passwords and encrypted files are still locked", [
            paragraph(
                "Your recovery key opens them: in Control Panel, under Users and Passwords. Until then, Doma works without them.",
            ),
        ]));
    }
    if let Some(notes) = model
        .installed
        .as_ref()
        .map(notes)
        .filter(|notes| !notes.is_empty())
    {
        let lines: Vec<View> = notes.into_iter().map(paragraph).collect();
        parts.push(section(
            "installer.good-to-know",
            "Good to know",
            [column(lines)
                .gap(6.0)
                .id(ids::NOTES)
                .role(Kit::Group)
                .name("Notes")],
        ));
    }
    if let Some(trouble) = trouble("installer.restart.problem", &model.restarting) {
        parts.push(trouble);
    }
    page(parts)
}

fn notes(installed: &Installed) -> Vec<String> {
    let named =
        |paths: &[String]| some_of(&paths.iter().map(String::as_str).collect::<Vec<_>>(), 2);
    let mut notes = Vec::new();
    if !installed.skipped.is_empty() {
        notes.push(format!(
            "{} stayed in the repository, because another file has the same name: {}.",
            count(installed.skipped.len(), "file", "files"),
            named(&installed.skipped)
        ));
    }
    notes.extend(installed.notes.iter().take(5).cloned());
    notes
}

/// The questions, as every question in Doma: a message box, and the careful answer is the default.
pub fn question(model: &Model, question: &Question) -> View {
    let (picture, title, more, yes, no) = match question {
        Question::Erase(disk) => (
            "warning",
            format!("Erase {}, {}?", disk.model, size(disk.bytes)),
            match contents(disk).as_str() {
                "Empty" => "Nothing is on it now.".to_string(),
                there => format!("This is on it now: {there}. It will be gone, and nobody can bring it back."),
            },
            "Erase and install",
            "Cancel",
        ),
        Question::Stop if model.has_written() => (
            "warning",
            "Stop in the middle?".into(),
            "The disk isn't complete then, and this computer can't start from it until you install something.".into(),
            "Stop",
            "Go on",
        ),
        Question::Stop => (
            "warning",
            "Stop here?".into(),
            "Nothing has been written yet, so the computer stays as it was.".into(),
            "Stop",
            "Go on",
        ),
    };
    alert(
        ids::QUESTION,
        picture,
        title,
        more,
        [
            button(ids::QUESTION_YES, yes),
            button(ids::QUESTION_NO, no).on_return().on_escape(),
        ],
    )
}
