//! The tree shows values in force. Its editor writes only the selected scope.
//! File settings can be inspected on remote projects and opened on local ones.

use super::*;

fn source_name(pkg: &ToolPackage) -> String {
    // An embedded user name, query or path in a private URL isn't a label.
    let source = &pkg.source;
    let host = source
        .split_once("://")
        .map(|(_, s)| s)
        .and_then(|s| s.split(['/', '?', '#']).next())
        .and_then(|s| s.rsplit('@').next())
        .unwrap_or("");
    match host {
        "github.com"
            if source.starts_with("registry+")
                && source.ends_with("/rust-lang/crates.io-index") =>
        {
            "crates.io".into()
        }
        "index.crates.io" => "crates.io".into(),
        "" => "Other".into(),
        _ => host.to_string(),
    }
}

fn usage(pkg: &ToolPackage) -> String {
    let used = match pkg.used_by.as_slice() {
        [] => return "No dependent packages listed".into(),
        [a, b] => format!("{a} and {b}"),
        many => many.join(", "),
    };
    format!("Used by {used}")
}

fn file_name(p: &ToolProject) -> &str {
    p.config_path
        .as_deref()
        .and_then(Path::file_name)
        .and_then(|n| n.to_str())
        .unwrap_or("config.toml")
}

fn cell(
    kind: &str,
    at: usize,
    tool: impl ToString,
    source: Source,
    p: Option<&ToolProject>,
) -> View {
    let value = tool.to_string();
    let caption = match source {
        Source::Default if p.is_some() => "default",
        Source::Project => "project",
        Source::Manifest | Source::Native => "Cargo.toml",
        Source::Config => p.map(file_name).unwrap_or("config.toml"),
        _ => "",
    };
    let suffix = if caption.is_empty() {
        String::new()
    } else {
        format!(" ({caption})")
    };
    let shown = match value.as_str() {
        "Cranelift for workspace crates only" => "Workspace",
        "Project or system linker" => "Project",
        _ => &value,
    };
    let name = label(format!("tools.{kind}.{at}"), shown)
        .when(source.explicit(), |v| v.text(Type::ControlStrong));
    let from = label(format!("tools.{kind}.from.{at}"), &suffix).cut_end();
    row([name.rigid(), from]).tooltip(format!("{value}{suffix}"))
}

fn select<T: Copy + PartialEq + ToString>(
    id: &str,
    inherit: Option<String>,
    saved: Option<T>,
    choices: &[T],
) -> View {
    let index = choices.iter().position(|v| Some(*v) == saved);
    let selection = if inherit.is_some() {
        index.map_or(0, |i| i + 1)
    } else {
        index.unwrap_or(0)
    };
    drop_down(
        id,
        Some(selection),
        inherit
            .into_iter()
            .chain(choices.iter().map(ToString::to_string)),
    )
    .grow()
}

fn file(id: &str, label_text: &str, button_text: &str, available: bool) -> View {
    let gap = Look::built_in().size.builds.gap;
    let mut items = vec![
        label(format!("{id}.value"), label_text)
            .strong()
            .cut_end()
            .grow(),
    ];
    if available {
        items.push(button(id, button_text).rigid());
    }
    row(items).gap(gap).align(Align::Center).grow()
}

fn key(id: &str, name: String) -> View {
    label(id, &name).tooltip(&name).cut_end()
}

impl Settings {
    /// The name of a project. If another computer builds one of the same name here, or there are two of them, it says which.
    fn title(&self, p: &ToolProject) -> String {
        let named = || self.projects.iter().filter(|other| other.name == p.name);
        let here = p.root.is_some();
        let same = named().filter(|other| other.root.is_some() == here && other.client == p.client);
        let alone = named().count() == 1;
        match (alone, same.count(), p.client.as_str()) {
            (true, ..) => p.name.clone(),
            (false, 1, "") if here => p.name.clone(),
            (false, 1, client) if !client.is_empty() => format!("{} · {client}", p.name),
            _ => format!("{} · {}", p.name, &p.key[..8]),
        }
    }

    fn editor(&self) -> View {
        let t = &self.tools;
        let s = &Look::built_in().size.builds;
        let defaults = &t.saved.defaults;
        let Some(project) = t.selected.project(&self.projects) else {
            let mut controls = vec![
                form([
                    line(
                        "Compiler backend",
                        select("tools.backend", None, defaults.backend, &BACKENDS),
                    ),
                    line(
                        "Linker",
                        select("tools.linker", None, defaults.linker, &LINKERS),
                    ),
                ])
                .label_width(Track::Fit),
            ];
            if self.projects.is_empty() && self.listed {
                controls.push(text("Build a project here to choose its own tools."));
            }
            return group("tools.chosen", "All projects", controls).gap(s.gap);
        };
        let local = project.root.is_some();
        let saved = t.saved.projects.get(&project.key);
        let edit = |name: String, fields: Vec<View>| group("tools.chosen", name, fields).gap(s.gap);
        if matches!(&t.selected, Node::Dependencies(_)) {
            return edit(
                "Dependency overrides".into(),
                vec![
                    text("Only dependencies with an override appear here."),
                    text("Choose Add dependency override to find another one."),
                ],
            );
        }
        let scope = &project.metadata_scope;
        if let Some(pkg) = t.selected.package(project) {
            let dep = !pkg.source.is_empty();
            let title = if dep {
                format!("Dependency: {} {}", pkg.name, pkg.version)
            } else {
                format!("Package: {}", pkg.name)
            };
            let (backend, source) = t.backend(project, pkg);
            if let Some((name, _)) = declared(&project.native, pkg) {
                let cc = file("tools.open", &backend.to_string(), "Open Cargo.toml", local);
                return edit(
                    title,
                    vec![
                        form([line("Compiler backend", cc)]).label_width(Track::Fit),
                        text("Workspace root: Cargo.toml"),
                        key(
                            "tools.key",
                            format!("profile.dev.package.{name}.codegen-backend"),
                        ),
                    ],
                );
            }
            let inherited = t.inherited(project, pkg);
            let manifest = declared(&project.manifest, pkg);
            let setting = if let Some((_, b)) = manifest {
                format!("Use Cargo.toml ({b})")
            } else {
                format!("Use project setting ({inherited})")
            };
            let explicit = saved.and_then(|s| s.packages.get(&pkg.id)).copied();
            let mut fields = if dep {
                let choices = select("tools.saved", None, Some(backend), &BACKENDS[..2]);
                vec![
                    row([
                        text("Compiler backend"),
                        choices,
                        button("tools.remove", "Remove override").disabled(source != Source::Saved),
                    ])
                    .gap(s.inset)
                    .align(Align::Center),
                ]
            } else {
                vec![
                    form([line(
                        "Compiler backend",
                        select(
                            "tools.package.backend",
                            Some(setting),
                            explicit,
                            &BACKENDS[..2],
                        ),
                    )])
                    .label_width(Track::Fit),
                ]
            };
            if let Some((name, value)) = manifest {
                let origin = format!("{scope}.metadata.doma.packages.{name} = {value}");
                fields.push(
                    row([
                        key("tools.key", origin).grow(),
                        button("tools.open", "Open Cargo.toml").disabled(!local),
                    ])
                    .gap(s.inset)
                    .align(Align::Center),
                );
            }
            if dep {
                fields.push(key(
                    "tools.usage",
                    format!("{}   ·   {}", source_name(pkg), usage(pkg)),
                ));
                if manifest.is_none() {
                    fields.push(text(format!(
                        "Removing this override restores the project setting ({inherited})."
                    )));
                }
            } else if manifest.is_none() {
                fields.push(text(
                    "Applies only to this package. The project sets the linker.",
                ));
            }
            return edit(title, fields);
        }
        let mut notes = vec![];
        let backend = if let Some(native) = project.native.backend {
            notes.push(key(
                "tools.key",
                "Cargo.toml   ·   profile.dev.codegen-backend".into(),
            ));
            file("tools.open", &native.to_string(), "Open Cargo.toml", local)
        } else {
            let parent = if let Some(b) = project.manifest.backend {
                format!("Use Cargo.toml ({b})")
            } else {
                format!("Use default ({})", defaults.backend.unwrap_or_default())
            };
            select(
                "tools.backend",
                Some(parent),
                saved.and_then(|s| s.backend),
                &BACKENDS,
            )
        };
        let linker = if let Some(value) = project.config_linker {
            let path = project.config_path.as_ref().map_or_else(
                || "Cargo configuration".to_string(),
                |p| p.display().to_string(),
            );
            let origin = format!(
                "{path}   ·   {}",
                project.config_key.as_deref().unwrap_or("linker")
            );
            notes.push(key("tools.config.key", origin));
            file(
                "tools.open.config",
                &value.to_string(),
                &format!("Open {}", file_name(project)),
                local && project.config_path.is_some(),
            )
        } else {
            let parent = if let Some(l) = project.manifest.linker {
                format!("Use Cargo.toml ({l})")
            } else {
                format!("Use default ({})", defaults.linker.unwrap_or_default())
            };
            select(
                "tools.linker",
                Some(parent),
                saved.and_then(|s| s.linker),
                &LINKERS,
            )
        };
        let mut fields = vec![
            form([line("Compiler backend", backend), line("Linker", linker)])
                .label_width(Track::Fit),
        ];
        if project.native.backend.is_none()
            && (project.manifest.backend.is_some() || project.manifest.linker.is_some())
        {
            let switches: Vec<_> = [
                ("backend", project.manifest.backend.is_some()),
                ("linker", project.manifest.linker.is_some()),
            ]
            .into_iter()
            .filter_map(|(key, yes)| yes.then_some(key))
            .collect();
            let origin = format!("{scope}.metadata.doma.{}", switches.join(", "));
            fields.push(
                row([
                    key("tools.key", origin).grow(),
                    button("tools.open", "Open Cargo.toml").disabled(!local),
                ])
                .gap(s.gap)
                .align(Align::Center),
            );
        }
        fields.extend(notes);
        edit(format!("Project: {}", project.name), fields)
    }

    pub(crate) fn tree(&self, cx: &ViewCx) -> View {
        let s = &cx.look().size.builds;
        let t = &self.tools;
        let (nodes, branches) = self.rows();
        let selected = nodes.iter().position(|n| *n == t.selected);
        let columns = Columns::new([
            Column::growing("project", "Project or package", s.title),
            Column::new("compiler", "Compiler backend", s.title),
            Column::new("linker", "Linker", s.detail),
        ])
        .fit(cx, "tools.projects");
        let list = List::new("tools.projects", nodes.len())
            .columns(&columns)
            .tree(&branches)
            .selection(&Selection::maybe(selected))
            .name("Projects and packages")
            .show(cx, |at| {
                let node = &nodes[at];
                let project = node.project(&self.projects);
                let (name, picture, compiler, linker) = if let Some(p) = project {
                    if let Some(pkg) = node.package(p) {
                        let dep = !pkg.source.is_empty();
                        let (backend, source) = t.backend(p, pkg);
                        let linker = if dep {
                            text("")
                        } else {
                            cell("ld", at, t.project_linker(p).0, Source::Project, project)
                        };
                        let (name, picture) = if dep {
                            (format!("{} {}", pkg.name, pkg.version), "file")
                        } else {
                            (pkg.name.clone(), "app")
                        };
                        (
                            name,
                            picture,
                            cell("cc", at, backend, source, project),
                            linker,
                        )
                    } else if matches!(node, Node::Dependencies(_)) {
                        let n = p
                            .packages
                            .iter()
                            .filter(|pkg| !pkg.source.is_empty() && t.backend(p, pkg).1.explicit())
                            .count();
                        (
                            format!("Dependency overrides ({n})"),
                            "folder-open",
                            text(""),
                            text(""),
                        )
                    } else {
                        let (backend, cc) = t.project_backend(p);
                        let (linker, ld) = t.project_linker(p);
                        let name = self.title(p);
                        (
                            name,
                            if t.closed.contains(node) {
                                "folder"
                            } else {
                                "folder-open"
                            },
                            cell("cc", at, backend, cc, project),
                            cell("ld", at, linker, ld, project),
                        )
                    }
                } else {
                    (
                        "All projects".into(),
                        "settings",
                        cell(
                            "cc",
                            at,
                            t.saved.defaults.backend.unwrap_or_default(),
                            Source::Default,
                            None,
                        ),
                        cell(
                            "ld",
                            at,
                            t.saved.defaults.linker.unwrap_or_default(),
                            Source::Default,
                            None,
                        ),
                    )
                };
                let named = named_with(icon(picture, 16.0), &name)
                    .gap(s.gap)
                    .paddings(0.0, 0.0, 0.0, 0.0)
                    .tooltip(&name);
                columns
                    .row(cx, [named, compiler, linker])
                    .id(format!("tools.row.{at}"))
                    .name(name)
            })
            .first_focus()
            .bar_when_needed()
            .surface(Part::Sunk)
            .grow();
        let can_add = t.selected.project(&self.projects).is_some_and(|p| {
            p.packages
                .iter()
                .any(|pkg| !pkg.source.is_empty() && !t.backend(p, pkg).1.explicit())
        });
        let filters = row([
            search_field("tools.search", t.query.as_str())
                .name("Search")
                .hint("Find a project or package")
                .grow(),
            check_box("tools.only", "Overrides only", t.only).rigid(),
            button("tools.add", "Add dependency override…")
                .disabled(!can_add)
                .rigid(),
        ])
        .gap(s.inset)
        .align(Align::Center);
        column([
            filters.rigid(),
            list,
            self.editor().min_height(s.project).rigid(),
        ])
        .gap(s.gap)
        .grow()
    }

    pub(crate) fn picker(&self, cx: &ViewCx) -> View {
        let t = &self.tools;
        let Some((picker, p)) = t.picker.as_ref().zip(t.selected.project(&self.projects)) else {
            return text("");
        };
        let s = &cx.look().size.builds;
        let packages = t.matches(p, picker);
        let choice = packages
            .iter()
            .position(|pkg| Some(&pkg.id) == picker.choice.as_ref());
        let columns = Columns::new([
            Column::growing("name", "Dependency", s.title),
            Column::new("version", "Version", s.branch),
            Column::new("source", "Source", s.time),
        ])
        .fit(cx, "tools.matches");
        let matches = List::new("tools.matches", packages.len())
            .columns(&columns)
            .name(format!("Dependencies in {}", p.name))
            .selection(&Selection::maybe(choice))
            .show(cx, |i| {
                let pkg = packages[i];
                let source = source_name(pkg);
                columns
                    .row(
                        cx,
                        [
                            row([icon("file", 16.0), item_name(&pkg.name).cut_end().grow()])
                                .gap(s.gap),
                            text(&pkg.version).cut_end(),
                            text(&source).tooltip(&source).cut_end(),
                        ],
                    )
                    .id(format!("tools.result.{i}"))
                    .name(format!("{} {} · {source}", pkg.name, pkg.version))
            })
            .bar_when_needed()
            .surface(Part::Sunk)
            .height(s.machine);
        let origin = choice.map(|i| usage(packages[i])).unwrap_or_else(|| {
            if packages.is_empty() {
                "No matching dependencies.".into()
            } else {
                "Choose a dependency and version from this project.".into()
            }
        });
        let backend = row([
            text("Compiler backend"),
            drop_down(
                "tools.choice",
                Some(picker.backend),
                BACKENDS[..2].iter().map(ToString::to_string),
            )
            .grow(),
        ])
        .gap(s.inset)
        .align(Align::Center);
        column([
            row([
                icon("folder-open", 16.0),
                text(format!("Dependencies of {}", p.name))
                    .strong()
                    .cut_end()
                    .grow(),
            ])
            .gap(s.gap)
            .align(Align::Center),
            search_field("tools.find", picker.query.as_str())
                .name("Find a dependency")
                .hint("Find a dependency or version")
                .first_focus(),
            matches,
            key("tools.used", origin),
            backend,
            text(format!(
                "This setting applies only to this version in {}.",
                p.name
            ))
            .cut_end(),
            buttons([
                button("tools.cancel", "Cancel").on_escape(),
                button("tools.accept", "Add")
                    .on_return()
                    .disabled(choice.is_none()),
            ]),
        ])
        .gap(s.inset)
        .padding(s.inset)
    }
}
