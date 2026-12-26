//! Wizards: one page after the other, with a banner above and Back, Next and Cancel below.

use std::rc::Rc;

use accesskit::Role as Kit;

use crate::{
    control::Control,
    controls::{icon, paragraph, separator, text},
    draw::DrawCx,
    forms::buttons,
    geometry::Rect,
    look::{Look, Part, State, Type},
    style::{Align, Flow, Lay, Len},
    view::View,
};

/// One page of a wizard, which is the whole content of its window: a [`banner`] at the top, the page, a line, and the
/// buttons.
///
/// ```
/// use doma_toolkit::{banner, column, text, wizard, wizard_buttons};
/// wizard(
///     banner("doma", "Where Doma goes", "Choose the disk. Everything on it is erased."),
///     column([text("Disks:")]),
///     wizard_buttons("installer", true, "Next >", true),
/// );
/// ```
#[track_caller]
pub fn wizard(banner: View, page: View, foot: impl IntoIterator<Item = View>) -> View {
    let side = Look::built_in().size.wizard.padding;
    crate::column([
        banner,
        page.grow().paddings(side, side, side, side),
        separator().margins(0.0, side, 0.0, side),
        buttons(foot).paddings(11.0, side, 12.0, side),
    ])
    .grow()
}

/// The first or the last page of a wizard, which has no [`banner`]: Doma's houses at the left, and the page in white beside
/// them. It begins with its own title, in [`Type::Heading`].
///
/// ```
/// use doma_toolkit::{Type, column, text, wizard_buttons, wizard_cover};
/// wizard_cover(
///     column([text("Install Doma").text(Type::Heading)]),
///     wizard_buttons("installer", false, "Next >", true),
/// );
/// ```
#[track_caller]
pub fn wizard_cover(page: View, foot: impl IntoIterator<Item = View>) -> View {
    let sizes = &Look::built_in().size.wizard;
    let side = sizes.padding;
    let houses = crate::column([
        // The page has a title of its own, and nobody has to hear this one.
        text("Doma").text(Type::Banner).role(crate::Role::None),
        crate::spacer(),
        icon("doma", sizes.houses).align_self(Align::Center),
    ])
    .paddings(side, side, side, side)
    .width(sizes.side)
    .rigid()
    .surface(Part::WizardSide);
    let page = page
        .grow()
        .paddings(side, side, side, side)
        .surface(Part::WizardPage);
    crate::column([
        crate::row([houses, page]).align(Align::Stretch).grow(),
        separator(),
        buttons(foot).paddings(11.0, side, 12.0, side),
    ])
    .grow()
}

/// `<id>.back`, `<id>.next` and `<id>.cancel`. Back and Next stand close together. Return is Next and Esc is Cancel.
///
/// On the last page `next` is what happens then, such as "Install" or "Finish".
#[track_caller]
pub fn wizard_buttons(
    id: impl Into<String>,
    can_go_back: bool,
    next: impl Into<String>,
    can_go_on: bool,
) -> [View; 3] {
    let id = id.into();
    [
        crate::button(format!("{id}.back"), "< Back")
            .enabled(can_go_back)
            .margins(0.0, -Look::built_in().size.button.between, 0.0, 0.0),
        crate::button(format!("{id}.next"), next)
            .on_return()
            .enabled(can_go_on)
            .margins(0.0, 4.0, 0.0, 0.0),
        crate::button(format!("{id}.cancel"), "Cancel").on_escape(),
    ]
}

/// The white strip at the top of a wizard: what this page is about in bold, a line about it, and an icon at the right.
#[track_caller]
pub fn banner(
    picture: impl Into<String>,
    title: impl Into<String>,
    words: impl Into<String>,
) -> View {
    let words: String = words.into();
    let words = (!words.is_empty()).then(|| paragraph(words).margins(2.0, 0.0, 0.0, 12.0));
    let title = text(title).strong().role(Kit::Heading);
    let all = crate::column(std::iter::once(title).chain(words)).grow();
    let row = crate::row([all, icon(picture, 32.0)])
        .gap(16.0)
        .align(Align::Center)
        .paddings(0.0, 16.0, 0.0, 16.0);
    View {
        control: Some(Rc::new(Banner { tall: false })),
        ..View::new()
    }
    .child(row.grow())
}

/// The large banner of signing in, the lock screen, and the first page of a wizard: the logo of 64, a name in large
/// letters, a line below it, and a line that fades out to the right.
///
/// ```
/// use doma_toolkit::tall_banner;
/// tall_banner("Doma", "Version 1.0");
/// ```
#[track_caller]
pub fn tall_banner(title: impl Into<String>, words: impl Into<String>) -> View {
    let title = text(title).text(Type::Banner).role(Kit::Heading);
    let words = text(words);
    let row = crate::row([icon("doma", 64.0), crate::column([title, words]).grow()])
        .gap(19.0)
        .align(Align::Center)
        .paddings(0.0, 9.0, 0.0, 9.0);
    View {
        control: Some(Rc::new(Banner { tall: true })),
        ..View::new()
    }
    .child(row.grow())
}

#[derive(Debug, PartialEq)]
struct Banner {
    tall: bool,
}

impl Control for Banner {
    fn lay(&self, _: &View, look: &Look) -> Lay {
        let height = if self.tall {
            look.size.wizard.banner
        } else {
            58.0
        };
        Lay {
            flow: Some(Flow::Column),
            height: Some(Len::Px(height)),
            // The line at the bottom doesn't move what is in the middle.
            padding: [Some(Len::Px(0.0)); 4],
            shrink: Some(0.0),
            ..Lay::default()
        }
    }

    fn surface(&self, _: &View) -> Option<Part> {
        Some(Part::Banner)
    }

    fn draw(&self, cx: &mut DrawCx) {
        if self.tall {
            let rect = cx.rect();
            let high = cx.px(cx.look.size.wizard.rule);
            let bottom = rect.bottom() - cx.px(1.0);
            let rule = Rect::new(rect.x, bottom - high, rect.width, high);
            cx.surface_as(Part::BannerRule, State::Rest, rule);
        }
    }
}
