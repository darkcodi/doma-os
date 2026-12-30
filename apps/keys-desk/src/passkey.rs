//! The window about a passkey. Package 4.

use doma_keys::firefox::Offer;
use doma_toolkit::{Event, View, ViewCx, WindowSpec};

pub fn window(offer: &Offer) -> WindowSpec {
    WindowSpec::new(
        format!("passkey {}", offer.number),
        "Doma Keys",
        300.0,
        100.0,
    )
}

pub fn view(_offer: &Offer, _cx: &ViewCx) -> View {
    View::new()
}

/// What was clicked: nothing yet, or a row, or that it was closed.
pub fn chosen(_event: &Event, _offer: &Offer) -> Option<Option<usize>> {
    None
}
