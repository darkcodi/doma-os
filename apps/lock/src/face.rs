//! The picture that somebody has chosen for themselves, in a sunken frame, as it stands beside their name.

use doma_profile::Portrait;
use doma_toolkit::{Align, Justify, Kit, Look, Part, View, glyph, icon, row};

/// The drawing alone, without a frame.
pub fn drawing(portrait: Portrait) -> View {
    glyph(format!("person-{}", portrait.name()))
}

/// How wide and high it is with its frame.
pub fn size(look: &Look) -> f32 {
    look.size.sign_in.picture + 2.0 * FRAME
}

/// The sunken edge around it.
const FRAME: f32 = 2.0;

/// For somebody who has chosen none, it is a person.
#[track_caller]
pub fn face(id: impl Into<String>, portrait: Option<Portrait>, look: &Look) -> View {
    let inside = portrait.map_or_else(|| icon("person", 32.0), drawing);
    let name = portrait.map_or_else(|| "No picture".into(), Portrait::title);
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
