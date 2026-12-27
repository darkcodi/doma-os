//! What is taken from `crates/look/assets`: colors, letters and drawings.

use std::path::{Path, PathBuf};

use crate::Result;
use crate::letters::Letters;

pub struct Assets {
    folder: PathBuf,
    colors: toml::Table,
    plain: Letters,
    bold: Letters,
}

impl Assets {
    pub fn read(folder: &Path) -> Result<Assets> {
        let mut look: toml::Table = std::fs::read_to_string(folder.join("look.toml"))?.parse()?;
        let Some(toml::Value::Table(colors)) = look.remove("color") else {
            return Err("look.toml has no colors".into());
        };
        let letters = |name: &str| -> Result<Letters> {
            let file = std::fs::read(folder.join("fonts").join(name))?;
            Letters::new(file).ok_or_else(|| format!("{name} isn't a font").into())
        };
        Ok(Assets {
            colors,
            plain: letters("tahoma.ttf")?,
            bold: letters("tahomabd.ttf")?,
            folder: folder.into(),
        })
    }

    /// A color of the look by its name, such as `#d4d0c8`.
    pub fn color(&self, name: &str) -> &str {
        let color = self.colors.get(name).and_then(toml::Value::as_str);
        color.unwrap_or_else(|| panic!("look.toml has no color {name}"))
    }

    pub fn letters(&self, bold: bool) -> &Letters {
        if bold { &self.bold } else { &self.plain }
    }

    /// The inside of an icon, such as `64/doma`.
    pub fn icon(&self, name: &str) -> Result<String> {
        let svg = std::fs::read_to_string(self.folder.join(format!("icons/{name}.svg")))?;
        let inside = svg
            .split_once("<svg")
            .and_then(|(_, rest)| rest.split_once('>'))
            .and_then(|(_, rest)| rest.rsplit_once("</svg>"));
        Ok(inside
            .ok_or_else(|| format!("{name} isn't an SVG"))?
            .0
            .into())
    }
}
