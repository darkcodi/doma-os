//! The picture that somebody has chosen for themselves, in a sunken frame, as it stands beside their name: one of Doma's
//! drawings or a photo.

use doma_look::Picture;
use doma_profile::Portrait;
use doma_toolkit::{Align, Fit, Justify, Kit, Look, Part, Role, View, glyph, icon, image, row};
use std::sync::Arc;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Face {
    Drawing(Portrait),
    /// A square of pixels. [`doma_profile::PHOTO`] says where it comes from.
    Photo(Arc<Picture>),
}

impl From<Portrait> for Face {
    fn from(portrait: Portrait) -> Face {
        Face::Drawing(portrait)
    }
}

impl Face {
    /// For people: `Sailing boat`.
    pub fn title(&self) -> String {
        match self {
            Face::Drawing(portrait) => portrait.title(),
            Face::Photo(_) => "Photo".into(),
        }
    }
}

/// The drawing alone, without a frame.
pub fn drawing(portrait: Portrait) -> View {
    glyph(format!("person-{}", portrait.name()))
}

/// The photo alone, as large as a drawing.
pub fn photo(picture: Arc<Picture>, look: &Look) -> View {
    let side = look.size.sign_in.picture;
    image(picture, Fit::Stretch)
        .role(Role::None)
        .size(side, side)
        .rigid()
}

/// How wide and high it is with its frame.
pub fn size(look: &Look) -> f32 {
    look.size.sign_in.picture + 2.0 * FRAME
}

/// The sunken edge around it.
const FRAME: f32 = 2.0;

/// For somebody who has chosen none, it is a person.
#[track_caller]
pub fn face(id: impl Into<String>, face: Option<&Face>, look: &Look) -> View {
    let inside = match face {
        None => icon("person", 32.0),
        Some(Face::Drawing(portrait)) => drawing(*portrait),
        Some(Face::Photo(picture)) => photo(picture.clone(), look),
    };
    let name = face.map_or_else(|| "No picture".into(), Face::title);
    let side = size(look);
    row([inside])
        .align(Align::Center)
        .justify(Justify::Center)
        .surface(Part::Sunk)
        .size(side, side)
        .rigid()
        .id(id)
        .role(Kit::Image)
        .name(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_picture_of_the_profile_has_a_drawing() {
        let mut there: Vec<&str> = doma_look::glyph_names()
            .filter_map(|name| name.strip_prefix("person-"))
            .collect();
        let mut wanted = Portrait::ALL.map(Portrait::name).to_vec();
        there.sort_unstable();
        wanted.sort_unstable();
        assert_eq!(there, wanted);
    }
}
