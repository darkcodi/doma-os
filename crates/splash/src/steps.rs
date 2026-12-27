//! What goes on while the computer starts and while it goes down: nix/splash/steps.toml.

use std::path::Path;

use crate::Result;

pub struct Step {
    /// The unit of systemd that it begins after.
    pub after: String,
    pub words: String,
}

pub struct Steps {
    pub starting: Vec<Step>,
    pub going_down: Vec<Step>,
}

impl Steps {
    pub fn read(file: &Path) -> Result<Steps> {
        let file: toml::Table = std::fs::read_to_string(file)?.parse()?;
        let list = |name: &str| -> Result<Vec<Step>> {
            let steps = file.get(name).and_then(toml::Value::as_array);
            let text = |step: &toml::Value, key: &str| -> Result<String> {
                let text = step.get(key).and_then(toml::Value::as_str);
                text.map(String::from)
                    .ok_or_else(|| format!("a step without `{key}`").into())
            };
            let steps = steps.ok_or_else(|| format!("there is no `{name}`"))?.iter();
            steps
                .map(|step| {
                    Ok(Step {
                        after: text(step, "after")?,
                        words: text(step, "words")?,
                    })
                })
                .collect()
        };
        Ok(Steps {
            starting: list("starting")?,
            going_down: list("going-down")?,
        })
    }
}

/// `begins["NAME"]` is the number of the step that begins after a unit. Numbers begin with 1.
pub fn for_script(steps: &[Step]) -> String {
    let numbers = (1..).zip(steps).map(|(number, step)| {
        let after = &step.after;
        format!("\n  begins[\"{after}\"] = {number};")
    });
    let count = steps.len();
    format!("STEPS = {count};{}", numbers.collect::<String>())
}
