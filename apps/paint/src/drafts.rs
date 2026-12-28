//! Pictures that nobody has saved yet, kept in Doma's own state, which no restart erases. An update starts Paint again, and a
//! crash, a sign-out or an empty battery loses no more than the last moment.
//!
//! A draft is the picture as it shows, a PNG, and a file beside it that says where it belongs. The steps back aren't in it.

use std::{
    fs, io,
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

use crate::{
    files::{self, Form},
    image::{Flat, Image},
};

/// About a draft. Whatever is missing has a default, because another version may have written it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct About {
    pub file: Option<PathBuf>,
    /// `None` shows all of the picture.
    pub zoom: Option<f64>,
}

/// The folder with all drafts. Each has the name of its window.
#[derive(Debug, Clone)]
pub struct Drafts {
    folder: PathBuf,
}

impl Drafts {
    pub fn new(folder: PathBuf) -> Drafts {
        Drafts { folder }
    }

    fn place(&self, window: &str, ending: &str) -> PathBuf {
        self.folder.join(format!("{window}.{ending}"))
    }

    pub fn keep(&self, window: &str, about: &About, image: &Image) -> Result<(), String> {
        let failed = |error: io::Error| error.to_string();
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&self.folder)
            .map_err(failed)?;
        let about = serde_json::to_vec(about).map_err(|error| error.to_string())?;
        files::write(&self.place(window, "json"), &about)?;
        let picture = files::encode(image.all(), Form::Png, true)?;
        files::write(&self.place(window, "png"), &picture)
    }

    pub fn remove(&self, window: &str) {
        for ending in ["png", "json"] {
            let _ = fs::remove_file(self.place(window, ending));
        }
    }

    /// All that are there, by their windows.
    pub fn read(&self) -> Vec<(String, About, Flat)> {
        let folder = fs::read_dir(&self.folder).into_iter().flatten();
        let pictures = folder.flatten().map(|entry| entry.path());
        let mut found: Vec<_> = pictures
            .filter(|path| path.extension().is_some_and(|ending| ending == "png"))
            .filter_map(|path| {
                let window = path.file_stem()?.to_str()?.to_owned();
                match files::read(&path) {
                    Ok(flat) => Some((window, about(&path), flat)),
                    Err(why) => {
                        // It stays for somebody who wants to look at it.
                        tracing::error!("The draft {} can't be read: {why}", path.display());
                        None
                    }
                }
            })
            .collect();
        found.sort_by(|one, other| one.0.cmp(&other.0));
        found
    }
}

fn about(picture: &Path) -> About {
    let about = fs::read(picture.with_extension("json")).ok();
    let about = about.and_then(|about| serde_json::from_slice(&about).ok());
    about.unwrap_or_default()
}
