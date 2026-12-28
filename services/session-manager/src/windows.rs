//! Shortcuts that do something to a window, such as closing it.
//!
//! These lines are the compositor's ordinary ones, the same that the taskbar uses. They aren't part of the handover.

use crate::handover::{ToCompositor, VERSION};
use serde::{Deserialize, Serialize};
use std::io;
use std::path::Path;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;

/// Lines to the compositor.
#[derive(Debug, Serialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum Line<'a> {
    /// `activate`, `close`, `minimize`, `maximize`, `restore` or `other-display`.
    Window {
        id: u64,
        #[serde(rename = "do")]
        action: &'a str,
    },
}

/// The one line from the compositor that matters here. All others are ignored.
#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
enum Answer {
    /// The oldest one first.
    Windows { list: Vec<Window> },
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "kebab-case")]
struct Window {
    id: u64,
    #[serde(default)]
    active: bool,
    #[serde(default)]
    minimized: bool,
    #[serde(default)]
    maximized: bool,
    /// The window that this one is a dialog of.
    #[serde(default)]
    parent: Option<u64>,
}

/// Finds the active window and does something to it, over a connection of its own.
///
/// Following the windows all the time would be simpler, but then every changed title would wake the session manager up.
pub async fn act(desktop: &Path, build: String, action: &str) -> io::Result<()> {
    let mut stream = BufReader::new(UnixStream::connect(desktop).await?);
    let mut questions = line(&ToCompositor::Hello {
        version: VERSION,
        app: "shortcut".into(),
        build,
    })?;
    questions += &line(&ToCompositor::Watch {
        what: vec!["windows".into()],
    })?;
    stream.write_all(questions.as_bytes()).await?;
    let mut text = String::new();
    let list = loop {
        text.clear();
        if stream.read_line(&mut text).await? == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        if let Ok(Answer::Windows { list }) = serde_json::from_str(&text) {
            break list;
        }
    };
    let Some(window) = which(&list, action) else {
        return Ok(());
    };
    let action = match action {
        "maximize" if window.maximized => "restore",
        _ => action,
    };
    let id = window.id;
    let order = line(&Line::Window { id, action })?;
    stream.write_all(order.as_bytes()).await?;
    stream.shutdown().await
}

fn line(line: &impl Serialize) -> io::Result<String> {
    Ok(serde_json::to_string(line)? + "\n")
}

/// The active window. To `activate`, it is the one after that.
fn which<'a>(list: &'a [Window], action: &str) -> Option<&'a Window> {
    let active = list.iter().position(|window| window.active);
    if action != "activate" {
        return active.map(|at| &list[at]);
    }
    let (before, after) = list.split_at(active.map_or(0, |at| at + 1));
    after
        .iter()
        .chain(before)
        .find(|window| !window.active && !window.minimized && window.parent.is_none())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_right_window_is_found() {
        let window = |id: u64| Window {
            id,
            active: false,
            minimized: false,
            maximized: false,
            parent: None,
        };
        let mut list = vec![window(1), window(2), window(4)];
        let which = |list: &[Window], action: &str| which(list, action).map(|window| window.id);
        assert_eq!(which(&list, "close"), None);
        assert_eq!(which(&list, "activate"), Some(1));
        list[1].active = true;
        assert_eq!(which(&list, "close"), Some(2));
        assert_eq!(which(&list, "activate"), Some(4));
        list[2].minimized = true;
        assert_eq!(which(&list, "activate"), Some(1));
        list[0].parent = Some(2);
        assert_eq!(which(&list, "activate"), None);
        assert_eq!(which(&[], "activate"), None);
    }

    #[test]
    fn lines_look_as_the_compositor_reads_them() {
        let close = Line::Window {
            id: 7,
            action: "close",
        };
        assert_eq!(
            serde_json::to_string(&close).unwrap(),
            r#"{"type":"window","id":7,"do":"close"}"#
        );
    }
}
