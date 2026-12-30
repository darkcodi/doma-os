//! A file from the server can keep only the outputs of its own Nix inputs
//! alive. Look up the names and selected outputs here, before import, even
//! when those libraries have yet to arrive from a signed cache.

use super::{Listed, Nix, Paths, Result, common, invalid, last_error, name, retry};
use crate::program::Job;
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};

/// Only the dependency edges and output names from `nix derivation show`.
/// Commands, environment and source locations are of no use to this check.
#[derive(Deserialize)]
pub(super) struct Recipes {
    derivations: BTreeMap<String, Recipe>,
}

#[derive(Deserialize)]
struct Recipe {
    inputs: Inputs,
    outputs: BTreeMap<String, Output>,
}

#[derive(Deserialize)]
struct Inputs {
    drvs: BTreeMap<String, Selection>,
}

#[derive(Deserialize)]
struct Selection {
    outputs: Vec<String>,
}

#[derive(Deserialize)]
struct Output {
    // Fixed-output downloads have a hash instead of a store path.
    path: Option<String>,
}

impl Recipes {
    fn verify(&self, listed: &Listed) -> Result<()> {
        for (plan, path) in listed.needs() {
            let recipe = self.derivations.get(name(plan)?).ok_or_else(invalid)?;
            if recipe.outputs.len() != 1
                || recipe
                    .outputs
                    .get("out")
                    .and_then(|out| out.path.as_deref())
                    != Some(name(path)?)
            {
                return Err(invalid());
            }
        }
        Ok(())
    }

    pub(super) fn check_references(&self, listed: &Listed, paths: &Paths) -> Result<()> {
        for (plan, path) in listed.needs() {
            let Some(info) = paths.get(path) else {
                continue;
            };
            let mut remaining = info
                .references
                .iter()
                .map(|p| name(p))
                .collect::<Result<BTreeSet<_>>>()?;
            remaining.remove(name(path)?);
            let mut pending = vec![name(plan)?];
            let mut visited = BTreeSet::new();
            while let Some(unresolved) = remaining.first() {
                let drv = pending.pop().ok_or_else(|| {
                    retry(format!(
                        "{} refers to an unexpected package, {unresolved}.",
                        path.display()
                    ))
                })?;
                if !visited.insert(drv) {
                    continue;
                }
                let recipe = self.derivations.get(drv).ok_or_else(invalid)?;
                for (input, wanted) in &recipe.inputs.drvs {
                    let dependency = self.derivations.get(input).ok_or_else(invalid)?;
                    for output in &wanted.outputs {
                        if let Some(path) =
                            &dependency.outputs.get(output).ok_or_else(invalid)?.path
                        {
                            remaining.remove(path.as_str());
                        }
                    }
                    // Nixpkgs puts headers in dev, and that output can link
                    // to the runtime library in out of the same derivation.
                    if wanted.outputs.iter().any(|part| part == "dev")
                        && let Some(runtime) = dependency
                            .outputs
                            .get("out")
                            .and_then(|out| out.path.as_deref())
                    {
                        remaining.remove(runtime);
                    }
                    pending.push(input);
                }
            }
        }
        Ok(())
    }
}

impl Nix {
    pub(super) async fn verify_recipes(&self, listed: &Listed) -> Result<Recipes> {
        let mut arguments = common(&["derivation", "show", "--offline", "--recursive"]);
        arguments.extend(listed.needs().map(|(drv, _)| drv.into()));
        let job = Job {
            what: "program-inputs",
            program: self.places.nix.join("nix"),
            arguments,
            environment: self.environment(),
            limits: self.limits(),
        };
        self.prepare_job(&job).await;
        // All 61 programs together have about 19 MiB of recipe metadata.
        let done = job
            .run_with_answer_limit(&self.places, |_| {}, 32 * 1024 * 1024)
            .await?;
        if !done.success {
            return Err(retry(last_error(&done.messages)));
        }
        let recipes: Recipes =
            tokio::task::spawn_blocking(move || serde_json::from_slice(&done.answer))
                .await
                .map_err(retry)?
                .map_err(retry)?;
        recipes.verify(listed)?;
        Ok(recipes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::path::Path;

    #[test]
    fn a_program_can_only_reference_the_outputs_selected_by_its_own_recipe() {
        let program = "22frcg7gw20ixnxq1aa8mp41swhn8vyb-doma-1.0";
        let sibling = "32frcg7gw20ixnxq1aa8mp41swhn8vyb-doma-other";
        let library = "42frcg7gw20ixnxq1aa8mp41swhn8vyb-library";
        let headers = "52frcg7gw20ixnxq1aa8mp41swhn8vyb-library-dev";
        let unrelated = "62frcg7gw20ixnxq1aa8mp41swhn8vyb-elsewhere";
        let store = |name: &str| Path::new("/nix/store").join(name);
        let listed: Listed = serde_json::from_value(json!({
            "needs": [
                {"plan":store("first.drv"),"path":store(program)},
                {"plan":store("second.drv"),"path":store(sibling)}
            ],
            "programs": {}
        }))
        .unwrap();
        let mut recipes: Recipes = serde_json::from_value(json!({
            "derivations": {
                "first.drv": {
                    "outputs":{"out":{"path":program}},
                    "inputs":{"drvs":{"middle.drv":{"outputs":["out"]}}}
                },
                "second.drv": {
                    "outputs":{"out":{"path":sibling}},
                    "inputs":{"drvs":{"lib.drv":{"outputs":["dev"]}}}
                },
                "middle.drv": {
                    "outputs":{"out":{"path":"middle"}},
                    "inputs":{"drvs":{"lib.drv":{"outputs":["out"]}}}
                },
                "lib.drv": {
                    "outputs":{"out":{"path":library}, "dev":{"path":headers}},
                    "inputs":{"drvs":{}}
                }
            }
        }))
        .unwrap();
        recipes.verify(&listed).unwrap();
        let references = |name: &str| -> Paths {
            serde_json::from_value(json!({
                (store(program).display().to_string()): {
                    "narHash":"unused", "narSize":1, "references":[store(program),store(name)]
                }
            }))
            .unwrap()
        };
        recipes
            .check_references(&listed, &references(library))
            .unwrap();
        for other in [sibling, headers, unrelated] {
            assert!(
                recipes
                    .check_references(&listed, &references(other))
                    .is_err()
            );
        }
        let mut split = references(library);
        let mut info = split.remove(&store(program)).unwrap();
        info.references = vec![store(library)];
        split.insert(store(sibling), info);
        recipes.check_references(&listed, &split).unwrap();
        let a = recipes.derivations.remove("first.drv").unwrap();
        let b = recipes.derivations.insert("second.drv".into(), a).unwrap();
        recipes.derivations.insert("first.drv".into(), b);
        assert!(recipes.verify(&listed).is_err());
    }

    /// The input is the output of `nix path-info --json --json-format 1`
    /// for an existing build whose derivations are still in the store.
    #[tokio::test]
    #[ignore = "needs Nix and DOMA_TEST_FOLDER_PROGRAMS with local package metadata"]
    async fn real_programs_reference_only_their_pinned_inputs() {
        let file = std::env::var_os("DOMA_TEST_FOLDER_PROGRAMS").unwrap();
        let bytes = std::fs::read(file).unwrap();
        let paths: Paths = serde_json::from_slice(&bytes).unwrap();
        let known: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert!(!paths.is_empty());
        let needs: Vec<_> = paths
            .keys()
            .map(|path| json!({"plan":known[path.to_str().unwrap()]["deriver"],"path":path}))
            .collect();
        let listed: Listed = serde_json::from_value(json!({"needs":needs, "programs":{}})).unwrap();
        let nix = Nix::new(crate::places::Places {
            units: crate::places::Units::None,
            ..Default::default()
        });
        let recipes = nix.verify_recipes(&listed).await.unwrap();
        recipes.check_references(&listed, &paths).unwrap();
    }
}
