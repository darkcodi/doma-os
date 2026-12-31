//! What a person fills in and answers: check boxes, choices, sliders, group boxes, forms and dialogs. Each is one file.
//!
//! None of them changes itself. A check box says [`What::Change`](crate::What::Change) with the new value, and looks
//! different once the app has put that value into its state.

mod check;
mod dialog;
mod drop_down;
mod empty;
mod form;
mod frame;
mod own_frame;
mod pages;
mod progress;
mod sheet;
mod slider;
mod split;
mod wizard;

pub use check::{
    CheckBox, CheckKind, check_box, check_box_with, radio, radio_with, radios, radios_across,
    switch, tick,
};
pub use dialog::{Countdown, alert, buttons, countdown, dialog, in_the_middle};
pub use drop_down::{Choice, DropDown, drop_down};
pub use empty::{empty, problem};
pub use form::{Form, GroupBox, facts, form, group, heading, line};
pub use frame::framed;
pub use own_frame::{own_frame, use_own_frame};
pub use pages::{OpenTab, TabSign, open_tabs, tabs};
pub use progress::{Progress, progress};
pub use sheet::{sheet, sheet_buttons};
pub use slider::{Slider, slider};
pub use split::{Splitter, splitter, splitter_down};
pub use wizard::{banner, tall_banner, wizard, wizard_buttons, wizard_cover};

use crate::controls::RichText;

impl From<&str> for RichText {
    fn from(text: &str) -> RichText {
        RichText::new().plain(text)
    }
}

impl From<String> for RichText {
    fn from(text: String) -> RichText {
        RichText::new().plain(&text)
    }
}
