//! The toolkit of Doma: windows, controls, layout, text and the look, shared by every app, the taskbar, Search, the greeter
//! and the lock screen.
//!
//! # An app in five minutes
//!
//! An app is a struct with its state. It answers questions about that state, and changes it when something happens. There
//! are no callbacks and no handles to controls.
//!
//! ```
//! use doma_toolkit::*;
//!
//! const APP: AppInfo = AppInfo { id: "notes", name: "Notes" };
//!
//! struct Notes { lines: Vec<String>, chosen: Selection, saving: bool }
//! enum Msg { Saved }
//!
//! impl Notes {
//!     // `start.saved` is what `save` returned the last time.
//!     fn new(start: Start, _: &mut Cx<Msg>) -> Notes {
//!         Notes { lines: start.saved_as(), chosen: Selection::none(), saving: false }
//!     }
//! }
//!
//! impl App for Notes {
//!     type Msg = Msg;
//!
//!     // 1. Which windows are open? The toolkit opens and closes them until that is true.
//!     fn windows(&self) -> Vec<WindowSpec> {
//!         vec![WindowSpec::new("main", "Notes", 320.0, 240.0).min_size(260.0, 140.0)]
//!     }
//!
//!     // 2. What does a window show? Asked again after every change. Only what looks different is drawn.
//!     fn view(&self, _window: &str, cx: &ViewCx) -> View {
//!         column([
//!             menu_bar([
//!                 Menu::new("notes.menu.file", "File", [
//!                     MenuItem::new("notes.save", "Save").keys("Alt+S").disabled(self.saving),
//!                 ]),
//!                 Menu::help("notes"),
//!             ]),
//!             List::new("notes.list", self.lines.len())
//!                 .name("Notes")
//!                 .selection(&self.chosen)
//!                 .show(cx, |at| row([text(self.lines[at].as_str())]).id(format!("notes.line.{at}")))
//!                 .surface(Part::Sunk),
//!             row([
//!                 label("notes.count", format!("{} notes", self.lines.len())),
//!                 spacer(),
//!                 button("notes.add", "Add"),
//!                 button("notes.save-now", "Save").on_return().disabled(self.saving),
//!             ])
//!             .gap(6.0)
//!             .padding(12.0),
//!         ])
//!     }
//!
//!     // 3. Something happened. Everything a person or a test does arrives here, with the ID of the control.
//!     fn event(&mut self, event: Event, cx: &mut Cx<Msg>) {
//!         match (event.id.as_str(), event.what) {
//!             ("notes.add", What::Activate) => self.lines.push("New note".into()),
//!             ("notes.list", What::Select(chosen)) => self.chosen = chosen,
//!             ("notes.save" | "notes.save-now", What::Activate) => {
//!                 self.saving = true;
//!                 let lines = self.lines.clone();
//!                 // On a thread of its own. The window goes on.
//!                 cx.work(move || {
//!                     let _ = lines.join("\n"); // Write it somewhere.
//!                     Msg::Saved
//!                 });
//!             }
//!             ("", What::Close) => cx.quit(),
//!             _ => {}
//!         }
//!     }
//!
//!     // 4. Slow work has something to say.
//!     fn message(&mut self, message: Msg, _: &mut Cx<Msg>) {
//!         match message {
//!             Msg::Saved => self.saving = false,
//!         }
//!     }
//!
//!     // 5. What should still be there after a restart? Sizes, scroll places and the keyboard are kept anyway.
//!     fn save(&self) -> serde_json::Value {
//!         serde_json::json!(self.lines)
//!     }
//! }
//!
//! // fn main() -> std::process::ExitCode { run(APP, Notes::new) }
//!
//! let mut app = Harness::new(APP, Notes::new);
//! app.click("notes.add");
//! assert_eq!(app.node("notes.count").name, "1 notes");
//! app.press("Alt+S");
//! app.wait();
//! assert!(!app.node("notes.save-now").disabled);
//! app.restart();
//! assert_eq!(app.node("notes.count").name, "1 notes");
//! ```
//!
//! `examples/office.rs` makes the windows of the design, and `examples/gallery.rs` shows every control.
//!
//! # Where to find what
//!
//! | You want | Look at |
//! | --- | --- |
//! | Boxes | [`row`], [`column()`], [`stack`], [`grid`], [`scroll`], [`scroll_across`], [`spacer`], [`separator`], and the sizes in [`View`] |
//! | Words and pictures | [`label`], [`text()`], [`paragraph`], [`note`], [`rich`], [`icon`], [`glyph`], [`image()`], [`key_caps`] |
//! | Bars of a window | [`menu_bar`], [`menu_bar_with_logo`], [`tool_bar`] with [`tool`], [`address_bar`], [`status_bar`] |
//! | Things to use | [`button`], [`icon_button`], [`link`], [`check_box`], [`drop_down`], [`text_field`]. Any box with [`View::clickable`], [`View::draggable`] or [`View::with_menu`] |
//! | Items | [`List`] with [`Columns`], [`Icons`], [`tree_rows`], [`fold_box`], and [`named`] for the icon and name of one |
//! | Beside items | [`side_pane`], [`folder_pane`], [`splitter`] |
//! | Forms | [`group`], [`form`], [`facts`], [`tabs`] |
//! | Whole dialogs | [`sheet`], [`alert`], [`dialog`], [`wizard`], and [`framed`] where the compositor draws no frame |
//! | Balloons | [`balloon`], [`balloon_with`] |
//! | Windows, dialogs, popups, parts of the desktop | [`WindowSpec`] |
//! | Work, D-Bus, time, the clipboard, the keyboard | [`Cx`] |
//! | What can happen | [`What`] |
//! | Colors, sizes and text styles | `cx.look()` in a view: [`Look`], [`Part`], [`Type`], [`Paint`]. Never write a number of the design yourself |
//! | Tests | [`Harness`] |
//! | A control of your own | [`Control`]. `src/controls/button.rs` is the shortest example |
//!
//! Fields are in `src/text_input/`, lists, icon views and trees in `src/collections/`, and everything for forms in
//! `src/forms/`.
//!
//! # What an app has to do itself
//!
//! - **Give everything that can be used an ID,** `<app>.<what>`, that stays the same: tests, agents and saved state find
//!   controls by it. A row is named after what it shows and not after its place.
//! - **Never wait.** Nothing in [`App`] may touch a disk, the network or a service. [`Cx::work`] is for work that blocks a
//!   thread, [`Cx::spawn`] and [`Cx::listen`] are for everything asynchronous.
//! - **Make long lists with [`List`],** which only asks for the rows that show.
//!
//! # How it works
//!
//! ```text
//! Wayland, D-Bus, a thread, an alarm
//!        |
//!        v
//!  App::event, App::message ──> state ──> App::view ──> elements ──> layout ──> drawings ──> picture
//!                                              only if something is different      only the damaged part
//! ```
//!
//! One thread sleeps until something happens. A view is plain data, so the new one is compared with the old one, and
//! nothing goes on if they are equal. Layout ([Taffy](https://docs.rs/taffy)) and text
//! ([Parley](https://docs.rs/parley)) work in whole physical pixels. What each control draws is a list too: where it is
//! different from the last one, the picture is damaged, and only that is painted again. Letters are drawn by
//! [Vello](https://docs.rs/vello_cpu) once and copied from then on.
//!
//! The interface (`src/host/`) knows nothing of Wayland. `src/shell/` shows it on Wayland, and [`Harness`] shows it in
//! memory. So a test goes through the same layout, the same hit test and the same drawing as the real app. The tests in
//! `crates/toolkit-tests` then try the shell in Doma's own compositor.
//!
//! What it may cost is in `docs/PERFORMANCE.md`. `tests/budgets.rs` counts it, and `examples/measure.rs` times it.
//!
//! On another desktop, for development, set `DOMA_FOREIGN=1`. Everything that needs Doma's compositor is left out then.

mod app;
mod art;
mod cells;
mod collections;
mod control;
mod controls;
pub mod dial;
mod draw;
mod event;
mod fallback;
mod fitting;
mod forms;
mod geometry;
mod glyphs;
mod harness;
mod host;
mod layout;
mod local;
mod look;
mod memory;
mod paint;
mod preferences;
mod review;
mod runner;
#[cfg(feature = "shell")]
mod shell;
mod strikes;
mod style;
mod text;
mod text_input;
mod trail;
mod view;
pub mod zones;

pub use accesskit::Role as Kit;
pub use app::*;
pub use art::resize;
pub use cells::{Cell, CellForm, CellRow, CellSize, Cells, text_of};
pub use collections::*;
pub use control::*;
pub use controls::*;
pub use doma_desktop::{Clicks, WindowAction};
pub use draw::{DrawCx, Drawn, Mood, Op, surface};
pub use event::*;
pub use forms::*;
pub use geometry::*;
pub use harness::{Harness, write_png};
pub use host::Counts;
pub use layout::ScrollPos;
pub use local::{local_time, local_zone};
pub use look::*;
pub use memory::Keep;
pub use paint::{Canvas, Painter};
pub use review::{Finding, Flaw, Sight};
#[cfg(feature = "shell")]
pub use shell::{
    leaves_no_copy, only_in_the_session, only_on_the_real_desktop, run, run_once, run_once_with,
};
pub use style::*;
pub use text::*;
pub use text_input::*;
pub use trail::Trail;
pub use view::*;
