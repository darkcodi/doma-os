//! Choices belong to a project key and a resolved package ID. Neither a
//! filter nor a refresh of the catalog may redirect an edit to another row.

mod view;

use crate::{Action, Message, Monitor, News, SETTINGS, Settings};
use doma_build_server::{
    Backend, Linker, Projects, ToolChoice, ToolPackage, ToolProject, ToolSettings,
};
use doma_toolkit::*;
use std::collections::BTreeSet;
use std::path::Path;

const BACKENDS: [Backend; 3] = [
    Backend::Llvm,
    Backend::Cranelift,
    Backend::CraneliftWorkspace,
];
const LINKERS: [Linker; 3] = [Linker::Mold, Linker::Wild, Linker::Project];

#[derive(Clone, Default, Eq, PartialEq, Ord, PartialOrd)]
enum Node {
    #[default]
    All,
    Project(String),
    Dependencies(String),
    Package(String, String),
}

impl Node {
    fn key(&self) -> Option<&str> {
        match self {
            Self::All => None,
            Self::Project(key) | Self::Dependencies(key) | Self::Package(key, _) => Some(key),
        }
    }

    fn project<'a>(&self, projects: &'a [ToolProject]) -> Option<&'a ToolProject> {
        let key = self.key()?;
        projects.iter().find(|p| p.key == key)
    }

    fn package<'a>(&self, project: &'a ToolProject) -> Option<&'a ToolPackage> {
        let Self::Package(_, id) = self else {
            return None;
        };
        project.packages.iter().find(|p| p.id == *id)
    }
}

#[derive(Default)]
struct Picker {
    query: String,
    choice: Option<String>,
    backend: usize,
}

#[derive(Default)]
pub(super) struct Tools {
    pub(super) saved: ToolSettings,
    selected: Node,
    closed: BTreeSet<Node>,
    query: String,
    only: bool,
    picker: Option<Picker>,
}

#[derive(PartialEq, Eq, Clone, Copy)]
enum Source {
    Default,
    Project,
    Saved,
    Manifest,
    Native,
    Config,
}

impl Source {
    fn explicit(self) -> bool {
        !matches!(self, Self::Default | Self::Project)
    }
}

fn declared<'a>(choices: &'a ToolChoice, package: &ToolPackage) -> Option<(&'a String, Backend)> {
    let by_name = format!("{}@{}", package.name, package.version);
    [&package.id, &by_name, &package.name]
        .into_iter()
        .find_map(|key| choices.packages.get_key_value(key))
        .map(|(key, backend)| (key, *backend))
}

impl Tools {
    pub(super) fn picking(&self) -> bool {
        self.picker.is_some()
    }

    fn project_backend(&self, p: &ToolProject) -> (Backend, Source) {
        if let Some(value) = p.native.backend {
            (value, Source::Native)
        } else if let Some(value) = self.saved.projects.get(&p.key).and_then(|s| s.backend) {
            (value, Source::Saved)
        } else if let Some(value) = p.manifest.backend {
            (value, Source::Manifest)
        } else {
            (
                self.saved.defaults.backend.unwrap_or_default(),
                Source::Default,
            )
        }
    }

    fn project_linker(&self, p: &ToolProject) -> (Linker, Source) {
        if let Some(value) = p.config_linker {
            (value, Source::Config)
        } else if let Some(value) = self.saved.projects.get(&p.key).and_then(|s| s.linker) {
            (value, Source::Saved)
        } else if let Some(value) = p.manifest.linker {
            (value, Source::Manifest)
        } else {
            (
                self.saved.defaults.linker.unwrap_or_default(),
                Source::Default,
            )
        }
    }

    fn inherited(&self, p: &ToolProject, pkg: &ToolPackage) -> Backend {
        match self.project_backend(p).0 {
            Backend::CraneliftWorkspace if pkg.source.is_empty() => Backend::Cranelift,
            Backend::CraneliftWorkspace => Backend::Llvm,
            other => other,
        }
    }

    fn backend(&self, p: &ToolProject, pkg: &ToolPackage) -> (Backend, Source) {
        if let Some((_, value)) = declared(&p.native, pkg) {
            (value, Source::Native)
        } else if let Some(value) = self
            .saved
            .projects
            .get(&p.key)
            .and_then(|s| s.packages.get(&pkg.id))
        {
            (*value, Source::Saved)
        } else if let Some((_, value)) = declared(&p.manifest, pkg) {
            (value, Source::Manifest)
        } else {
            (self.inherited(p, pkg), Source::Project)
        }
    }

    fn matches<'a>(&self, p: &'a ToolProject, picker: &Picker) -> Vec<&'a ToolPackage> {
        let query = picker.query.trim().to_lowercase();
        p.packages
            .iter()
            .filter(|pkg| {
                !pkg.source.is_empty()
                    && (pkg.name.to_lowercase().contains(&query) || pkg.version.contains(&query))
                    && !self.backend(p, pkg).1.explicit()
            })
            .collect()
    }

    fn changed(&self, p: &ToolProject, edit: impl FnOnce(&mut ToolChoice)) -> ToolSettings {
        let mut next = self.saved.clone();
        let choice = next.projects.entry(p.key.clone()).or_default();
        edit(choice);
        if *choice == ToolChoice::default() {
            next.projects.remove(&p.key);
        }
        next
    }
}

impl Settings {
    fn rows(&self) -> (Vec<Node>, Branches) {
        let tools = &self.tools;
        let query = tools.query.trim().to_lowercase();
        let visible = |p: &ToolProject, pkg: &ToolPackage| {
            let explicit = tools.backend(p, pkg).1.explicit();
            (explicit || (!tools.only && pkg.source.is_empty()))
                && (pkg.name.to_lowercase().contains(&query)
                    || p.name.to_lowercase().contains(&query))
        };
        tree_rows(
            [Node::All],
            |node| {
                if node == &Node::All {
                    return Some(
                        self.projects
                            .iter()
                            .filter(|p| {
                                (p.name.to_lowercase().contains(&query)
                                    && (!tools.only
                                        || tools.project_backend(p).1.explicit()
                                        || tools.project_linker(p).1.explicit()))
                                    || p.packages.iter().any(|pkg| visible(p, pkg))
                            })
                            .map(|p| Node::Project(p.key.clone()))
                            .collect(),
                    );
                }
                let project = node.project(&self.projects)?;
                match node {
                    Node::Project(key) | Node::Dependencies(key) => {
                        let deps = matches!(node, Node::Dependencies(_));
                        let mut children: Vec<_> = project
                            .packages
                            .iter()
                            .filter(|pkg| deps != pkg.source.is_empty() && visible(project, pkg))
                            .map(|pkg| Node::Package(key.clone(), pkg.id.clone()))
                            .collect();
                        if !deps {
                            children.push(Node::Dependencies(key.clone()));
                        }
                        Some(children)
                    }
                    _ => None,
                }
            },
            |node| !tools.closed.contains(node) || !query.is_empty(),
        )
    }

    pub(super) fn update_catalog(&mut self, lists: Projects, saved: ToolSettings) {
        let projects = lists.tools;
        for p in projects.iter().skip(1) {
            if !self.projects.iter().any(|before| p.key == before.key) {
                self.tools.closed.insert(Node::Project(p.key.clone()));
            }
        }
        self.projects = projects;
        self.sandboxes = lists.permissions;
        self.tools.saved = saved;
        let rows = self.rows().0;
        if !rows.contains(&self.tools.selected) {
            self.tools.selected = self
                .tools
                .selected
                .key()
                .map(|key| Node::Project(key.to_owned()))
                .filter(|node| rows.contains(node))
                .unwrap_or_default();
            self.tools.picker = None;
        }
    }

    fn open_file(&self, id: &str, cx: &mut Cx<Message>) {
        let Some(project) = self.tools.selected.project(&self.projects) else {
            return;
        };
        let Some(root) = project.root.as_ref() else {
            return;
        };
        let path = if id == "tools.open.config" {
            let Some(path) = project.config_path.as_deref() else {
                return;
            };
            path
        } else {
            Path::new("Cargo.toml")
        };
        if !path
            .components()
            .all(|part| matches!(part, std::path::Component::Normal(_)))
        {
            return;
        }
        let file = root.join(path);
        cx.spawn(async move {
            Message(News::Opened(
                crate::outside::open_document(file)
                    .await
                    .map_err(|e| format!("{e:#}")),
            ))
        });
    }

    fn change_tool(&self, id: &str, index: usize) -> Option<ToolSettings> {
        let tools = &self.tools;
        if tools.selected == Node::All {
            let mut next = tools.saved.clone();
            match id {
                "tools.backend" => next.defaults.backend = Some(*BACKENDS.get(index)?),
                "tools.linker" => next.defaults.linker = Some(*LINKERS.get(index)?),
                _ => return None,
            }
            return Some(next);
        }
        let project = tools.selected.project(&self.projects)?;
        let selection = index.checked_sub(1);
        match id {
            "tools.backend" if project.native.backend.is_none() => {
                Some(tools.changed(project, |choice| {
                    choice.backend = selection.and_then(|i| BACKENDS.get(i).copied())
                }))
            }
            "tools.linker" if project.config_linker.is_none() => {
                Some(tools.changed(project, |choice| {
                    choice.linker = selection.and_then(|i| LINKERS.get(i).copied())
                }))
            }
            "tools.package.backend" | "tools.saved" | "tools.remove" => {
                let pkg = tools.selected.package(project)?;
                if declared(&project.native, pkg).is_some() {
                    return None;
                }
                let backend = match id {
                    "tools.remove" => None,
                    "tools.saved" => Some(*BACKENDS.get(index)?),
                    _ => selection.and_then(|i| BACKENDS.get(i).copied()),
                };
                Some(tools.changed(project, |choice| {
                    if let Some(backend) = backend {
                        choice.packages.insert(pkg.id.clone(), backend);
                    } else {
                        choice.packages.remove(&pkg.id);
                    }
                }))
            }
            _ => None,
        }
    }
}

impl Monitor {
    pub(super) fn tools_event(&mut self, id: &str, what: What, cx: &mut Cx<Message>) {
        if self.busy.is_some() {
            return;
        }
        let settings = &mut self.options;
        let project = settings.tools.selected.project(&settings.projects);
        let tools = &mut settings.tools;
        match (id, what) {
            ("tools.projects", What::Select(at)) => {
                if let Some(node) = at.lead.and_then(|i| settings.rows().0.get(i).cloned()) {
                    settings.tools.selected = node;
                }
            }
            ("tools.projects", What::Expand { row, open }) => {
                let (nodes, _) = settings.rows();
                if let Some(node) = nodes.get(row) {
                    if open {
                        settings.tools.closed.remove(node);
                    } else {
                        settings.tools.closed.insert(node.clone());
                        if !settings.rows().0.contains(&settings.tools.selected) {
                            settings.tools.selected = node.clone();
                        }
                    }
                }
            }
            ("tools.search", What::Change(Value::Text(query))) => {
                tools.query = query;
                settings.select_match(cx);
            }
            ("tools.only", What::Change(Value::Bool(only))) => {
                tools.only = only;
                settings.select_match(cx);
            }
            ("tools.add", What::Activate) if project.is_some() => {
                tools.picker = Some(Picker::default())
            }
            ("tools.cancel", What::Activate) | ("", What::Cancel | What::Close) => {
                tools.picker = None
            }
            ("tools.open" | "tools.open.config", What::Activate) => settings.open_file(id, cx),
            ("tools.find", What::Change(Value::Text(query))) => {
                if let Some(picker) = &mut tools.picker {
                    picker.query = query;
                    picker.choice = None;
                    cx.reveal("tools.picker", "tools.matches", 0);
                }
            }
            ("tools.matches", What::Select(at)) => {
                if let (Some(project), Some(picker)) = (project, &tools.picker) {
                    let selected = at
                        .lead
                        .and_then(|i| tools.matches(project, picker).get(i).map(|p| p.id.clone()));
                    if let Some(picker) = &mut tools.picker {
                        picker.choice = selected;
                    }
                }
            }
            ("tools.choice", What::Change(Value::Choice(i))) => {
                if let Some(picker) = &mut tools.picker {
                    picker.backend = i;
                }
            }
            ("tools.accept", What::Activate) => {
                if let (Some(p), Some(picker)) = (project, &tools.picker)
                    && let Some(pkg) = tools
                        .matches(p, picker)
                        .into_iter()
                        .find(|pkg| Some(&pkg.id) == picker.choice.as_ref())
                {
                    let changed = tools.changed(p, |choice| {
                        choice
                            .packages
                            .insert(pkg.id.clone(), BACKENDS[picker.backend]);
                    });
                    self.act(Action::Tools(changed), cx);
                }
            }
            ("tools.remove", What::Activate) => {
                if let Some(next) = settings.change_tool(id, 0) {
                    self.act(Action::Tools(next), cx);
                }
            }
            (_, What::Change(Value::Choice(i))) => {
                if let Some(next) = settings.change_tool(id, i) {
                    self.act(Action::Tools(next), cx);
                }
            }
            _ => {}
        }
    }
}

impl Settings {
    fn select_match(&mut self, cx: &mut Cx<Message>) {
        let nodes = self.rows().0;
        if !nodes.contains(&self.tools.selected) {
            self.tools.selected = nodes.get(1).cloned().unwrap_or_default();
        }
        cx.reveal(SETTINGS, "tools.projects", 0);
    }

    pub(super) fn tools_saved(&mut self, saved: ToolSettings, cx: &mut Cx<Message>) {
        self.tools.saved = saved;
        if let Some(picker) = self.tools.picker.take()
            && let Some(key) = self.tools.selected.key().map(str::to_owned)
            && let Some(id) = picker.choice
        {
            self.tools.query.clear();
            self.tools.closed.remove(&Node::Dependencies(key.clone()));
            self.tools.closed.remove(&Node::Project(key.clone()));
            self.tools.selected = Node::Package(key, id);
            cx.focus(SETTINGS, "tools.projects");
        }
        let rows = self.rows().0;
        if !rows.contains(&self.tools.selected) {
            self.tools.selected = self
                .tools
                .selected
                .key()
                .map(|key| Node::Project(key.to_owned()))
                .filter(|node| rows.contains(node))
                .unwrap_or_default();
        }
        if let Some(at) = rows.iter().position(|node| *node == self.tools.selected) {
            cx.reveal(SETTINGS, "tools.projects", at);
        }
    }
}
