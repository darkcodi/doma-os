//! The print window, which all of Doma's apps share: at the left the printer, the pages, the paper and the margins, and at the
//! right the page as it comes out.
//!
//! An app opens it with [`doma_printing::window::show`]. [`app`] has the state and what a click does, `view` draws the window,
//! [`choice`] is what somebody can choose and what is remembered of it, and [`work`] reads what is printed, makes the pages and
//! hands them over. The pages themselves come from `doma-pages`, for the paper and for the window alike.

pub mod app;
pub mod choice;
mod view;
pub mod work;
