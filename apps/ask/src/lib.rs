//! Asks the owner what an app may do. Only the permission service asks here, and only it gets the answer. See
//! `docs/APP_ISOLATION.md`.
//!
//! | File | What it does |
//! | --- | --- |
//! | `words.rs` | Makes names, addresses and commands of strangers safe to read |
//! | `sheet.rs` | What stands in a question, and which answer each button gives |
//! | `queue.rs` | Who waits, and what is ticked |
//! | `guard.rs` | Keys and clicks that were meant for something else do nothing |
//! | `view.rs` | The windows |
//! | `bus.rs` | `os.doma.Ask1` |
//! | `app.rs` | Puts it together |
//! | `vm.rs` | `doma-ask open-in-vm FILE`, a program of its own |

pub mod app;
pub mod bus;
pub mod guard;
pub mod queue;
pub mod sheet;
pub mod view;
pub mod vm;
pub mod words;
