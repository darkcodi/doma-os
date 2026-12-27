//! What the person has chosen for all windows. It is a file of its own beside what other apps keep, because every window is
//! a program of its own: they read it when they come to the front.

use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

use alacritty_terminal::{
    term::{Config, Osc52},
    vte::ansi::CursorStyle,
};
use serde::{Deserialize, Serialize};

use crate::colors::Ground;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Shape {
    #[default]
    Block,
    Bar,
    Line,
}

impl Shape {
    pub const ALL: [(Shape, &str); 3] = [
        (Shape::Block, "Block"),
        (Shape::Bar, "Bar"),
        (Shape::Line, "Underline"),
    ];
}

/// Each one makes cells at least a pixel wider than the one before, at every scale.
pub const SIZES: [u8; 11] = [10, 12, 13, 15, 17, 18, 20, 22, 25, 30, 40];
const USUAL_SIZE: u8 = 13;
/// How many lines can be read again after they have scrolled away. The last one takes about 100 MB for each tab.
pub const KEPT: [u32; 4] = [1_000, 5_000, 20_000, 50_000];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct Settings {
    pub ground: Ground,
    /// The size of the letters, in logical pixels.
    pub size: u8,
    pub cursor: Shape,
    pub blinks: bool,
    pub kept: u32,
}

impl Default for Settings {
    fn default() -> Settings {
        Settings {
            ground: Ground::default(),
            size: USUAL_SIZE,
            cursor: Shape::default(),
            blinks: false,
            kept: KEPT[1],
        }
    }
}

impl Settings {
    /// Never fails: without a file, or with one that nobody can read, everything is as usual.
    pub fn read(file: &Path) -> Settings {
        let text = fs::read(file).unwrap_or_default();
        let read: Settings = serde_json::from_slice(&text).unwrap_or_default();
        Settings {
            size: nearest(&SIZES, read.size),
            kept: nearest(&KEPT, read.kept),
            ..read
        }
    }

    pub fn write(&self, file: &Path) -> io::Result<()> {
        let folder = file.parent().unwrap_or(Path::new("."));
        fs::create_dir_all(folder)?;
        let part = file.with_extension(format!("{}.part", std::process::id()));
        let mut new = fs::File::create(&part)?;
        new.write_all(&serde_json::to_vec_pretty(self)?)?;
        new.sync_all()?;
        fs::rename(part, file)
    }

    /// Larger letters by this many steps, or smaller ones.
    pub fn zoomed(self, by: i32) -> Settings {
        let at = SIZES
            .iter()
            .position(|size| *size == self.size)
            .unwrap_or(2) as i32;
        let at = (at + by).clamp(0, SIZES.len() as i32 - 1);
        Settings {
            size: SIZES[at as usize],
            ..self
        }
    }

    pub fn usual_size(self) -> Settings {
        Settings {
            size: USUAL_SIZE,
            ..self
        }
    }

    pub fn for_emulation(&self) -> Config {
        Config {
            scrolling_history: self.kept as usize,
            default_cursor_style: CursorStyle {
                shape: self.cursor.into(),
                blinking: self.blinks,
            },
            // Programs may put something on the clipboard, and never hear what is on it.
            osc52: Osc52::OnlyCopy,
            kitty_keyboard: true,
            ..Config::default()
        }
    }
}

fn nearest<T: Copy + Ord + Into<i64>>(choices: &[T], own: T) -> T {
    let far = |choice: &&T| ((**choice).into() - own.into()).abs();
    choices.iter().min_by_key(far).copied().unwrap_or(own)
}

/// `~/.local/state/doma/apps/terminal-settings.json`, or below `DOMA_STATE`.
pub fn file() -> Option<PathBuf> {
    let folder = match std::env::var_os("DOMA_STATE").filter(|folder| !folder.is_empty()) {
        Some(folder) => PathBuf::from(folder),
        None => std::env::home_dir()?.join(".local/state/doma"),
    };
    Some(folder.join("apps/terminal-settings.json"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_come_back_and_nonsense_is_as_usual() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("apps/terminal-settings.json");
        assert_eq!(Settings::read(&file), Settings::default());
        let own = Settings {
            ground: Ground::Black,
            blinks: true,
            kept: 20_000,
            ..Settings::default().zoomed(2)
        };
        own.write(&file).unwrap();
        assert_eq!(Settings::read(&file), own);
        fs::write(
            &file,
            r#"{"size": 14, "kept": 4000000, "from-the-future": 1}"#,
        )
        .unwrap();
        let read = Settings::read(&file);
        assert_eq!((read.size, read.kept), (13, 50_000));
        fs::write(&file, "{").unwrap();
        assert_eq!(Settings::read(&file), Settings::default());
    }

    #[test]
    fn letters_have_a_smallest_and_a_largest_size() {
        let usual = Settings::default();
        assert_eq!(usual.zoomed(1).size, 15);
        assert_eq!(usual.zoomed(-100).size, 10);
        assert_eq!(usual.zoomed(100).size, 40);
        assert_eq!(usual.zoomed(3).usual_size(), usual);
    }

    #[test]
    fn every_size_has_cells_of_another_width() {
        for scale in [1.0, 1.25, 1.5, 1.75, 2.0] {
            let look = doma_toolkit::Look::built_in();
            let wide = SIZES.map(|size| doma_toolkit::CellSize::new(size.into(), look, scale).wide);
            assert!(wide.is_sorted_by(|a, b| a < b), "{wide:?} at {scale}");
        }
    }
}
