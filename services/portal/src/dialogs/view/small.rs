//! The two smaller dialogs: allowing something, and sharing a screen.

use super::MAIN;
use crate::dialogs::access::{self, Access};
use crate::dialogs::ids;
use crate::dialogs::share::{self, Kind, Share};
use crate::dialogs::{Choice as Extra, Choices};
use doma_toolkit::*;

/// A question that belongs to a window of another program.
pub fn window(title: &str) -> WindowSpec {
    WindowSpec {
        size: Extent::FitHeight(Look::built_in().size.alert.width - 10.0),
        min_size: (0.0, 0.0),
        resizable: false,
        ..WindowSpec::new(MAIN, title, 400.0, 0.0)
    }
}

pub fn access(access: &Access) -> View {
    let mut words = vec![
        paragraph(access.title.as_str())
            .id(ids::access::TITLE)
            .strong(),
    ];
    if !access.body.is_empty() {
        words.push(paragraph(access.body.as_str()).id(ids::access::TEXT));
    }
    words.push(
        label(ids::access::ASKING, access.asking.as_str())
            .soft()
            .small(),
    );
    words.extend(choices(&access.choices, ids::access::choice));
    dialog(
        access.icon,
        [column(words).gap(7.0)],
        [
            // Return says no. Saying yes takes a click, or a way to the button.
            button(ids::access::ALLOW, access.allow.as_str()).enabled(access.can_allow()),
            button(ids::access::DENY, access.deny.as_str())
                .on_return()
                .on_escape()
                .first_focus(),
        ],
    )
}

pub fn access_act(access: &Access, event: &Event) -> Option<access::Act> {
    match (event.id.as_str(), &event.what) {
        (ids::access::ALLOW, What::Activate) => Some(access::Act::Allow),
        (ids::access::DENY, What::Activate) | (_, What::Close | What::Cancel) => {
            Some(access::Act::Deny)
        }
        (id, what) => {
            let (id, value) = chosen(&access.choices, id, what, ids::access::choice)?;
            Some(access::Act::Choice { id, value })
        }
    }
}

/// The questions that an app adds, each as a tick box or a drop-down.
pub fn choices(choices: &Choices, name: fn(&str) -> String) -> Vec<View> {
    let view = |choice: &Extra| {
        if choice.options.is_empty() {
            return check_box(
                name(&choice.id),
                choice.label.as_str(),
                choice.value == "true",
            );
        }
        let at = choice
            .options
            .iter()
            .position(|(id, _)| *id == choice.value);
        let options = choice.options.iter().map(|(_, label)| label.as_str());
        row([
            text(choice.label.as_str()),
            drop_down(name(&choice.id), at, options).name(choice.label.as_str()),
        ])
        .gap(8.0)
    };
    choices.all().iter().map(view).collect()
}

/// The ID and the new value of such a question.
pub fn chosen(
    choices: &Choices,
    id: &str,
    what: &What,
    name: fn(&str) -> String,
) -> Option<(String, String)> {
    let choice = choices.all().iter().find(|choice| name(&choice.id) == id)?;
    let value = match what {
        What::Change(Value::Bool(on)) => on.to_string(),
        What::Change(Value::Choice(at)) => choice.options.get(*at)?.0.clone(),
        _ => return None,
    };
    Some((choice.id.clone(), value))
}

pub fn share(share: &Share, cx: &ViewCx) -> View {
    let look = cx.look();
    let sources = share.sources();
    let picked: Selection = (0..sources.len())
        .filter(|at| share.is_picked(&sources[*at].id))
        .collect();
    let mut list = List::new(ids::share::LIST, sources.len())
        .name(share.question())
        .row_height(look.size.software.row)
        .rows_like(Part::RowTall)
        .selection(&picked);
    if share.multiple() {
        list = list.many();
    }
    let list = list
        .show(cx, |at| {
            let source = &sources[at];
            let (picture, what) = match source.kind {
                Kind::Screen => ("display", format!("The whole screen, {}", source.detail)),
                Kind::Window => ("window", source.detail.clone()),
            };
            row([
                icon(picture, 32.0),
                column([text(source.name.as_str()).strong(), text(what).soft()]).grow(),
            ])
            .gap(look.size.software.row_gap)
            .paddings(
                0.0,
                look.size.software.row_padding,
                0.0,
                look.size.software.row_padding,
            )
            .id(ids::share::source(&source.id))
            .name(source.name.as_str())
        })
        .surface(Part::Sunk)
        .grow();
    let mut parts = vec![paragraph(share.question()).strong(), list];
    if share.is_waiting() {
        parts.push(text("Looking for screens and windows…").soft());
    } else if sources.is_empty() {
        parts.push(text("There is nothing to share right now.").soft());
    }
    if share.offers_to_remember() {
        parts.push(check_box(
            ids::share::REMEMBER,
            "Don't ask again for the same one",
            share.remember,
        ));
    }
    parts.push(buttons([
        button(ids::share::CANCEL, "Cancel").on_escape(),
        button(ids::share::SHARE, "Share")
            .on_return()
            .enabled(share.can_share()),
    ]));
    let [above, side] = look.size.settings.padding;
    column(parts)
        .gap(look.size.settings.gap)
        .paddings(above, side, above, side)
}

pub fn share_act(share: &Share, event: &Event) -> Option<share::Act> {
    match (event.id.as_str(), &event.what) {
        (ids::share::SHARE, What::Activate) => Some(share::Act::Share),
        (ids::share::CANCEL, What::Activate) | (_, What::Close | What::Cancel) => {
            Some(share::Act::Cancel)
        }
        (ids::share::REMEMBER, What::Change(Value::Bool(on))) => Some(share::Act::Remember(*on)),
        (ids::share::LIST, What::Select(rows)) => {
            let sources = share.sources();
            Some(share::Act::Pick(
                rows.rows()
                    .filter_map(|at| Some(sources.get(at)?.id.clone()))
                    .collect(),
            ))
        }
        _ => None,
    }
}
