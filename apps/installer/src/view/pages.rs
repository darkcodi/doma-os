//! What each page shows.

use super::parts::{Tick, form, group, progress};
use super::state_of;
use crate::engine::{
    App as Program, Disk, Installed, Part as Piece, Trouble, TroubleKind, Verdict,
};
use crate::ids;
use crate::model::{Load, Model, Page, Question, Source, Work};
use crate::words::{self, contents, count, size, some_of};
use doma_platform::network::{Link, Online, Security};
use doma_toolkit::*;

/// What has the keyboard when a page opens. `Return` goes on from all of them, once the page is done.
pub fn first_field(model: &Model) -> &'static str {
    match model.page() {
        Page::Desktop if model.source == Source::Drive => ids::SOURCE_DRIVE,
        Page::Desktop => ids::SOURCE_REPOSITORY,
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
        Page::Desktop if wrong(model.files.trouble()) => Some(ids::FILES_PASSPHRASE),
        Page::Network if wrong(model.joining.trouble()) => Some(ids::NETWORK_PASSWORD),
        Page::Drive if wrong(model.secrets.trouble()) => Some(ids::SECRETS_KEY),
        _ => None,
    }
}

/// `app` is where the keyboard is in the list of apps.
pub fn page(model: &Model, app: &Selection, cx: &ViewCx) -> View {
    let look = cx.look();
    if model.installed.is_some() {
        return done(model, look);
    }
    if let Some(work) = &model.work {
        return working(model, work, look);
    }
    let parts = match model.page() {
        Page::Desktop => desktop(model),
        Page::Network => network(model, cx),
        Page::Repository => repository(model, cx),
        Page::Computer => computer(model, app, cx),
        Page::Account => account(model),
        Page::Hardware => hardware(model),
        Page::Drive => drive(model),
        Page::Disk => disk(model, cx),
        Page::Confirm => confirm(model),
    };
    column(parts).gap(look.size.settings.gap).grow()
}

/// The lower right corner: what ends this page.
pub fn buttons(model: &Model) -> Vec<View> {
    if model.installed.is_some() {
        let waiting = model.restarting.is_waiting();
        return vec![
            button(ids::CANCEL, "Close").on_escape().disabled(waiting),
            button(ids::RESTART, "Restart")
                .on_return()
                .disabled(waiting),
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
            button(ids::CANCEL, "Close").on_escape(),
            button(ids::OTHER_DISK, "Choose a disk…"),
            button(ids::RETRY, "Try again").on_return(),
        ];
    }
    let own = own_button(model).is_some();
    let last = model.page() == Page::Confirm;
    let (next, why) = if last {
        (button(ids::CONFIRM_INSTALL, "Install…"), model.obstacle())
    } else {
        (button(ids::NEXT, "Next"), model.obstacle_on(model.page()))
    };
    let next = next.disabled(why.is_some());
    let next = match why {
        Some(why) => next.tooltip(why),
        None => next,
    };
    vec![
        button(ids::CANCEL, "Cancel").on_escape(),
        button(ids::BACK, "Back").disabled(!model.has_back()),
        next.when(!own, View::on_return),
    ]
}

/// The button inside of a page that comes before **Next**, once something is typed for it. `Return` uses it then.
fn own_button(model: &Model) -> Option<&'static str> {
    let files = model.locked_files().is_some_and(|files| files.encrypted) && !model.files_left_out;
    let secrets = model.offer().is_some_and(|offer| offer.locked_secrets);
    match model.page() {
        Page::Desktop
            if files && model.files.ready().is_none() && !model.files_passphrase.is_empty() =>
        {
            Some(ids::FILES_OPEN)
        }
        Page::Network if model.can_join() => Some(ids::NETWORK_JOIN),
        Page::Repository
            if model.versions.ready().is_none() && !model.address.trim().is_empty() =>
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

pub fn notice(model: &Model) -> Option<View> {
    let notice = model.notice()?;
    let mut parts = vec![
        icon("warn", 16.0),
        paragraph(notice.text).id(ids::NOTICE).grow(),
    ];
    if notice.about.is_some() {
        parts.push(button(ids::NOTICE_SHOW, "Show").compact());
    }
    Some(
        row(parts)
            .gap(9.0)
            .paddings(7.0, 9.0, 7.0, 9.0)
            .surface(Part::Warning)
            .rigid(),
    )
}

/// The question that a page answers.
fn heading(words: impl Into<String>) -> View {
    text(words).text(Type::Lead)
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
        paragraph(words.join(" "))
            .id(id)
            .value("failed")
            .ink(Paint::No),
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
            column([text(name.as_str()).strong(), text(about).soft()]).grow(),
        ])
        .gap(11.0)
        // Around the words, not around the radio button, which keeps room for its circle.
        .paddings(6.0, 0.0, 6.0, 0.0)
        .grow();
        radio_with(id, &name, beside, on)
    };
    let mut parts = vec![
        heading("Which desktop goes onto this computer?"),
        radios(
            "installer.source",
            "Desktop",
            [
                choice(
                    ids::SOURCE_DRIVE,
                    "drive",
                    name,
                    about,
                    model.source == Source::Drive,
                )
                .value(state_of(&model.drive)),
                separator(),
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
    parts.extend(files(model));
    parts.push(spacer());
    parts.push(paragraph("Canceling before step 5 leaves the computer as it was.").soft());
    parts
}

/// The files that came along on the drive. They come first, because the owner's profile can be among them.
fn files(model: &Model) -> Option<View> {
    let files = model.locked_files()?;
    let waiting = model.files.is_waiting();
    let mut inside = Vec::new();
    if let Some(opened) = model.files.ready() {
        let words = format!(
            "{}, {}. They go into your home folder.",
            count(opened.count as usize, "file", "files"),
            size(opened.bytes)
        );
        inside.push(
            row([
                glyph("check").ink(Paint::Yes),
                label(ids::FILES_STATE, words).value("ready").grow(),
            ])
            .gap(8.0),
        );
    } else {
        let closed = model.files_left_out || waiting;
        let about = if files.encrypted {
            "They are encrypted."
        } else {
            "They go into your home folder."
        };
        inside.push(paragraph(format!(
            "{} came along on this drive. {about}",
            size(files.bytes)
        )));
        if files.encrypted {
            inside.push(
                row([
                    password_field(ids::FILES_PASSPHRASE, model.files_passphrase.expose())
                        .name("Passphrase")
                        .hint("Passphrase")
                        .disabled(model.files_left_out)
                        // Turned off, it would lose the keyboard, and a wrong passphrase couldn't be typed again.
                        .when(waiting, View::read_only)
                        .grow(),
                    inner(
                        model,
                        ids::FILES_OPEN,
                        if waiting { "Opening…" } else { "Open" },
                    )
                    .disabled(closed || model.files_passphrase.is_empty()),
                ])
                .gap(9.0),
            );
        } else if waiting {
            let words = model
                .files
                .progress()
                .map(|progress| progress.text.clone())
                .unwrap_or_default();
            inside.push(label(ids::FILES_STATE, words).value("waiting").soft());
        }
        inside.extend(trouble(ids::FILES_STATE, &model.files));
        inside.push(check_box(
            ids::FILES_LEAVE_OUT,
            "Install without them",
            model.files_left_out,
        ));
    }
    Some(group("installer.files", "Your files", inside))
}

fn network(model: &Model, cx: &ViewCx) -> Vec<View> {
    let look = cx.look();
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
        heading("Connect to a network"),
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
                .name("Wi-Fi networks")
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
                    row([
                        glyph(format!("signal-{}", wifi.bars.unwrap_or(0).min(4))),
                        text(wifi.name.as_str()).grow(),
                        text(state).soft(),
                    ])
                    .gap(look.size.list.gap)
                    .paddings(
                        0.0,
                        look.size.list.item_padding,
                        0.0,
                        look.size.list.item_padding,
                    )
                    .id(ids::network(&wifi.id))
                    .name(wifi.name.as_str())
                    .value(if wifi.link == Link::On {
                        "connected"
                    } else {
                        ""
                    })
                })
                .surface(Part::Sunk)
                .grow(),
        );
    }
    let look_again = button(ids::NETWORK_LOOK, "Look again").disabled(model.looking.is_waiting());
    let Some(wifi) = model.picked().filter(|wifi| wifi.link != Link::On) else {
        if has_wifi {
            parts.push(row([spacer(), look_again]));
        }
        return parts;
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
    parts
}

fn repository(model: &Model, cx: &ViewCx) -> Vec<View> {
    let look = cx.look();
    let key = match &model.key {
        Load::Ready(key) => key.clone(),
        Load::Failed(trouble) => trouble.message.clone(),
        _ => "Making a key…".into(),
    };
    let waiting = model.versions.is_waiting();
    let mut parts = vec![
        heading("Where is your profile?"),
        group(
            "installer.key",
            "Key of this computer",
            [
                paragraph(
                    "Your Git host lets this computer in once it knows this key. Add it to your account there.",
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
        ),
        row([
            text("Address").width(52.0).text_right().rigid(),
            text_field(ids::REPOSITORY_ADDRESS, model.address.as_str())
                .name("Address")
                .hint("git@codeberg.org:you/doma-profile.git")
                .grow()
                .text(Type::Mono)
                .grow(),
            inner(
                model,
                ids::REPOSITORY_CONNECT,
                if waiting { "Connecting…" } else { "Connect" },
            )
            .enabled(!waiting && !model.address.trim().is_empty()),
        ])
        .gap(10.0),
    ];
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
            .selection(&Selection::maybe(picked))
            .show(cx, |at| {
                let version = &versions[at];
                row([
                    text(version.when.as_str()).soft().width(96.0).rigid(),
                    text(version.message.as_str()).grow(),
                    text(version.computer.as_str()).soft(),
                ])
                .gap(look.size.list.gap)
                .paddings(
                    0.0,
                    look.size.list.item_padding,
                    0.0,
                    look.size.list.item_padding,
                )
                .id(ids::version(&version.id))
                .name(version.message.as_str())
            })
            .surface(Part::Sunk)
            .min_height(64.0)
            .grow(),
    );
    parts
}

fn computer(model: &Model, app: &Selection, cx: &ViewCx) -> Vec<View> {
    let Some(offer) = model.offer() else {
        return vec![
            heading("Which computer is this?"),
            text("Reading the profile…").soft(),
        ];
    };
    let mut parts = Vec::new();
    let name = row([
        text("Name").rigid(),
        text_field(ids::COMPUTER_NAME, model.computer_name())
            .name("Name")
            .grow()
            .disabled(model.known.is_some())
            .width(170.0),
        problem(ids::COMPUTER_NAME_PROBLEM, model.computer_name_problem()).grow(),
    ])
    .gap(10.0);
    if offer.own && !offer.computers.is_empty() {
        parts.push(heading("Which computer is this?"));
        let beside = |name: &str, about: String| {
            column([text(name).strong(), text(about).soft()])
                .paddings(4.0, 0.0, 4.0, 0.0)
                .grow()
        };
        let mut choices = vec![radio_with(
            ids::COMPUTER_NEW,
            "A new one",
            beside(
                "A new one",
                "Gets what all your computers have in common.".into(),
            ),
            model.known.is_none(),
        )];
        for known in &offer.computers {
            let on = model.known.as_ref() == Some(&known.name);
            let about = format!("Gets its own setup back. {}", known.detail);
            choices.push(radio_with(
                ids::computer(&known.name),
                &known.name,
                beside(&known.name, about),
                on,
            ));
        }
        // A few fit. With more, only this part scrolls.
        let list =
            radios("installer.computer.which", "Computer", choices).paddings(2.0, 8.0, 2.0, 8.0);
        parts.push(
            scroll("installer.computers", list)
                .surface(Part::Sunk)
                .max_height(154.0)
                .rigid(),
        );
    } else {
        parts.push(heading("What is this computer called?"));
        parts.push(paragraph("Other computers in your network see this name.").soft());
    }
    if model.known.is_none() {
        parts.push(name);
    }
    let apps = model.offered_apps();
    let title = if model.known.is_some() {
        "Its apps"
    } else {
        "Apps it should have"
    };
    parts.push(text(title).strong());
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
    parts.push(
        List::new(ids::COMPUTER_APPS, apps.len())
            .name(title)
            .selection(app)
            .show(cx, line)
            .surface(Part::Sunk)
            .min_height(64.0)
            .grow(),
    );
    parts
}

fn account(model: &Model) -> Vec<View> {
    let mut pairs = Vec::new();
    if model.account_is_known() {
        let name = model.full_name();
        let who = if name.is_empty() {
            model.login().to_string()
        } else {
            format!("{name} ({})", model.login())
        };
        pairs.push(("Name", label(ids::ACCOUNT_LOGIN, who).value(model.login())));
    } else {
        pairs.push((
            "Name",
            text_field(ids::ACCOUNT_FULL_NAME, model.full_name())
                .name("Name")
                .hint("Your name")
                .grow(),
        ));
        pairs.push((
            "Short name",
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
            "Password",
            password_field(ids::ACCOUNT_PASSWORD, model.password.expose())
                .name("Password")
                .grow(),
        ),
        (
            "Again",
            password_field(ids::ACCOUNT_REPEAT, model.password_again.expose())
                .name("Password again")
                .grow(),
        ),
        (
            "",
            problem(ids::ACCOUNT_PASSWORD_PROBLEM, password.map(String::from)),
        ),
    ]);
    vec![
        heading("Who uses this computer?"),
        form(pairs).max_width(400.0),
        paragraph(
            "You type the password to sign in and to unlock the screen. After that, Doma doesn't ask for it again.",
        )
        .soft(),
    ]
}

fn hardware(model: &Model) -> Vec<View> {
    let mut parts = vec![heading("Does Doma run on this computer?")];
    match &model.hardware {
        Load::Ready(hardware) => {
            parts.push(text(hardware.model.as_str()));
            let lines = hardware.checks.iter().map(|check| {
                let (sign, ink, value) = match check.verdict {
                    Verdict::Fine => ("check", Paint::Yes, "fine"),
                    Verdict::Careful => ("minus", Paint::Warn, "careful"),
                    Verdict::Stops => ("close", Paint::No, "stops"),
                };
                let mut words = vec![text(check.found.as_str())];
                if !check.fix.is_empty() {
                    words.push(paragraph(check.fix.as_str()).ink(ink));
                }
                row([
                    glyph(sign).ink(ink).margins(3.0, 0.0, 0.0, 0.0).rigid(),
                    text(check.name.as_str()).width(136.0).rigid(),
                    column(words).grow(),
                ])
                .align(Align::Start)
                .gap(8.0)
                .paddings(4.0, 8.0, 4.0, 8.0)
                .id(ids::hardware(&check.key))
                .role(Kit::ListItem)
                .name(format!("{}: {}", check.name, check.found))
                .value(value)
            });
            let list = column(lines.collect::<Vec<_>>());
            parts.push(scroll(ids::HARDWARE_LIST, list).surface(Part::Sunk).grow());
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
    parts
}

fn drive(model: &Model) -> Vec<View> {
    let far = model.needs_network();
    let mut parts = vec![heading(if far {
        "Download and check everything"
    } else {
        "Is everything on the drive in order?"
    })];
    match &model.verified {
        Load::Ready(()) => parts.push(
            row([
                glyph("check").ink(Paint::Yes),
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
            parts.push(progress(ids::DRIVE_PROGRESS, "Check", progress_now.percent));
            parts.push(label(ids::DRIVE_STATE, words).value("waiting"));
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
        parts.push(paragraph(words).soft());
    }
    if model.offer().is_some_and(|offer| offer.locked_secrets) {
        let waiting = model.secrets.is_waiting();
        let mut inside = Vec::new();
        if model.secrets.ready().is_some() {
            inside.push(
                row([
                    glyph("check").ink(Paint::Yes),
                    label(ids::SECRETS_STATE, "Open. This computer can read them.")
                        .value("ready")
                        .grow(),
                ])
                .gap(8.0),
            );
        } else {
            inside.push(paragraph(
                "Passwords and encrypted files in your repository are still locked. The recovery key opens them. \
                 Without it, leave this empty: another of your computers can let this one in later.",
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
            "Add this computer to it, so that your other computers know it",
            model.pushes(),
        );
        parts.push(group("installer.push", "Your repository", [push]));
    }
    parts
}

fn disk(model: &Model, cx: &ViewCx) -> Vec<View> {
    let look = cx.look();
    let mut parts = vec![heading("Where should Doma go?")];
    parts.push(
        paragraph("Doma takes the whole disk. It can't share one with another system.").soft(),
    );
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
        parts.push(
            List::new(ids::DISK_LIST, disks.len())
                .name("Disks")
                .row_height(look.size.software.row)
                .rows_like(Part::RowTall)
                .selection(&Selection::maybe(picked))
                .show(cx, |at| disk_row(&disks[at], at, look))
                .surface(Part::Sunk)
                .min_height(88.0)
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
    parts
}

fn disk_row(disk: &Disk, at: usize, look: &Look) -> View {
    let fine = disk.refused.is_none();
    let name = format!("{}, {}", disk.model, size(disk.bytes));
    row([
        icon(if disk.removable { "usb" } else { "disk" }, 32.0),
        column([
            text(disk.model.as_str()).when(fine, View::strong),
            text(disk.refused.clone().unwrap_or_else(|| contents(disk))).soft(),
        ])
        .grow(),
        text(size(disk.bytes)).rigid(),
    ])
    .gap(look.size.software.row_gap)
    .paddings(
        0.0,
        look.size.software.row_padding,
        0.0,
        look.size.software.row_padding,
    )
    .id(ids::disk(at))
    .name(name)
    .value(if fine { "" } else { "refused" })
    .when(!fine, |row| row.soft())
}

/// A disk as a bar of its parts, with their names below.
fn pieces(id: &str, title: &str, parts: &[Piece], all: u64) -> View {
    let share = |piece: &Piece| {
        // Small parts still have to show.
        let part = piece.bytes as f32 / all.max(1) as f32;
        (part * 100.0).max(2.5)
    };
    let bar = row(parts.iter().map(|piece| {
        let look = match (piece.free, piece.name.as_str()) {
            (true, _) => Part::Sunk,
            (_, "Doma") => Part::PegKept,
            _ => Part::PegKeptWith,
        };
        View::new()
            .height(14.0)
            .surface(look)
            .share(share(piece))
            .min_width(6.0)
    }))
    .gap(1.0)
    .height(14.0)
    .rigid();
    let words: Vec<String> = parts
        .iter()
        .map(|piece| {
            // A number stays beside its unit.
            let what = format!(
                "{}, {}",
                piece.name,
                size(piece.bytes).replace(' ', "\u{a0}")
            );
            if piece.detail.is_empty() {
                what
            } else {
                format!("{what}: {}", piece.detail)
            }
        })
        .collect();
    let words = if words.is_empty() {
        "Nothing is on it.".into()
    } else {
        words.join(" · ")
    };
    row([
        text(title).width(78.0).rigid(),
        column([bar, paragraph(words.as_str()).id(id).small().soft()])
            .gap(3.0)
            .grow(),
    ])
    .align(Align::Start)
    .rigid()
}

fn confirm(model: &Model) -> Vec<View> {
    let offer = model.offer();
    let name = offer.map(|offer| offer.name.as_str()).unwrap_or_default();
    let from = match model.source {
        Source::Drive => "from this drive".to_string(),
        Source::Repository => "from your repository".into(),
    };
    let computer = match &model.known {
        Some(name) => format!("{name}, with its own setup"),
        None => format!("{}, a new one", model.computer_name()),
    };
    let disk = model.disk();
    let gone = disk.map(contents).unwrap_or_default();
    let line = |words: String| text(words).grow();
    let mut pairs = vec![
        ("Desktop", line(format!("{name}, {from}"))),
        ("Computer", line(computer)),
        ("Signs in", line(model.login().to_string())),
        (
            "Disk",
            line(
                disk.map(|disk| format!("{}, {}", size(disk.bytes), disk.model))
                    .unwrap_or_default(),
            )
            .strong(),
        ),
        ("Erases", line(gone).ink(Paint::No)),
    ];
    if let Some(version) = model.pushed_version() {
        let words = format!("“{version}” to your repository");
        pairs.push((
            "Pushes",
            label(ids::CONFIRM_PUSH, words).value("pushes").grow(),
        ));
    }
    let keyboard = offer
        .map(|offer| offer.keyboard.as_str())
        .unwrap_or_default();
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
                "Passphrase",
                password_field(ids::CONFIRM_PASSPHRASE, model.passphrase.expose())
                    .name("Passphrase")
                    .grow(),
            ),
            (
                "Again",
                password_field(ids::CONFIRM_REPEAT, model.passphrase_again.expose())
                    .name("Passphrase again")
                    .grow(),
            ),
            ("", problem(ids::CONFIRM_PROBLEM, hint)),
        ]));
        let typed = if keyboard.is_empty() {
            "You type it whenever the computer starts. Nobody can recover it.".to_string()
        } else {
            format!(
                "You type it whenever the computer starts, with the keyboard layout {keyboard}. Nobody can recover it."
            )
        };
        inside.push(paragraph(typed).soft());
    } else {
        inside.push(
            paragraph("Whoever has the disk can then read everything on it.").ink(Paint::Warn),
        );
    }
    vec![
        heading("Ready to install"),
        form(pairs)
            .id(ids::CONFIRM_SUMMARY)
            .role(Kit::Group)
            .name("Summary"),
        group("installer.encryption", "Encryption", inside),
    ]
}

fn working(model: &Model, work: &Work, look: &Look) -> View {
    let title = words::step(work.step);
    let Some(why) = &work.failed else {
        let now = if work.progress.text.is_empty() {
            "Beginning…"
        } else {
            work.progress.text.as_str()
        };
        return column([
            heading(format!("{}…", words::doing(work.step))),
            progress(ids::PROGRESS_BAR, title, work.progress.percent),
            label(ids::PROGRESS, now).value(work_value(work)),
            gap(6.0),
            row([
                icon("disk", 32.0),
                column([
                    text(work.disk().model.as_str()).strong(),
                    text(if model.has_written() {
                        "What was on it is gone."
                    } else {
                        "Nothing has been written yet."
                    })
                    .soft(),
                ])
                .grow(),
            ])
            .gap(11.0),
            spacer(),
            paragraph("Leave the drive in and the computer switched on. This takes a few minutes.")
                .soft(),
        ])
        .gap(look.size.settings.gap)
        .grow();
    };
    let mut said = vec![
        paragraph(why.message.as_str())
            .id(ids::PROGRESS)
            .value("failed")
            .strong(),
    ];
    if !why.fix.is_empty() {
        said.push(paragraph(why.fix.as_str()));
    }
    said.push(
        paragraph(if model.has_written() {
            format!(
                "{} has been erased, and there is no complete system on it.",
                work.disk().model
            )
        } else {
            words::UNTOUCHED.to_string()
        })
        .soft(),
    );
    let mut parts = vec![
        heading("Doma isn't installed"),
        row([icon("warn", 32.0), column(said).gap(4.0).grow()])
            .align(Align::Start)
            .gap(11.0),
    ];
    if why.details.is_empty() {
        parts.push(spacer());
    } else {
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
            .gap(9.0),
        );
        if model.details {
            parts.push(
                long_text(ids::DETAILS, why.details.as_str())
                    .name("Details")
                    .text(Type::Mono)
                    .grow(),
            );
        } else {
            parts.push(spacer());
        }
    }
    column(parts).gap(look.size.settings.gap).grow()
}

fn work_value(work: &Work) -> &'static str {
    match (work.stopping, work.step) {
        (true, _) => "stopping",
        (_, crate::engine::Step::Partition) => "partition",
        (_, crate::engine::Step::SetUp) => "set-up",
        (_, crate::engine::Step::Install) => "install",
    }
}

fn done(model: &Model, look: &Look) -> View {
    let mut parts = vec![
        row([
            icon("doma", 56.0),
            column([
                label("installer.done", "Doma is installed")
                    .text(Type::Title)
                    .value("done"),
                paragraph(format!(
                    "{} is ready. Take the drive out when the screen goes dark.",
                    model.computer_name()
                )),
            ])
            .gap(3.0)
            .grow(),
        ])
        .gap(14.0),
    ];
    if model.encrypted() {
        parts.push(paragraph(
            "It starts with a question for the passphrase of the disk, and then for your password.",
        ));
    }
    if let Some(code) = model
        .installed
        .as_ref()
        .and_then(|installed| installed.code.as_deref())
    {
        parts.push(group("installer.locked", "Your secrets are still locked", [
            paragraph(
                "To open them, go to one of your other computers and choose Allow. Both screens have to show this code:",
            ),
            label(ids::CODE, code).text(Type::Welcome).value(code),
            paragraph("You can do that later, too. Until then, Doma works without them.").soft(),
        ]));
    }
    if let Some(notes) = model
        .installed
        .as_ref()
        .map(notes)
        .filter(|notes| !notes.is_empty())
    {
        let lines: Vec<View> = notes.into_iter().map(paragraph).collect();
        parts.push(group(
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
    parts.push(spacer());
    column(parts).gap(look.size.settings.gap + 4.0).grow()
}

fn notes(installed: &Installed) -> Vec<String> {
    let named =
        |paths: &[String]| some_of(&paths.iter().map(String::as_str).collect::<Vec<_>>(), 2);
    let mut notes = Vec::new();
    if !installed.temporary.is_empty() {
        let (what, them) = if installed.temporary.len() == 1 {
            ("a folder that isn't", "it")
        } else {
            ("folders that aren't", "them")
        };
        notes.push(format!(
            "{} went into {what} kept: {}. The next restart clears {them} away, and Explorer still has {them} under Cleared \
             away for a few days.",
            count(installed.temporary.len(), "file", "files"),
            named(&installed.temporary)
        ));
    }
    if !installed.skipped.is_empty() {
        notes.push(format!(
            "{} stayed on the drive, because another file has the same name: {}.",
            count(installed.skipped.len(), "file", "files"),
            named(&installed.skipped)
        ));
    }
    notes.extend(installed.notes.iter().take(5).cloned());
    notes
}

/// The questions, as every question in Doma: an icon on a strip, words, and the careful answer as the default.
pub fn question(model: &Model, question: &Question) -> View {
    let (picture, title, more, yes, no) = match question {
        Question::Erase(disk) => (
            "disk",
            format!("Erase {}, {}?", disk.model, size(disk.bytes)),
            match contents(disk).as_str() {
                "Empty" => "Nothing is on it now.".to_string(),
                there => format!("This is on it now: {there}. It will be gone, and nobody can bring it back."),
            },
            "Erase and install",
            "Cancel",
        ),
        Question::Stop if model.has_written() => (
            "warn",
            "Stop in the middle?".into(),
            "The disk isn't complete then, and this computer can't start from it until you install something.".into(),
            "Stop",
            "Go on",
        ),
        Question::Stop => (
            "warn",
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
