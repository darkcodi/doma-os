//! Search leaves the account selector, actions and message header in place.
use super::{FIND, RESULTS, Window, letter};
use doma_mail_core::Error;
use doma_toolkit::*;

pub(super) fn bar(app: &Window, cx: &ViewCx) -> View {
    let size = &cx.look().size;
    let query = search_field(FIND, app.search.text.as_str())
        .name("Search mail")
        .hint("Search mail")
        .tooltip("Search mail (Ctrl+F). Try from:, to:, cc:, subject: or quotes for exact words.")
        .grow();
    let scope = drop_down(
        "mail.scope",
        Some(usize::from(app.search.inbox_only)),
        [Choice::new("All Mail"), Choice::new("Inbox")],
    )
    .name("Search in")
    .width(size.mail.status)
    .rigid();
    let clear = button("mail.clear", "Clear")
        .compact()
        .tooltip("Return to Inbox (Esc)")
        .enabled(!app.search.text.is_empty())
        .rigid();
    row([
        text("Search:").rigid(),
        scope,
        field_box(Some("search".into()), query, None).grow(),
        clear,
    ])
    .align(Align::Center)
    .gap(size.unit)
    .padding(size.unit)
    .rigid()
}

fn number(value: usize) -> String {
    let digits = value.to_string();
    let mut grouped = String::new();
    for (at, digit) in digits.chars().enumerate() {
        if at > 0 && (digits.len() - at).is_multiple_of(3) {
            grouped.push(',');
        }
        grouped.push(digit);
    }
    grouped
}

pub(super) fn count(total: usize) -> String {
    if total == 1 {
        "1 result".into()
    } else {
        format!("{} results", number(total))
    }
}

pub(super) fn progress(app: &Window) -> Option<String> {
    let offline = app.fetch_error == Some(Error::Offline)
        || matches!(app.indexed, Some((Err(Error::Offline), _)));
    let stopped = app.fetch_error.is_some() || matches!(app.indexed, Some((Err(_), _)));
    let running = matches!(app.indexed, Some((Ok(_), false))) && !stopped;
    if let Some(coverage) = app.search.coverage {
        let (ready, total) = (number(coverage.indexed), number(coverage.total));
        if coverage.indexed < coverage.total {
            if running {
                return Some(format!(
                    "Getting mail for search. {ready} of {total} messages ready."
                ));
            }
            let before = if offline { "Offline. " } else { "" };
            return Some(format!(
                "{before}{ready} of {total} messages available to search."
            ));
        }
        if offline {
            return Some(format!("Offline. {ready} messages available to search."));
        }
    }
    if stopped && app.search.coverage.is_none() && (app.search.active() || app.indexed.is_some()) {
        return Some("Mail couldn't update the messages available to search.".into());
    }
    if app.search.active() && app.search.pending && app.search.rows.messages.is_empty() {
        return Some("Searching...".into());
    }
    None
}

pub(super) fn search_list(app: &Window, cx: &ViewCx) -> View {
    // During the first layout after typing, the previous list is still
    // available. Remember the exact visible portion, even if the selected
    // message was scrolled out of view.
    if !cx.is_trial()
        && let Some((at, _)) = cx.scroll_place(super::LIST)
    {
        app.search.scroll.set(Some(at.y as f32 / cx.scale()));
    }
    let size = &cx.look().size;
    let s = &app.search;
    let caption = if s.pending && s.rows.messages.is_empty() {
        "Searching...".into()
    } else {
        count(s.rows.total)
    };
    let list = List::new(RESULTS, s.rows.messages.len())
        .name("Search results")
        .selection(&Selection::maybe(s.selected))
        .menu_on_rows()
        .row_height(size.mail.letter)
        .header(header([
            label("mail.matches", caption).cut_end().grow().paddings(
                0.0,
                size.list.padding,
                0.0,
                size.list.padding,
            ),
            text("Received")
                .rigid()
                .paddings(0.0, size.list.padding, 0.0, size.list.padding),
        ]))
        .show(cx, |at| letter(app, &s.rows.messages[at], cx))
        .bar_when_needed()
        .surface(Part::Sunk);
    let more = (s.rows.messages.len() < s.rows.total).then(|| {
        row([link("mail.more", "Show more results").disabled(s.pending)])
            .justify(Justify::Center)
            .padding(size.unit)
            .rigid()
    });
    column(std::iter::once(list).chain(more))
}

pub(super) fn empty_results(app: &Window) -> View {
    let s = &app.search;
    if s.failed {
        return problem(
            "mail.failed-search",
            "Mail couldn't search saved messages",
            "Try searching again.",
            button("mail.retry-search", "Try again"),
        );
    }
    let (what, more) = if s.pending {
        ("Searching...", "")
    } else if s.rows.total > 0 {
        ("Select a message to read it", "")
    } else if s.coverage.is_none() {
        (
            "No messages available to search",
            "Mail needs a connection to get your messages.",
        )
    } else if s.coverage.is_some_and(|p| p.indexed < p.total) {
        (
            "No results in saved messages",
            "Some messages are still missing.",
        )
    } else {
        ("No results", "Try other words or clear the search.")
    };
    empty("mail.empty", what, more)
}
