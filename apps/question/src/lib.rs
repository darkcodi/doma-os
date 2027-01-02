//! `doma-question KIND`: one window that asks the owner something. The question comes as JSON on the standard input, which has to end, and
//! the answer goes to the standard output as one line of JSON. If nothing is printed, nobody has answered, and that means no.
//!
//! | Kind | Who starts it | What it asks |
//! | --- | --- | --- |
//! | `root` | The guard, as the user `doma-question` | Whether a program may be root |
//! | `key` | The same | Whether a program may use a key |
//! | `file` | The same | How far a program may open something that is protected |
//! | `opens` | The session manager | Whether an app may open kinds of links and files that it doesn't open now |
//! | `project` | A program of the owner | What a project may start by itself |
//! | `push` | A program of the owner | Whether a key goes to GitHub |
//!
//! | File | What it does |
//! | --- | --- |
//! | `sheet.rs` | What stands in a window, and [`Kind`](sheet::Kind), which each kind implements |
//! | `kinds/` | One file for each kind |
//! | `view.rs` | Draws a sheet |
//! | `app.rs` | The window, and the wait before the first click |
//! | `turn.rs` | One window after the other |
//!
//! **A new kind** is a file in `kinds/` and a line in [`kinds::read`].
//!
//! The guard closes a window by ending this program. For the others, whoever started it does.

pub mod app;
pub mod kinds;
pub mod sheet;
pub mod turn;
pub mod view;
