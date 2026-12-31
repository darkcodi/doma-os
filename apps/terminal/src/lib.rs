//! Terminal: a shell in a window, with tabs.
//!
//! The emulation is [`alacritty_terminal`]. It turns what programs write into cells, and knows what thousands of programs
//! expect. Around it:
//!
//! | File | What it does |
//! | --- | --- |
//! | `shell` | Starts a program in a terminal of its own, and asks the kernel what runs in there |
//! | `feed`, `guard` | The thread of each tab that reads and writes, and what it holds back |
//! | `keys`, `mouse` | What a program gets for them |
//! | `screen`, `colors` | From the cells of the emulation to those that are drawn |
//! | `who` | Whether that is root, or on another computer |
//! | `links`, `find` | Addresses and files under the pointer, and searching |
//! | `session` | One tab: all of the above, and where the person is in it |
//! | `pane` | The control: typing, pointing, selecting, scrolling |
//! | `picture` | A private copy of a pasted PNG in the runtime folder |
//! | `hidden` | Leaves out of a paste what nobody can see in it |
//! | `commands`, `risk` | Reads a paste as a shell does, and finds out whether it runs something from the internet |
//! | `address`, `script` | Where that comes from, and the script as a text to read |
//! | `app`, `view` | The window |
//!
//! Every window is a program of its own. Whatever goes wrong in one leaves the others alone.

mod address;
mod app;
mod colors;
mod commands;
mod feed;
mod find;
mod guard;
mod hidden;
mod keys;
mod links;
mod mouse;
mod open;
mod pane;
mod picture;
mod reader;
#[cfg(test)]
mod recordings;
mod risk;
mod screen;
mod script;
mod session;
mod settings;
mod shell;
mod view;
mod who;
mod words;

use std::path::PathBuf;

pub use app::{APP, Terminal};
pub use open::{Ask, Wish, desktop};
pub use risk::{Source, Tool};
pub use shell::Order;
pub use who::Facts;

/// What the arguments of the program say:
///
/// ```text
/// doma-terminal                              the person's shell, at home
/// doma-terminal FOLDER                       the same in this folder
/// doma-terminal --folder FOLDER -e COMMAND   this program with its arguments, in this folder
/// ```
pub fn order(arguments: impl IntoIterator<Item = String>) -> Result<Order, String> {
    let mut order = Order::default();
    let mut arguments = arguments.into_iter();
    while let Some(argument) = arguments.next() {
        if argument == "-e" {
            order.command = arguments.collect();
            break;
        }
        let folder = match argument.strip_prefix("--folder") {
            Some("") => arguments
                .next()
                .ok_or("--folder needs a folder behind it.")?,
            Some(rest) => rest
                .strip_prefix('=')
                .ok_or(format!("Nobody knows {argument}."))?
                .to_string(),
            None if argument.starts_with('-') => return Err(format!("Nobody knows {argument}.")),
            None => argument,
        };
        // Explorer says it as an address if the name has unusual letters.
        let folder = match links::checked(&folder) {
            Some(links::Target::File(path)) => path,
            _ => PathBuf::from(folder),
        };
        order.folder = Some(std::path::absolute(&folder).unwrap_or(folder));
    }
    Ok(order)
}

impl Order {
    /// Whoever starts it in a folder wants to work there, as Explorer does. The session starts all others at home.
    pub fn or_in(mut self, folder: std::io::Result<PathBuf>) -> Order {
        let own = folder.ok().filter(|folder| folder.parent().is_some());
        self.folder = self.folder.or(own);
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(arguments: &[&str]) -> Result<Order, String> {
        order(arguments.iter().map(|argument| argument.to_string()))
    }

    #[test]
    fn arguments_say_what_to_run_and_where() {
        assert_eq!(read(&[]).unwrap(), Order::default());
        let folder = Some(PathBuf::from("/home/ana/My files"));
        assert_eq!(read(&["/home/ana/My files"]).unwrap().folder, folder);
        assert_eq!(
            read(&["file:///home/ana/My%20files"]).unwrap().folder,
            folder
        );
        let both = read(&["--folder=/home/ana/My files", "-e", "vim", "-e", "--folder"]).unwrap();
        assert_eq!(both.folder, folder);
        assert_eq!(both.command, ["vim", "-e", "--folder"]);
        assert!(read(&["--fullscreen"]).is_err());
        assert!(read(&["--folder"]).is_err());
    }
}
