//! What has words of its own already: nix/splash/steps.toml.

use std::path::Path;

use serde::Deserialize;

#[derive(Deserialize)]
pub struct Steps {
    starting: Vec<Step>,
}

#[derive(Deserialize)]
struct Step {
    units: Vec<String>,
}

impl Steps {
    pub fn read(file: &Path) -> Result<Steps, String> {
        let text = std::fs::read_to_string(file).map_err(|e| e.to_string());
        text.and_then(|text| toml::from_str(&text).map_err(|e| e.to_string()))
            .map_err(|e| format!("{}: {e}", file.display()))
    }

    /// There is a line about it, and the seconds are counted beside it.
    pub fn know(&self, unit: &str) -> bool {
        let mut units = self.starting.iter().flat_map(|step| &step.units);
        units.any(|known| known == unit)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_has_no_words_is_said_in_those_of_systemd() {
        let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../nix/splash/steps.toml");
        let steps = Steps::read(&file).unwrap();
        assert!(steps.know("NetworkManager.service"));
        assert!(!steps.know("mnt-photos.mount"));
    }
}
