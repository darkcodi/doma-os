//! The pages of **1Password…**: a wizard until both are the same for the first time, and then one window with three tabs.

use super::{KEY, Page, SameAs, Way, words};
use crate::when;
use doma_guard::clean;
use doma_keys::AddOn;
use doma_keys::one_password::{
    AtApp, Button, Changes, Many, Now, OnePassword, Preview, TRIAL, Trouble,
};
use doma_toolkit::*;

/// The box at a vault, with its number behind.
pub const TICK: &str = "one-password.vault.";
pub const VAULTS: &str = "one-password.vaults";
pub const TABS: &str = "one-password.tabs";
pub const DIFFERENCES: &str = "one-password.differences";
const QUESTIONS: &str = "one-password.many";

pub(super) fn window() -> WindowSpec {
    let [width, height] = Look::built_in().size.keys_parts.one_password;
    let mut spec = WindowSpec::dialog(KEY, "1Password", "keys", width).icon("key");
    spec.size = Extent::Fixed(width, height);
    spec
}

pub(super) fn view(same: &SameAs, cx: &ViewCx) -> View {
    let state = same.state.as_ref();
    match (same.page(), state) {
        (Page::SignIn(way), _) => sign_in(same, way),
        (Page::Trial, _) => trial(same),
        (Page::TurnOff, Some(state)) => turn_off(same, state),
        (Page::Code, _) => code(same),
        (Page::Password, Some(state)) => password(same, state),
        (Page::First, Some(state)) => match &state.now {
            Now::First(first) => what_happens(same, state, first, cx),
            _ => begins(same),
        },
        (Page::Waits(why), _) => waits(same, why),
        (Page::Asks, Some(state)) => match &state.now {
            Now::Asks(many) => asks(same, many, cx),
            _ => begins(same),
        },
        (Page::State, Some(state)) => how_it_is(same, state, cx),
        (Page::Other, _) => newer(),
        _ => begins(same),
    }
}

// ---- What the pages have in common ----

/// What it does right now, or what went wrong.
fn says(same: &SameAs) -> View {
    let trouble = same.says().filter(|_| same.is_free());
    let words = trouble.as_deref().unwrap_or(same.busy);
    let line = label("one-password.says", words).wrapped();
    let line = match trouble.is_some() {
        true => line.ink(Paint::Warn),
        false => line.soft(),
    };
    line.min_height(16.0)
}

fn body(parts: impl IntoIterator<Item = View>) -> View {
    column(parts).align(Align::Stretch).gap(8.0)
}

/// **Next** by another name, and **Cancel**.
fn foot(next: &str, can: bool) -> Vec<View> {
    vec![
        button("one-password.next", next).on_return().enabled(can),
        cancel(),
    ]
}

fn cancel() -> View {
    button("one-password.cancel", "Cancel").on_escape()
}

fn words_of(button: Button) -> &'static str {
    match button {
        Button::Open => "Open 1Password",
        Button::AskAgain => "Ask again",
        Button::Get => "Get 1Password…",
        Button::Name => "Another name…",
    }
}

/// A field with what it is in front.
fn line(words: &str, field: View) -> [View; 2] {
    [text(words).align_self(Align::Center), field.grow()]
}

// ---- Signing in ----

fn sign_in(same: &SameAs, way: Way) -> View {
    let is_free = same.is_free();
    let can = is_free && same.can_sign_in(way);
    let back = button("one-password.back", "< Back").enabled(is_free);
    match way {
        Way::App => {
            let number = |number: &str| text(number).strong().width(18.0).rigid();
            let step = |at: &str, words: View, more: Option<View>| {
                row([number(at), words.grow()]
                    .into_iter()
                    .chain(more.map(View::rigid)))
                .gap(6.0)
                .align(Align::Center)
            };
            let name = text_field("one-password.account", same.account.as_str())
                .name("Name of your account")
                .enabled(is_free)
                .first_focus();
            wizard(
                banner(
                    "phone",
                    "Always the same as 1Password",
                    "A password that you make on your phone is here shortly after, and one from here is on your phone.",
                ),
                body([
                    paragraph(
                        "Doma asks the app of 1Password on this computer. It keeps no password of it, and downloads nothing.",
                    ),
                    step(
                        "1.",
                        paragraph("Open 1Password and unlock it."),
                        Some(button("one-password.open-app", "Open 1Password").enabled(is_free)),
                    ),
                    step(
                        "2.",
                        paragraph(
                            "In its settings, under Developer, turn on Integrate with 1Password SDKs.",
                        ),
                        None,
                    ),
                    step(
                        "3.",
                        paragraph(
                            "Type the name of your account, as it stands in 1Password at the top left:",
                        ),
                        None,
                    ),
                    row([gap(24.0), name.grow()]).gap(0.0),
                    says(same),
                    spacer(),
                    row([
                        link("one-password.by-doma", "Sign in without the app…").enabled(is_free),
                        link("one-password.by-service-account", "Use a service account…")
                            .enabled(is_free),
                    ])
                    .gap(18.0),
                ]),
                foot("Turn on", can),
            )
        }
        Way::Doma => {
            let field = |id: &str, name: &str, text: &str, hint: &str| {
                text_field(id, text).name(name).hint(hint).enabled(is_free)
            };
            let hidden = |id: &str, name: &str, text: &str| {
                password_field(id, text).name(name).enabled(is_free)
            };
            let form = form([
                line(
                    "Address:",
                    field(
                        "one-password.address",
                        "Address",
                        &same.address,
                        "my.1password.com",
                    ),
                ),
                line(
                    "Email address:",
                    field("one-password.email", "Email address", &same.email, "").first_focus(),
                ),
                line(
                    "Secret Key:",
                    hidden("one-password.secret-key", "Secret Key", &same.secret_key),
                ),
                line(
                    "Password:",
                    hidden("one-password.password", "Password", &same.typed),
                ),
            ])
            .label_width(Track::Fit)
            .gap(12.0)
            .line_gap(5.0);
            let keeps = match same.keeps {
                true => {
                    "Doma keeps your password and Secret Key, sealed on this computer. The terms of 1Password say that no program may do that. It is your account, so you decide."
                }
                false => {
                    "Doma keeps no password of it, and asks for it again after half an hour without a look."
                }
            };
            wizard(
                banner(
                    "lock",
                    "Doma signs in by itself",
                    "Without the app of 1Password. Doma downloads their program for that from 1Password once.",
                ),
                body([
                    form,
                    check_box("one-password.keeps", "Stay signed in", same.keeps).enabled(is_free),
                    paragraph(keeps)
                        .id("one-password.keeps-words")
                        .margins(0.0, 0.0, 0.0, 20.0),
                    says(same),
                ]),
                [back].into_iter().chain(foot("Sign in", can)),
            )
        }
        Way::ServiceAccount => wizard(
            banner(
                "lock",
                "A service account",
                "It has a token in place of your password, and sees only the vaults that you give it.",
            ),
            body([
                paragraph(
                    "You make one on 1password.com, under Developer, and give it a vault that isn’t your own first one. Your entries have to move there once, and your phone has to put new ones in there, too.",
                ),
                paragraph(
                    "Doma looks every 15 minutes then, because such an account can’t ask more often.",
                ),
                form([line(
                    "Token:",
                    password_field("one-password.token", same.typed.as_str())
                        .name("Token")
                        .enabled(is_free)
                        .first_focus(),
                )])
                .label_width(Track::Fit)
                .gap(12.0),
                says(same),
            ]),
            [back].into_iter().chain(foot("Sign in", can)),
        ),
    }
}

fn code(same: &SameAs) -> View {
    let is_free = same.is_free();
    let field = text_field("one-password.code", same.typed.as_str())
        .name("Code")
        .enabled(is_free)
        .first_focus()
        .width(120.0)
        .rigid();
    wizard(
        banner(
            "lock",
            "The code for your account",
            "This computer is new for 1Password, so it asks once.",
        ),
        body([
            paragraph(
                "Type the code that your phone or your security program shows for 1Password:",
            ),
            row([text("Code:"), field]).gap(12.0).align(Align::Center),
            says(same),
        ]),
        foot("Sign in", is_free && !same.typed.trim().is_empty()),
    )
}

fn password(same: &SameAs, state: &OnePassword) -> View {
    let is_free = same.is_free();
    let field = password_field("one-password.password", same.typed.as_str())
        .name("Password")
        .enabled(is_free)
        .first_focus();
    let why = match state.keeps_password {
        true => "The one that Doma has doesn’t open it any more.",
        false => "Doma doesn’t keep it, so it asks after half an hour without a look.",
    };
    wizard(
        banner("lock", "Your password for 1Password", why),
        body([
            form([
                [
                    text("Account:"),
                    text(words::account(state))
                        .id("one-password.whose")
                        .cut_end(),
                ],
                line("Password:", field),
            ])
            .label_width(Track::Fit)
            .gap(12.0)
            .line_gap(8.0),
            says(same),
            spacer(),
            row([
                link("one-password.sign-in-again", "Sign in anew…").enabled(is_free),
                link("one-password.settings", "How things are…").enabled(is_free),
            ])
            .gap(18.0),
        ]),
        foot("Sign in", is_free && !same.typed.is_empty()),
    )
}

// ---- The first time ----

fn begins(same: &SameAs) -> View {
    let now = same.state.as_ref().map(|state| &state.now);
    let megabytes = |bytes: u64| bytes.div_ceil(1 << 20);
    let share = |done: f64, all: f64| (all > 0.0).then_some(done / all);
    let (words, done) = match now {
        Some(Now::Fetches { done, all }) => (
            format!(
                "Downloading the program of 1Password: {} of {} MB",
                megabytes(*done),
                megabytes(*all)
            ),
            share(*done as f64, *all as f64),
        ),
        Some(Now::Begins { done, all }) if *all > 0 => (
            format!("Reading what is in 1Password: {done} of {all}"),
            share(*done as f64, *all as f64),
        ),
        _ => ("Asking 1Password…".to_owned(), None),
    };
    wizard(
        banner(
            "phone",
            "Doma looks what is in 1Password",
            "Nothing changes yet, neither here nor there.",
        ),
        body([
            label("one-password.progress-words", words.as_str()),
            progress("one-password.progress", words, done),
            paragraph("You can close this window. It goes on, and says so when it needs you."),
            says(same),
        ]),
        [cancel()],
    )
}

/// It can't begin yet, and this is what helps.
fn waits(same: &SameAs, why: &Trouble) -> View {
    let is_free = same.is_free();
    let help = match why {
        Trouble::App(at) => at.button(),
        _ => None,
    };
    let title = match why {
        Trouble::App(AtApp::WaitsForClick) => "1Password asks you",
        Trouble::App(AtApp::SaidNo) => "1Password lets Doma look only if you say yes",
        Trouble::App(_) => "The app of 1Password has to be ready",
        _ => "It doesn’t go on yet",
    };
    let goes_on = match why {
        Trouble::App(AtApp::SaidNo | AtApp::RanOut | AtApp::Stranger(_) | AtApp::InARoom) => "",
        Trouble::App(_) | Trouble::NoNetwork | Trouble::TooMany => {
            "Doma goes on by itself as soon as it can."
        }
        _ => "",
    };
    let program = matches!(why, Trouble::App(AtApp::WaitsForClick)).then(|| {
        paragraph(
            "1Password calls the program doma-keys-link. That is the part of Doma that opens the way to it.",
        )
    });
    let picture = match why {
        Trouble::App(at) if at.standing() == doma_keys::one_password::Standing::Waits => "phone",
        _ => "warning",
    };
    let help = help.map(|help| button("one-password.help", words_of(help)).enabled(is_free));
    // It would ask twice for the same thing while it asks.
    let again = !matches!(
        why,
        Trouble::App(AtApp::WaitsForClick | AtApp::SaidNo | AtApp::RanOut)
    );
    let again = again.then(|| button("one-password.look", "Try again").enabled(is_free));
    wizard(
        banner(
            picture,
            title,
            "Nothing has changed yet, neither here nor there.",
        ),
        body(
            [label("one-password.why", why.to_string()).wrapped()]
                .into_iter()
                .chain(program)
                .chain((!goes_on.is_empty()).then(|| paragraph(goes_on)))
                .chain([row(help.into_iter().chain(again)).gap(6.0), says(same)]),
        ),
        [
            button("one-password.back", "< Back").enabled(is_free),
            cancel(),
        ],
    )
}

fn what_happens(same: &SameAs, state: &OnePassword, first: &Preview, cx: &ViewCx) -> View {
    let is_free = same.is_free();
    let numbers = words::first(first, state.may_change())
        .into_iter()
        .enumerate();
    let numbers = numbers.map(|(at, (count, words))| {
        [
            text(count.to_string())
                .strong()
                .align_self(Align::End)
                .id(format!("one-password.first.{at}")),
            text(words).cut_end(),
        ]
    });
    wizard(
        banner(
            "phone",
            "This happens when you click Start",
            "Nothing has changed yet, neither here nor in 1Password.",
        ),
        body([
            form(numbers)
                .label_width(Track::Fit)
                .gap(10.0)
                .line_gap(3.0),
            text("With these vaults:").margins(4.0, 0.0, -4.0, 0.0),
            vaults(same, state, cx).grow(),
            paragraph(
                "From then on, each new login goes there, too. SSH keys, tokens, projects and notes from here stay here, and passkeys stay on each side: 1Password gives them to nobody, so make new ones on each site. Doma asks you once more in a window of its own, because your logins leave this computer.",
            ),
            says(same),
        ]),
        foot("Start", is_free),
    )
}

/// All vaults with a box. Without it, one stays away.
fn vaults(same: &SameAs, state: &OnePassword, cx: &ViewCx) -> View {
    let is_free = same.is_free();
    let chosen = (!state.vaults.is_empty()).then(|| same.vault.min(state.vaults.len() - 1));
    let [who, items] = cx.look().size.keys_parts.vaults;
    let columns = Columns::new([
        Column::growing("name", "Vault", 120.0).unsorted(),
        Column::new("who", "Who can change it", who).unsorted(),
        Column::new("items", "Entries", items).unsorted(),
    ])
    .fit(cx, VAULTS);
    List::new(VAULTS, state.vaults.len())
        .name("Vaults")
        .columns(&columns)
        .selection(&Selection::maybe(chosen))
        .show(cx, |at| {
            let vault = &state.vaults[at];
            let name = clean(&vault.name, 60);
            let tick = tick(
                format!("{TICK}{}", vault.id),
                name.as_str(),
                !vault.is_left_out,
            )
            .disabled(!is_free);
            let cells = [
                named_with(tick, name.as_str()),
                text(words::who_can_change(vault)),
                text(vault.items.to_string()),
            ];
            columns
                .row(cx, cells)
                .id(format!("one-password.vault-line.{at}"))
                .role(Kit::ListItem)
                .name(name)
        })
        .surface(Part::Sunk)
        .bar_when_needed()
}

// ---- Many at once ----

fn asks(same: &SameAs, many: &Many, cx: &ViewCx) -> View {
    let is_free = same.is_free();
    let lists = words::questions(many);
    let ids: Vec<_> = lists.iter().flat_map(|(.., ids)| ids.iter()).collect();
    let groups = lists.iter().map(|(what, _, ids)| {
        let title = format!("{what} ({})", ids.len());
        Group::titled(title, ids.len())
    });
    let list = List::new(QUESTIONS, ids.len())
        .name("What waits")
        .groups(groups)
        .show(cx, |at| {
            let named_ = same.names.get(ids[at]);
            let title = named_.map_or("An entry that isn’t here any more", |one| &one.title);
            let icon = named_.map_or("key", |one| one.icon);
            row([named(icon, title, false)])
                .id(format!("one-password.many.{at}"))
                .role(Kit::ListItem)
                .name(title)
        })
        .surface(Part::Sunk)
        .first_focus()
        .bar_when_needed()
        .grow();
    let what = lists.iter().map(|(what, does, ids)| {
        let words = match lists.len() {
            1 => (*does).to_owned(),
            _ => format!("{what} ({}): {does}", ids.len()),
        };
        paragraph(words)
    });
    let what: Vec<View> = what.collect();
    wizard(
        banner(
            "question",
            "Is this right?",
            "That is more than usual in one day, so it waits for you. Everything else goes on.",
        ),
        body([
            list,
            text("If you go on:").strong().margins(0.0, 0.0, -4.0, 0.0),
            column(what).align(Align::Stretch).gap(2.0),
            says(same),
        ]),
        [
            button("one-password.settings", "How things are…").enabled(is_free),
            spacer(),
            button("one-password.next", "Go on").enabled(is_free),
            button("one-password.close", "Not now").on_escape(),
        ],
    )
}

// ---- How things are ----

fn how_it_is(same: &SameAs, state: &OnePassword, cx: &ViewCx) -> View {
    let differences = words::differences(state).len();
    let last = match differences {
        0 => "Differences".to_owned(),
        count => format!("Differences ({count})"),
    };
    let page = match same.tab {
        1 => vaults_page(same, state, cx),
        2 => differences_page(same, state, cx),
        _ => general(same, state, cx),
    };
    let pages = ["General".to_owned(), "Vaults".to_owned(), last];
    let is_looking = matches!(state.now, Now::Looks) || !same.is_free();
    column([
        tabs(TABS, same.tab.min(2), pages, page).grow(),
        buttons([
            button("one-password.look", "Look now").enabled(!is_looking),
            button("one-password.close", "Close")
                .on_return()
                .on_escape()
                .first_focus(),
        ]),
    ])
    .align(Align::Stretch)
    .gap(10.0)
    .padding(10.0)
    .grow()
}

/// What helps where it doesn't go on by itself.
fn help(same: &SameAs, state: &OnePassword) -> Option<View> {
    let is_free = same.is_free();
    let does = |id: &str, words: &str| Some(button(id, words).enabled(is_free));
    let again = || does("one-password.sign-in-again", "Sign in anew…");
    match &state.now {
        Now::Asks(_) => does("one-password.questions", "Look at them…"),
        Now::WantsPassword => does("one-password.questions", "Type it…"),
        Now::Trouble(Trouble::App(at)) => {
            let button = at.button()?;
            does("one-password.help", words_of(button))
        }
        Now::Trouble(Trouble::ChangedMore) => does("one-password.go-on", "It is right, go on"),
        // Either it is the one that the owner wants from now on, or a slip.
        Now::Trouble(Trouble::AnotherAccount) => {
            let both = does("one-password.go-on", "Use this one…").into_iter();
            Some(column(both.chain(again())).align(Align::Stretch).gap(4.0))
        }
        Now::Trouble(Trouble::WrongSignIn | Trouble::OtherSignIn | Trouble::NoProgram) => again(),
        _ => None,
    }
}

fn general(same: &SameAs, state: &OnePassword, cx: &ViewCx) -> View {
    let is_free = same.is_free();
    let (picture, title, more) = words::state(state);
    let words = column([
        label("one-password.title", title)
            .text(Type::Title)
            .wrapped(),
        label("one-password.more", more).soft().wrapped(),
    ])
    .grow();
    let picture = match picture {
        // It has no large one.
        "refresh" => "recent",
        picture => picture,
    };
    let head = row([icon(picture, 32.0), words]
        .into_iter()
        .chain(help(same, state).map(View::rigid)))
    .gap(10.0)
    .align(Align::Center);
    let fact = |what: &str, id: &str, words: String| {
        [
            text(what),
            paragraph(words).id(format!("one-password.{id}")),
        ]
    };
    let last = state
        .last
        .map(|last| when::last_with_time(last, cx.now()))
        .unwrap_or_else(|| "Not yet".into());
    let mut facts = vec![
        fact("Account:", "whose", words::account(state)),
        fact(
            "The same:",
            "same",
            words::entries(state.same.saturating_sub(state.differ())),
        ),
        fact("Looked last:", "last", last),
    ];
    if state.waits > 0 {
        facts.push(fact(
            "On the way:",
            "waits",
            format!("{} from here", crate::app::pieces(state.waits, "change")),
        ));
    }
    if state.holds > 0 {
        let words = format!(
            "{} once this computer has heard from your other ones",
            match state.holds {
                1 => "1 entry comes".to_owned(),
                holds => format!("{holds} entries come"),
            }
        );
        facts.push(fact("Later:", "holds", words));
    }
    let changes = state.app.as_ref().map(|app| {
        let all = app.changes == Changes::All;
        let words = match all {
            true => "A password that you change here is on your phone, too.",
            false => {
                "Without it, only new logins go there. If you change a password here, Differences says so."
            }
        };
        column([
            check_box(
                "one-password.changes",
                "Change passwords in 1Password, too",
                all,
            )
            .enabled(is_free),
            paragraph(words).soft().margins(0.0, 0.0, 0.0, 20.0),
        ])
        .gap(3.0)
        .align(Align::Stretch)
    });
    let password = (state.app.is_none() && !state.email.is_empty()).then(|| {
        paragraph(match state.keeps_password {
            true => "Doma keeps the password and the Secret Key, sealed on this computer.",
            false => "Doma asks for the password again after half an hour without a look.",
        })
    });
    let line = || separator().margins(2.0, 0.0, 2.0, 0.0);
    // Once, right after it has begun.
    let firefox = same.has_just_begun.then_some(()).and(match same.add_on {
        AddOn::There => Some(
            "In Firefox, both would now offer your passwords. So turn off the add-on of 1Password there, or keep Doma Keys out under Tools, Options.",
        ),
        AddOn::NotYet => Some(
            "Keep the add-on of 1Password in Firefox. Doma Keys isn’t there yet, because Mozilla has to sign its add-on first.",
        ),
        AddOn::Off | AddOn::Unknown => None,
    });
    let firefox = firefox.map(|words| {
        row([
            icon("browser", 16.0),
            paragraph(words).id("one-password.firefox").grow(),
        ])
        .gap(6.0)
        .align(Align::Start)
    });
    column(
        [
            head,
            line(),
            form(facts).label_width(Track::Fit).gap(12.0).line_gap(4.0),
        ]
        .into_iter()
        .chain(firefox)
        .chain(changes.map(|changes| changes.margins(6.0, 0.0, 0.0, 0.0)))
        .chain(password)
        .chain([
            says(same),
            spacer(),
            row([button("one-password.turn-off", "Turn off…").enabled(is_free)]),
        ]),
    )
    .align(Align::Stretch)
    .gap(8.0)
}

fn vaults_page(same: &SameAs, state: &OnePassword, cx: &ViewCx) -> View {
    let new = state.vault_for_new().map(|vault| {
        paragraph(format!(
            "A login that is new here goes into {}.",
            clean(&vault.name, 60)
        ))
        .id("one-password.takes-new")
    });
    body(
        [
            paragraph("These are the same as here. Take the box away, and a vault stays apart: nothing more comes from it, and what has come stays here as it is."),
            vaults(same, state, cx).grow(),
        ]
        .into_iter()
        .chain(new)
        .chain([says(same)]),
    )
}

fn differences_page(same: &SameAs, state: &OnePassword, cx: &ViewCx) -> View {
    let all = words::differences(state);
    if all.is_empty() {
        return empty(
            "one-password.no-differences",
            "Everything is the same",
            "What 1Password can’t give or take would be here, such as an attached file.",
        )
        .surface(Part::Sunk);
    }
    let headings = words::headings(state);
    let groups = headings
        .into_iter()
        .map(|(words, count)| Group::titled(format!("{words} ({count})"), count));
    let chosen = same.chosen.min(all.len() - 1);
    let list = List::new(DIFFERENCES, all.len())
        .name("What isn’t the same")
        .groups(groups)
        .selection(&Selection::one(chosen))
        .show(cx, |at| {
            let stay = all[at];
            let title = clean(&stay.title, 60);
            let named_ = stay.id.as_ref().and_then(|id| same.names.get(id));
            let icon = named_.map_or("browser", |one| one.icon);
            row([named(icon, title.as_str(), false)])
                .id(format!("one-password.difference.{at}"))
                .role(Kit::ListItem)
                .name(title)
        })
        .surface(Part::Sunk)
        .bar_when_needed()
        .grow();
    let stay = all[chosen];
    let lines = cx.look().size.keys_parts.difference;
    body([
        list,
        column([paragraph(words::why(state, stay)).id("one-password.why")])
            .align(Align::Stretch)
            .height(lines)
            .rigid(),
        row([button("one-password.entry", "Show entry").enabled(stay.id.is_some())]),
    ])
}

/// The four steps of `docs/DOMA_KEYS.md`. Nobody but 1Password can see whether a passkey is still there.
fn trial(same: &SameAs) -> View {
    let step = |at: usize, words: String| {
        row([
            text(format!("{at}.")).strong().width(18.0).rigid(),
            paragraph(words).grow(),
        ])
        .gap(6.0)
        .align(Align::Start)
    };
    wizard(
        banner(
            "question",
            "Try it once with a login that nobody needs",
            "1Password doesn’t promise that a login keeps its passkey when another program changes its password.",
        ),
        body([
            step(1, format!("On your phone, make a login named {TRIAL} for webauthn.io, with a password, and add a passkey for it on that site.")),
            step(2, "Wait until it is here, and change its password in Doma Keys. Changes of this one always go to 1Password.".into()),
            step(3, "Look at it in 1Password. The new password has to be there, and so has the passkey. Then sign in at webauthn.io with the passkey.".into()),
            step(4, "If both work, turn it on here. If not, cancel, and bring the login back with View Item History in 1Password.".into()),
            says(same),
        ]),
        foot("It works, turn it on", same.is_free()),
    )
}

fn turn_off(same: &SameAs, state: &OnePassword) -> View {
    let sign_in = match (&state.app, state.keeps_password) {
        (Some(_), _) => {
            "You can turn it on again at any time. It finds everything that is on both sides, and doubles nothing."
        }
        (None, _) => {
            "Doma forgets the sign-in. You can turn it on again at any time. It finds everything that is on both sides, and doubles nothing."
        }
    };
    wizard(
        banner(
            "question",
            "Turn it off?",
            "All entries stay, here and in 1Password.",
        ),
        body([
            paragraph(
                "From then on, a password that you make on your phone doesn’t get here any more, and one from here doesn’t get to your phone.",
            ),
            paragraph(sign_in),
            says(same),
        ]),
        foot("Turn off", same.is_free()),
    )
}

fn newer() -> View {
    dialog(
        "info",
        [
            text("Doma Keys is newer than this window").strong(),
            paragraph("Close this window and Doma Keys, and open them again."),
        ],
        [button("one-password.close", "Close")
            .on_return()
            .on_escape()],
    )
}
