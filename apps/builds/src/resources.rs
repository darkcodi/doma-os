//! Resource limits affect this host. Permissions name the authenticated client
//! and workspace, even when two checkouts have the same display name.

use crate::{Action, Message, Monitor};
use doma_build_server::{Limits, Permissions};
use doma_toolkit::*;

#[derive(Default)]
pub(super) struct Resources {
    changed: Option<Limits>,
    project: Option<String>,
}

impl Monitor {
    pub(super) fn resource_event(&mut self, id: &str, what: What, cx: &mut Cx<Message>) {
        if self.busy.is_some() {
            return;
        }
        let options = &mut self.options;
        let edits = &mut options.resources;
        match (id, what) {
            ("limits.project", What::Change(Value::Choice(index))) => {
                edits.project = options.sandboxes.get(index).map(|p| p.key.clone());
            }
            ("limits.defaults", What::Activate) => edits.changed = Some(Limits::default()),
            ("limits.reset", What::Activate) => edits.changed = None,
            ("limits.apply", What::Activate) => {
                if let Some(limits) = edits.changed {
                    let mut host = options.host.clone();
                    host.limits = limits;
                    self.act(Action::Apply(host), cx);
                }
            }
            (_, What::Change(Value::Number(n))) => {
                let mut limits = edits.changed.unwrap_or(options.host.limits);
                match id {
                    "limits.parallel" => limits.parallel = n as usize,
                    "limits.cpu" => limits.cpu_percent = n as u8,
                    "limits.memory" => limits.memory_percent = n as u8,
                    "limits.history" => limits.history = n as usize,
                    "limits.cache" => limits.cache_gib = n as u32,
                    _ => return,
                }
                edits.changed = (limits != options.host.limits).then_some(limits);
            }
            (_, What::Change(Value::Bool(allow))) => {
                let Some(key) = edits
                    .project
                    .as_ref()
                    .filter(|key| options.sandboxes.iter().any(|p| p.key == **key))
                else {
                    return;
                };
                let mut host = options.host.clone();
                let access = host.projects.entry(key.clone()).or_default();
                match id {
                    "limits.network" => access.network = allow,
                    "limits.kvm" => access.kvm = allow,
                    "limits.fuse" => access.fuse = allow,
                    _ => return,
                }
                if *access == Permissions::default() {
                    host.projects.remove(key);
                }
                self.act(Action::Apply(host), cx);
            }
            _ => {}
        }
    }
}

impl Resources {
    /// Keep only the fields being edited while the window is open. The
    /// profile can change another limit before the owner clicks Apply.
    pub(super) fn refresh(&mut self, before: Limits, after: Limits) {
        let Some(mut pending) = self.changed else {
            return;
        };
        if pending.parallel == before.parallel {
            pending.parallel = after.parallel;
        }
        if pending.cpu_percent == before.cpu_percent {
            pending.cpu_percent = after.cpu_percent;
        }
        if pending.memory_percent == before.memory_percent {
            pending.memory_percent = after.memory_percent;
        }
        if pending.history == before.history {
            pending.history = after.history;
        }
        if pending.cache_gib == before.cache_gib {
            pending.cache_gib = after.cache_gib;
        }
        self.changed = (pending != after).then_some(pending);
    }

    pub(super) fn saved(&mut self, saved: Limits) {
        if self.changed == Some(saved) {
            self.changed = None;
        }
    }

    pub(super) fn limits(&self, app: &Monitor, cx: &ViewCx) -> View {
        let gap = cx.look().size.builds.gap;
        let stored = app.options.host.limits;
        let limits = self.changed.unwrap_or(stored);
        let number = |id: &str, title: &str, n: usize, min: usize, max: usize| {
            line(
                title,
                number_field(id, n as f64, min as f64..=max as f64).name(title),
            )
        };
        let run = group(
            "limits.jobs",
            "Builds on this computer",
            [form([
                number(
                    "limits.parallel",
                    "Simultaneous builds (0 for automatic)",
                    limits.parallel,
                    0,
                    1024,
                ),
                number(
                    "limits.cpu",
                    "Maximum CPU use (%)",
                    limits.cpu_percent.into(),
                    1,
                    100,
                ),
                number(
                    "limits.memory",
                    "Maximum memory use (%)",
                    limits.memory_percent.into(),
                    1,
                    100,
                ),
            ])
            .label_width(Track::Fit)],
        );
        let disk = group(
            "limits.disk",
            "Storage on this computer",
            [form([
                number(
                    "limits.cache",
                    "Compiler cache in GiB (0 for off)",
                    limits.cache_gib as usize,
                    0,
                    65536,
                ),
                number(
                    "limits.history",
                    "Build reports to keep",
                    limits.history,
                    1,
                    100000,
                ),
            ])
            .label_width(Track::Fit)],
        );
        let actions = buttons([
            button("limits.defaults", "Use defaults").disabled(limits == Limits::default()),
            button("limits.reset", "Undo changes").disabled(limits == stored),
            button("limits.apply", "Apply").disabled(limits == stored),
        ]);
        scroll("limits.scroll", column([
            run, disk,
            paragraph("Applying new build or cache limits restarts the build server. Running jobs may stop."),
            actions,
        ]).gap(gap)).bar_when_needed()
    }

    pub(super) fn permissions(&self, app: &Monitor, cx: &ViewCx) -> View {
        let gap = cx.look().size.builds.gap;
        let settings = &app.options;
        let projects = &settings.sandboxes;
        if projects.is_empty() && settings.listed {
            return empty(
                "limits.empty",
                "No projects yet",
                "Build a project on this server to change what its builds and tests can use.",
            );
        }
        let names = projects.iter().map(|p| {
            let source = p
                .root
                .as_ref()
                .map(|path| path.display().to_string())
                .or_else(|| Some(p.client.clone()).filter(|name| !name.is_empty()))
                .or_else(|| {
                    app.records
                        .iter()
                        .find(|r| r.project_key == p.key)
                        .map(|r| r.client.clone())
                })
                .unwrap_or_else(|| "Remote computer".into());
            format!("{} · {} · {}", p.name, &p.key[..8], source)
        });
        let selected = projects
            .iter()
            .position(|p| self.project.as_ref() == Some(&p.key));
        let access = selected
            .and_then(|i| settings.host.projects.get(&projects[i].key))
            .copied()
            .unwrap_or_default();
        let choose = drop_down("limits.project", selected, names)
            .name("Project")
            .unchosen("Choose a project")
            .disabled(!settings.listed);
        let allowed = group(
            "limits.choices",
            "Allow builds and tests to use",
            [
                check_box("limits.network", "Network", access.network),
                check_box("limits.kvm", "Hardware virtualization (KVM)", access.kvm),
                check_box("limits.fuse", "User file systems (FUSE)", access.fuse),
            ],
        )
        .gap(gap)
        .disabled(selected.is_none());
        scroll("limits.permissions", column([
            paragraph("Choose a project on this build server. Each computer’s copy has its own permissions."),
            choose, allowed,
            paragraph("All three are off by default. Changes apply to the next build, including builds in other worktrees of this project."),
        ]).gap(gap)).bar_when_needed()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pending_parallel_limit_preserves_the_other_windows_processor_limit() {
        let old = Limits::default();
        let next = Limits {
            cpu_percent: 70,
            ..old
        };
        let mut edits = Resources {
            changed: Some(Limits { parallel: 4, ..old }),
            ..Default::default()
        };
        edits.refresh(old, next);
        let merged = Limits {
            parallel: 4,
            ..next
        };
        assert_eq!(edits.changed, Some(merged));
        edits.refresh(next, merged);
        assert!(edits.changed.is_none());
    }
}
