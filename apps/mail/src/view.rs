//! The inbox, reading pane and account dialogs. Long lists only lay out visible
//! rows. The body is the same selectable, wrapping paper as a file in Notepad.

use crate::{
    app::{Dialog, Login, Window},
    reply::{Phase, Reply},
    worker::Action,
};
use doma_mail_core::{Error, Header};
use doma_toolkit::*;

pub const MAIN: &str = "main";
pub const LIST: &str = "mail.list";
pub const RESULTS: &str = "mail.results";
pub const FIND: &str = "mail.find";
pub const LOGIN: &str = "login";
pub const REMOVE: &str = "remove";
pub const REPLY: &str = "reply";
pub const PICTURES: &str = "pictures";
mod pictures;
mod search;

pub fn windows(app: &Window) -> Vec<WindowSpec> {
    let size = &Look::built_in().size.mail;
    let [w, h] = size.window;
    let [min_w, min_h] = size.least;
    let mut windows = vec![WindowSpec::new(MAIN, "Mail", w, h).min_size(min_w, min_h)];
    if let Some(dialog) = &app.dialog {
        windows.push(match dialog {
            Dialog::Logos(_) => {
                WindowSpec::dialog(crate::logos::DIALOG, "Sender logos", MAIN, size.account)
            }
            Dialog::Pictures { .. } => WindowSpec::dialog(PICTURES, "Mail", MAIN, size.account),
            Dialog::Login(login) => {
                let title = if login.replacing {
                    "Sign in again"
                } else {
                    "Add a Gmail account"
                };
                WindowSpec::dialog(LOGIN, title, MAIN, size.account)
            }
            Dialog::Remove { .. } => {
                WindowSpec::dialog(REMOVE, "Remove account", MAIN, size.account)
            }
            Dialog::Reply(_) => {
                let [w, h] = size.reply;
                WindowSpec {
                    kind: Kind::Dialog {
                        parent: MAIN.into(),
                    },
                    ..WindowSpec::new(REPLY, "Reply", w, h).min_size(size.account, min_h)
                }
            }
        });
    }
    windows
}

pub fn show(app: &Window, window: &str, cx: &ViewCx) -> View {
    match (window, &app.dialog) {
        (crate::logos::DIALOG, Some(Dialog::Logos(enabled))) => {
            crate::logos::settings(app, *enabled, cx)
        }
        (PICTURES, Some(Dialog::Pictures { remember })) => pictures::confirm(app, *remember, cx),
        (LOGIN, Some(Dialog::Login(login))) => setup(login, app.google, cx),
        (REMOVE, Some(Dialog::Remove { busy, error })) => remove(app, *busy, error.as_deref()),
        (REPLY, Some(Dialog::Reply(reply))) => compose(reply, cx),
        _ => main(app, cx),
    }
}

pub fn replies(app: &Window) -> [MenuItem; 2] {
    [
        MenuItem::new("mail.reply", "Reply...")
            .keys("Ctrl+R")
            .icon("mail-reply")
            .enabled(app.can_reply()),
        MenuItem::new("mail.reply-all", "Reply all...")
            .keys("Ctrl+Shift+R")
            .enabled(app.can_reply()),
    ]
}

pub fn actions(app: &Window) -> Vec<MenuItem> {
    let [reply, all] = replies(app);
    vec![
        reply,
        all,
        MenuItem::new("mail.mark", "Mark as read")
            .keys("Ctrl+Q")
            .icon("mail-read")
            .enabled(app.can_change(Action::Read)),
        MenuItem::line(),
        MenuItem::new("mail.spam", "Mark as spam")
            .icon("warning")
            .enabled(app.can_change(Action::Spam)),
        MenuItem::new("mail.trash", "Move to Trash")
            .keys("Delete")
            .icon("trash")
            .enabled(app.can_change(Action::Trash)),
    ]
}

pub fn rendering(app: &Window) -> Vec<MenuItem> {
    let Some(preview) = app.preview.as_ref().filter(|p| p.message.html.is_some()) else {
        return Vec::new();
    };
    let once = if preview.rendered.is_some() {
        "Show plain text"
    } else {
        "Show formatted message"
    };
    let mut options = vec![
        MenuItem::new("mail.once", once)
            .disabled(preview.rendered.is_none() && preview.pictures.rendering.is_some()),
    ];
    if let Some(sender) = preview.message.render_sender()
        && app.always()
    {
        options.push(MenuItem::line());
        options.push(
            MenuItem::new(
                "pictures.always",
                format!("Always get pictures from {sender}"),
            )
            .checked(true),
        );
    }
    options
}

fn menus(app: &Window) -> View {
    let current = app.address().is_some() && app.changing.is_none();
    let mut message = actions(app);
    let render = rendering(app);
    if !render.is_empty() {
        message.push(MenuItem::line());
        message.extend(render);
    }
    menu_bar([
        Menu::new(
            "mail.file",
            "File",
            [
                MenuItem::new("mail.add", "Add account...")
                    .enabled(app.ready && app.changing.is_none()),
                MenuItem::new("mail.again", "Sign in again...").enabled(current),
                MenuItem::new("mail.remove", "Remove account...").enabled(current),
                MenuItem::line(),
                MenuItem::new("mail.close", "Close").keys("Alt+W"),
            ],
        ),
        Menu::new("mail.message", "Message", message),
        Menu::new(
            "mail.view",
            "View",
            [
                MenuItem::new("mail.search", "Search mail")
                    .keys("Ctrl+F")
                    .enabled(current),
                MenuItem::new("mail.refresh", "Refresh")
                    .keys("F5")
                    .icon("refresh")
                    .enabled(current && !app.fetching),
                MenuItem::new("mail.older", "Show older messages").enabled(
                    current
                        && !app.search.active()
                        && !app.fetching
                        && app.inbox.messages.len() < app.inbox.total,
                ),
                MenuItem::line(),
                MenuItem::new("mail.logos", "Sender logos...")
                    .enabled(current && app.prefs.current.is_some()),
            ],
        ),
    ])
}

fn main(app: &Window, cx: &ViewCx) -> View {
    let size = &cx.look().size;
    let mut parts = vec![menus(app)];
    if !app.ready {
        let waiting = match &app.warning {
            None => empty("mail.opening", "Opening Mail...", ""),
            Some(error) => problem(
                "mail.failed",
                "Mail couldn't open your accounts",
                error,
                button("mail.retry-open", "Try again"),
            ),
        };
        parts.push(waiting.surface(Part::Sunk));
    } else if app.accounts.is_empty() {
        if let Some(warning) = &app.warning {
            parts.push(paragraph(warning).id("mail.warning").surface(Part::Tip));
        }
        parts.push(
            column([
                spacer().share(2.0),
                icon("mail", size.icon),
                label("mail.welcome", "Add a Gmail account to read your mail").strong(),
                button("mail.start", "Add account...").first_focus(),
                spacer().share(3.0),
            ])
            .align(Align::Center)
            .gap(size.unit * 2.0)
            .surface(Part::Sunk)
            .grow(),
        );
    } else {
        let max =
            (cx.window_size().0 - size.mail.reading - size.pane.divider).max(size.mail.narrow);
        let left = app.width.clamp(size.mail.narrow, max);
        let account = drop_down(
            "mail.account",
            Some(app.account),
            app.accounts
                .iter()
                .map(|address| Choice::new(address).icon("mail")),
        )
        .name("Gmail account")
        .tooltip(app.address().unwrap_or_default())
        .disabled(app.changing.is_some());
        let picker = row([account.height(size.tool.height).grow()])
            .align(Align::Start)
            .surface(Part::ToolBar)
            .paddings(size.tool.line + size.tool.top, size.unit, 0.0, size.unit)
            .width(left + size.pane.divider)
            .rigid();
        let compact = cx.window_size().0 - left < size.mail.account;
        parts.push(
            row([picker, tools(app, compact).grow()])
                .align(Align::Stretch)
                .rigid(),
        );
        parts.push(search::bar(app, cx));
        if let Some(warning) = &app.warning {
            let mut controls = vec![paragraph(warning).id("mail.warning").grow()];
            if app.fetch_error == Some(Error::SignIn) {
                controls.push(link("mail.reconnect", "Sign in again...").rigid());
            }
            controls.push(link("mail.dismiss", "Dismiss").rigid());
            parts.push(
                row(controls)
                    .surface(Part::Tip)
                    .align(Align::Center)
                    .padding(size.unit)
                    .gap(size.unit * 2.0)
                    .rigid(),
            );
        }
        let messages = if app.search.active() {
            search::search_list(app, cx)
        } else {
            list(app, cx)
        };
        parts.push(
            row([
                messages.width(left).rigid(),
                splitter("mail.split", left, size.mail.narrow..=max),
                reading(app, cx, left).grow(),
            ])
            .align(Align::Stretch)
            .grow(),
        );
    }
    parts.push(status(app, cx));
    column(parts)
}

fn tools(app: &Window, compact: bool) -> View {
    let short = |id, picture, words| {
        if compact {
            tool(id, picture).tip(words)
        } else {
            tool(id, picture).words(words)
        }
    };
    tool_bar([
        short("mail.refresh", "refresh", "Refresh")
            .disabled(app.changing.is_some() || app.fetching)
            .tooltip("Refresh (F5)"),
        tool_line(),
        tool("mail.reply", "mail-reply")
            .words("Reply")
            .with_drop()
            .tooltip("Reply (Ctrl+R)")
            .enabled(app.can_reply()),
        tool("mail.mark", "mail-read")
            .words("Mark as read")
            .tooltip("Mark as read (Ctrl+Q)")
            .enabled(app.can_change(Action::Read)),
        tool_line(),
        short("mail.spam", "warning", "Spam")
            .tooltip("Mark as spam")
            .enabled(app.can_change(Action::Spam)),
        short("mail.trash", "trash", "Trash")
            .tooltip("Move to Trash (Delete)")
            .enabled(app.can_change(Action::Trash)),
    ])
}

fn status(app: &Window, cx: &ViewCx) -> View {
    let rows = if app.search.active() {
        &app.search.rows
    } else {
        &app.inbox
    };
    let shown = rows.messages.len();
    let total = rows.total;
    let progress = search::progress(app);
    let words = match app.changing {
        Some(Action::Read) => "Marking as read...".into(),
        Some(Action::Spam) => "Moving to Spam...".into(),
        Some(Action::Trash) => "Moving to Trash...".into(),
        Some(Action::Undo) => "Moving back to Inbox...".into(),
        None if app.fetching && !app.search.active() => "Getting messages...".into(),
        None if app.note.is_some() => app.note.clone().unwrap_or_default(),
        None if app.accounts.is_empty() => String::new(),
        None if let Some(progress) = progress => progress,
        None if app.search.active() => search::count(total),
        None if app.fetch_error.is_some() && shown == 0 => "Couldn't get messages".into(),
        None if app.fetch_error.is_some() => "Showing saved messages".into(),
        None if shown < total => format!("{shown} of {total} messages"),
        None if total == 1 => "1 message".into(),
        None => format!("{total} messages"),
    };
    let unread = rows.messages.iter().filter(|h| h.unread).count();
    let count = if app.accounts.is_empty() {
        String::new()
    } else if shown < total {
        format!("{unread} unread in view")
    } else {
        format!("{unread} unread")
    };
    let status = label("mail.status", &words).tooltip(words).cut_end();
    let status = if let Some((_, action)) = &app.moved {
        let title = if *action == Action::Spam {
            "Undo Spam"
        } else {
            "Undo Trash"
        };
        row([
            status.grow(),
            link("mail.undo", title)
                .shortcut("Ctrl+Z")
                .disabled(app.changing.is_some())
                .rigid(),
        ])
        .gap(cx.look().size.unit * 2.0)
        .align(Align::Center)
    } else {
        status
    };
    status_bar([
        status,
        label("mail.unread", count).width(cx.look().size.mail.status),
    ])
}

fn list(app: &Window, cx: &ViewCx) -> View {
    app.logos.watch(app, cx);
    let size = &cx.look().size;
    let count = app.inbox.messages.len();
    let mut list = List::new(LIST, count)
        .name("Inbox")
        .selection(&Selection::maybe(app.selected))
        .menu_on_rows()
        .row_height(size.mail.letter)
        .header(header([
            text("Inbox")
                .grow()
                .paddings(0.0, size.list.padding, 0.0, size.list.padding),
            text("Received")
                .rigid()
                .paddings(0.0, size.list.padding, 0.0, size.list.padding),
        ]))
        .show(cx, |at| letter(app, &app.inbox.messages[at], cx))
        .bar_when_needed()
        .surface(Part::Sunk)
        .first_focus();
    if !cx.is_trial()
        && let Some(scroll) = &mut list.scroll
    {
        scroll.to = app.search.scroll.take().map(|y| cx.px(y));
    }
    let older = (count < app.inbox.total).then(|| {
        row([link("mail.older", "Show older messages")
            .disabled(app.fetching || app.changing.is_some())])
        .justify(Justify::Center)
        .padding(size.unit)
        .rigid()
    });
    column(std::iter::once(list).chain(older))
}

fn subject(header: &Header) -> &str {
    if header.subject.is_empty() {
        "(No subject)"
    } else {
        &header.subject
    }
}

fn sender(header: &Header) -> &str {
    if header.sender.is_empty() {
        "Unknown sender"
    } else {
        &header.sender
    }
}

fn when(header: &Header, cx: &ViewCx, full: bool) -> String {
    let Ok(time) = jiff::Timestamp::from_second(header.date) else {
        return String::new();
    };
    if header.date == 0 {
        return String::new();
    }
    let time = time.to_zoned_datetime(cx.now().time_zone().clone());
    let format = if full {
        "%a, %-d %b %Y, %H:%M"
    } else if time.date() == cx.now().date() {
        "%H:%M"
    } else if time.year() == cx.now().year() {
        "%-d %b"
    } else {
        "%-d %b %y"
    };
    time.strftime(format).to_string()
}

fn letter(app: &Window, header: &Header, cx: &ViewCx) -> View {
    let size = &cx.look().size;
    let title = subject(header);
    let who = sender(header);
    let heading = text(title).cut_end();
    let heading = if header.unread {
        heading.strong()
    } else {
        heading
    };
    let top = row([
        text(who).cut_end().grow(),
        text(when(header, cx, false)).soft().rigid(),
    ])
    .gap(size.unit);
    let details = column([top, heading]).grow();
    row([app.logos.mark(header, cx), details])
        .align(Align::Center)
        .gap(size.list.padding)
        .paddings(0.0, size.list.padding, 0.0, size.list.padding)
        .id(format!(
            "mail.letter.{}.{}",
            header.id.validity, header.id.uid
        ))
        .name(title)
        .value(format!(
            "{} · {who} · {}",
            if header.unread { "Unread" } else { "Read" },
            when(header, cx, true)
        ))
        .with_menu()
}

fn reading(app: &Window, cx: &ViewCx, left: f32) -> View {
    let size = &cx.look().size;
    let Some(header) = app.header() else {
        if app.search.active() {
            return search::empty_results(app).surface(Part::Sunk);
        }
        let (what, more) = if app.fetching {
            ("Getting messages...", "")
        } else if app.inbox.messages.is_empty() {
            if app.fetch_error == Some(Error::SignIn) {
                (
                    "No messages to show",
                    "Choose Sign in again in the File menu.",
                )
            } else if app.fetch_error.is_some() {
                ("No messages to show", "Try Refresh when you're connected.")
            } else {
                ("Your inbox is empty", "")
            }
        } else {
            ("Select a message to read it", "")
        };
        return empty("mail.empty", what, more).surface(Part::Sunk);
    };
    let subject = subject(header);
    let who = sender(header);
    let from = if header.from.is_empty() || who == header.from {
        who.to_string()
    } else {
        // Put the actual address first. A long display name could otherwise
        // hide a different sender behind the ellipsis on small screens.
        format!("{} ({who})", header.from)
    };
    let inset = size.unit * 2.0;
    let from = label("mail.from", &from).tooltip(from).cut_end();
    let mut details = vec![
        [text("From:"), from],
        [
            text("Received:"),
            label("mail.date", when(header, cx, true)).cut_end(),
        ],
    ];
    let mut extra = Vec::new();
    let body = if let Some(preview) = &app.preview {
        if !cx.is_trial() {
            // Reserve a scrollbar even for short letters so that wrapping
            // cannot toggle it on and off between two renderings.
            let width = cx.px(cx.window_size().0)
                - cx.px(left)
                - cx.px(size.pane.divider)
                - cx.px(size.scroll.width)
                - 2 * cx.px(inset);
            preview
                .pictures
                .fit(crate::render::Pane::new(width, cx.scale()));
        }
        for (id, caption, value) in [
            ("mail.to", "To:", &preview.message.addresses.to),
            ("mail.copy", "Cc:", &preview.message.addresses.cc),
        ] {
            if !value.is_empty() {
                details.push([text(caption), label(id, value).tooltip(value).cut_end()]);
            }
        }
        if !preview.message.attachments.is_empty() {
            let names = &preview.message.attachments;
            extra.push(
                row([
                    drop_down(
                        "mail.attachments",
                        Some(preview.attachment),
                        names.iter().map(Choice::new),
                    )
                    .name("Attachments")
                    .tooltip(&names[preview.attachment])
                    .disabled(preview.opening)
                    .grow(),
                    button("mail.open-attachment", "Open")
                        .disabled(preview.opening)
                        .tooltip("Open attachment"),
                ])
                .gap(size.unit)
                .align(Align::Center),
            );
        }
        if let Some(strip) = pictures::strip(&preview.pictures, cx) {
            extra.push(strip);
        }
        if let Some(picture) = &preview.rendered {
            scroll(
                "mail.formatted",
                image(picture.clone(), Fit::Whole)
                    .id("mail.pixels")
                    .name("Formatted message"),
            )
            .bar_when_needed()
        } else if preview.message.body.is_empty() {
            empty("mail.no-text", "This message has no text", "")
        } else {
            paper("mail.body", &preview.body, Letters::default(), true, cx)
                .name("Message text")
                .surface(Part::Plain)
                .bar_when_needed()
        }
    } else if let Some(error) = &app.preview_error {
        let help = match error {
            _ if app.search.active() => link("mail.retry-search", "Try again"),
            Error::Changed => link("mail.refresh-inbox", "Refresh the inbox"),
            Error::SignIn => link("mail.sign-in-again", "Sign in again..."),
            _ => link("mail.retry-read", "Try again"),
        };
        scroll(
            "mail.reason",
            column([paragraph(error.to_string()).id("mail.cant-read"), help]).gap(size.unit * 2.0),
        )
        .bar_when_needed()
    } else {
        empty("mail.loading", "Opening message...", "")
    };
    details.push([
        text("Subject:"),
        label("mail.subject", subject)
            .strong()
            .tooltip(subject)
            .cut_end(),
    ]);
    let fields = form(details).label_width(Track::Fit).line_gap(0.0);
    let heading = column(std::iter::once(fields).chain(extra))
        .gap(size.unit)
        .paddings(size.unit, inset, size.unit, inset)
        .surface(Part::Panel)
        .rigid();
    // At the smallest size a wrapped picture warning and the address lines
    // can fill the pane. Keep at least one line of message text visible.
    column([
        scroll("mail.details", heading).bar_when_needed().share(0.0),
        column([body])
            .padding(inset)
            .min_height(size.row + 2.0 * inset)
            .surface(Part::Sunk)
            .grow(),
    ])
}

fn setup(login: &Login, google: bool, cx: &ViewCx) -> View {
    let unit = cx.look().size.unit;
    let address = text_field("mail.address", login.address.as_str())
        .name("Email address")
        .disabled(login.busy || login.replacing);
    let mut parts = vec![
        text("Email address:"),
        if login.replacing {
            address
        } else {
            address.first_focus()
        },
    ];
    if login.google {
        parts.push(
            paragraph("Your browser will open so you can sign in with Google.")
                .margins(unit, 0.0, 0.0, 0.0),
        );
    } else {
        let password = password_field("mail.password", login.password.as_str())
            .name("Google app password")
            .disabled(login.busy);
        parts.push(text("Google app password:").margins(unit, 0.0, 0.0, 0.0));
        parts.push(if login.replacing {
            password.first_focus()
        } else {
            password
        });
        parts.push(paragraph("Turn on 2-Step Verification in Google. Create an app password for Mail and paste its 16 characters here."));
        parts.push(link("mail.passwords", "Create an app password").disabled(login.busy));
    }
    if google {
        let other = if login.google {
            "Use an app password"
        } else {
            "Use Google in the browser"
        };
        parts.push(link("mail.use-other", other).disabled(login.busy));
    }
    if let Some(error) = &login.error {
        parts.push(paragraph(error).id("mail.account-error").ink(Paint::No));
    }
    if login.busy {
        let status = if login.cancel.is_some() {
            "Waiting for Google in the browser..."
        } else {
            "Signing in..."
        };
        parts.push(label("mail.signing-in", status));
    }
    let sign = if login.google {
        "Sign in with Google"
    } else {
        "Sign in"
    };
    let disabled = login.busy
        || login.address.trim().is_empty()
        || (!login.google && login.password.is_empty());
    dialog(
        "mail",
        [column(parts).gap(unit)],
        [
            button("mail.cancel", "Cancel")
                .on_escape()
                .disabled(login.busy && login.cancel.is_none()),
            button("mail.sign-in", sign).on_return().disabled(disabled),
        ],
    )
}

fn remove(app: &Window, busy: bool, error: Option<&str>) -> View {
    let address = app.address().unwrap_or_default();
    let reason = if busy {
        "Removing the account..."
    } else {
        error
            .unwrap_or("Your mail stays in Gmail. Drafts saved only on this computer will be lost.")
    };
    alert(
        "mail.removal",
        "question",
        format!("Remove {address} from Mail?"),
        reason,
        [
            button("mail.cancel", "Cancel")
                .on_escape()
                .first_focus()
                .disabled(busy),
            button("mail.confirm-remove", "Remove").disabled(busy),
        ],
    )
}

fn compose(reply: &Reply, cx: &ViewCx) -> View {
    let size = &cx.look().size;
    let unit = size.unit;
    let address = reply.letter.header.id.account.as_str();
    let title = reply.letter.reply_subject();
    let field = |id, caption, value: &str| {
        text_field(id, value)
            .name(caption)
            .tooltip("Separate email addresses with commas")
            .disabled(reply.phase != Phase::Ready)
    };
    let mut headers = vec![[
        text("From:"),
        label("mail.sender", address).tooltip(address).cut_end(),
    ]];
    if reply.other.is_none() {
        headers.extend([
            [text("To:"), field("mail.recipient", "To", &reply.people.to)],
            [text("Cc:"), field("mail.cc", "Cc", &reply.people.cc)],
        ]);
    }
    headers.push([
        text("Subject:"),
        label("mail.original", &title).tooltip(&title).cut_end(),
    ]);
    let mut parts = vec![form(headers)];
    if let Some(google) = &reply.other {
        let copy = |id, name, value: &str, people: Option<&doma_mail_core::Recipients>| {
            let value = if value.is_empty() {
                "(Empty draft)"
            } else {
                value
            };
            let value = match people {
                Some(people) => format!("To: {}\nCc: {}\n\n{value}", people.to, people.cc),
                None => value.to_owned(),
            };
            long_text(id, value)
                .name(name)
                .wrapped()
                .text(Type::Body)
                .min_height(size.mail.conflict)
                .bar_when_needed()
        };
        parts.push(
            paragraph("Both drafts have changed. Choose the copy to keep.")
                .strong()
                .id("mail.conflict"),
        );
        parts.push(
            row([
                column([
                    text("On this computer"),
                    copy(
                        "mail.mine",
                        "Draft on this computer",
                        &reply.text,
                        Some(&reply.people),
                    ),
                ])
                .gap(unit)
                .share(1.0),
                column([
                    text("In Gmail"),
                    copy(
                        "mail.theirs",
                        "Draft in Gmail",
                        google,
                        reply.other_people.as_ref(),
                    ),
                ])
                .gap(unit)
                .share(1.0),
            ])
            .gap(unit * 2.0)
            .align(Align::Stretch)
            .grow(),
        );
        if let Some(error) = &reply.error {
            parts.push(paragraph(error).id("mail.reply-error").ink(Paint::No));
        }
        parts.push(buttons([
            button("mail.close-reply", "Cancel")
                .on_escape()
                .disabled(reply.busy()),
            button("mail.local", "Keep this computer's copy").disabled(reply.busy()),
            button("mail.google", "Keep Gmail's copy").disabled(reply.busy()),
        ]));
    } else {
        let mut edit = text_area("mail.edit", reply.text.clone())
            .name("Reply")
            .text(Type::Body)
            .bar_when_needed()
            .first_focus();
        if reply.phase != Phase::Ready {
            edit = edit.read_only();
        }
        parts.push(edit);
        if let Some(error) = &reply.error {
            parts.push(paragraph(error).id("mail.reply-error").ink(Paint::No));
        }
        parts.push(
            row([
                label(
                    "mail.draft",
                    if reply.phase == Phase::Ready && reply.people.checked().is_err() {
                        "Check the addresses in To and Cc."
                    } else {
                        reply.status
                    },
                )
                .grow(),
                buttons([
                    button("mail.close-reply", "Close")
                        .on_escape()
                        .disabled(reply.busy()),
                    button("mail.send", "Send")
                        .shortcut("Ctrl+Return")
                        .tooltip("Send (Ctrl+Enter)")
                        .enabled(reply.can_send()),
                ]),
            ])
            .align(Align::Center)
            .gap(unit),
        );
    }
    column(parts).padding(unit * 2.0).gap(unit * 2.0)
}
