//! What a place shows that has nothing to show.

use accesskit::Role as Kit;

use crate::{
    controls::{icon, paragraph},
    style::Align,
    view::{View, spacer},
};

/// Stands where a list would be: why it is empty, and what would fill it.
///
/// ```
/// use doma_toolkit::{Part, empty};
/// empty("search.empty", "Nothing found", "Search looks in app names, settings and the files of this folder.").surface(Part::Sunk);
/// ```
///
/// Words that fit into one line of a list look better there, softly: `text("Nothing. Everything in Home is kept").soft()`.
#[track_caller]
pub fn empty(id: impl Into<String>, what: impl Into<String>, more: impl Into<String>) -> View {
    middle(id.into(), None, what.into(), more.into(), None).role(Kit::Status)
}

/// Stands where content would be that can't be shown: what went wrong and a button that helps.
///
/// ```
/// use doma_toolkit::{button, problem};
/// problem(
///     "software.problem",
///     "The list of apps can't be read",
///     "It is made again with the next update.",
///     button("software.again", "Try again"),
/// );
/// ```
#[track_caller]
pub fn problem(
    id: impl Into<String>,
    what: impl Into<String>,
    more: impl Into<String>,
    help: impl Into<Option<View>>,
) -> View {
    middle(
        id.into(),
        Some("error"),
        what.into(),
        more.into(),
        help.into(),
    )
    .role(Kit::Alert)
}

/// In the middle of the place, a little above it.
#[track_caller]
fn middle(
    id: String,
    picture: Option<&str>,
    what: String,
    more: String,
    help: Option<View>,
) -> View {
    let words = paragraph(what.as_str())
        .text_center()
        .strong()
        .id(format!("{id}.what"));
    let more = (!more.is_empty()).then(|| {
        paragraph(more)
            .text_center()
            .soft()
            .id(format!("{id}.more"))
            .max_width(320.0)
            .margins(4.0, 0.0, 0.0, 0.0)
    });
    let help = help.map(|help| crate::row([help]).margins(12.0, 0.0, 0.0, 0.0));
    let picture = picture.map(|name| crate::row([icon(name, 32.0)]).margins(0.0, 0.0, 8.0, 0.0));
    let content = std::iter::once(spacer().share(2.0))
        .chain(picture)
        .chain([words])
        .chain(more)
        .chain(help)
        .chain([spacer().share(3.0)]);
    crate::column(content)
        .align(Align::Center)
        .padding(12.0)
        .id(id)
        .name(what)
        .grow()
}
