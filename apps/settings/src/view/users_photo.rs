//! A photo of your own: its line in the window with the pictures, and what stands beside the files where one is chosen.

use super::chooser;
use doma_lock::face;
use doma_look::Picture;
use doma_toolkit::{
    Align, Extent, Fit, Justify, Kit, Look, Part, View, WindowSpec, button, column, icon, image,
    label, paragraph, row, text,
};
use std::sync::Arc;

pub const BROWSE: &str = "settings.users.photo.browse";

/// The window with the files, without its frame. There is a photo beside the list.
const FILES: (f32, f32) = (420.0, 320.0);
/// How large that photo is, and how wide the words below it.
const PREVIEW: f32 = 96.0;
const WORDS: f32 = 100.0;

/// The line above Doma's drawings. The photo is held as the drawing that is chosen would be.
pub fn line(photo: Option<&Arc<Picture>>, look: &Look) -> View {
    let side = look.size.sign_in.picture;
    let inside = match photo {
        Some(picture) => face::photo(picture.clone(), look),
        None => row([icon("person", 32.0)])
            .size(side, side)
            .align(Align::Center)
            .justify(Justify::Center),
    };
    let part = match photo {
        Some(_) => Part::Held,
        None => Part::Flat,
    };
    let tile = row([row([inside]).surface(Part::Sunk).padding(2.0).rigid()])
        .surface(part)
        .padding(3.0)
        .rigid()
        .id("settings.users.photo")
        .role(Kit::Image)
        .name("A photo of your own")
        .value(if photo.is_some() { "chosen" } else { "none" })
        .profile_key("account.picture");
    let title = text("A photo of your own").strong();
    let words = match photo {
        // An odd height, as the button beside it has, so that the words of both stand on one line.
        Some(_) => title.height(look.size.field.height),
        None => column([title, label("settings.users.photo.says", "None yet").soft()]).gap(2.0),
    };
    row([tile, words.grow(), button(BROWSE, "Browse…").rigid()])
        .gap(10.0)
        .align(Align::Center)
        .rigid()
}

/// Below the drawings, as long as there is a photo to lose.
pub fn what_a_drawing_does() -> View {
    paragraph(
        "A drawing takes the photo out of your profile. Earlier versions in your repository still have it.",
    )
    .id("settings.users.photo.goes")
    .soft()
}

/// The window with the files.
pub fn window(key: &str, parent: &str) -> WindowSpec {
    WindowSpec {
        size: Extent::Fixed(FILES.0, FILES.1),
        ..chooser::window(key, "Choose a Photo", parent).icon("person")
    }
}

/// Beside the list of files: the middle of the one that is selected.
pub fn beside(photo: Option<&Arc<Picture>>) -> View {
    let inside = match photo {
        Some(picture) => image(picture.clone(), Fit::Stretch),
        None => View::new(),
    };
    let inside = inside.size(PREVIEW, PREVIEW).rigid();
    column([
        row([inside])
            .surface(Part::Sunk)
            .padding(2.0)
            .rigid()
            .id("settings.users.photo.preview")
            .role(Kit::Image)
            .name("The photo as it will be")
            .value(if photo.is_some() { "shows" } else { "none" }),
        paragraph("The middle of the photo is used.")
            .soft()
            .width(WORDS),
    ])
    .gap(6.0)
    .align(Align::Start)
    .rigid()
}
