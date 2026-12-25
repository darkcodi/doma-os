//! Fills the home folder of a screen that `tests/run-screen.sh` starts, just as `doma screen create` does.

use crate::screen::Screen;
use doma_screens::{Confirm, Fixture};
use serde_json::json;
use std::fs;
use std::io::ErrorKind;
use std::path::Path;

/// Makes `HOME` from the fixture in this folder. Returns one line of JSON: the environment and the display that the fixture
/// is made for.
pub fn fill(screen: &Screen, fixture: &Path) -> Result<String, String> {
    let fixture = Fixture::load(fixture).map_err(|e| e.to_string())?;
    let around = screen.home.parent().unwrap_or(&screen.home);
    match fs::create_dir(&screen.home) {
        Ok(()) => {}
        Err(e) if e.kind() == ErrorKind::AlreadyExists => {
            return Err(format!(
                "{} is there already. A fixture needs a new home folder.",
                screen.home.display()
            ));
        }
        Err(e) => return Err(format!("{} can't be made: {e}.", screen.home.display())),
    }
    fixture
        .install(&screen.home, around)
        .map_err(|e| e.to_string())?;
    let settings = &fixture.settings;
    let confirm = match settings.confirm {
        Confirm::Yes => "yes",
        Confirm::No => "no",
        Confirm::Ask => "ask",
    };
    // The environment doesn't reach every program of a session. This file does, and one from the fixture itself counts more.
    let wishes = screen.state.join("fake.toml");
    if settings.confirm != Confirm::Yes && !wishes.exists() {
        fs::write(&wishes, format!("confirm = \"{confirm}\"\n"))
            .map_err(|e| format!("{} can't be written: {e}.", wishes.display()))?;
    }
    let display = fixture.display()?;
    let line = json!({
        "display": format!(
            "{}x{}@{}*{}",
            display.width,
            display.height,
            f64::from(display.refresh) / 1000.0,
            display.scale
        ),
        "environment": {
            "LANG": settings.language,
            "LC_ALL": settings.language,
            "TZ": "UTC",
            "DOMA_CLOCK": settings.clock,
            "DOMA_SEED": settings.seed.to_string(),
            "DOMA_CONFIRM": confirm,
        },
    });
    Ok(line.to_string())
}
