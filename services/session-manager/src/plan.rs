//! Which parts a build has: `share/doma/session.toml`, and the programs beside it.

use anyhow::{Context, Result, bail};
use serde::Deserialize;
use std::collections::HashSet;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// The newest `version` of a `session.toml` that this session manager can start.
pub const VERSION: u32 = 1;

/// What a build without a file of its own gets.
const DEFAULT: &str = include_str!("../session.toml");

/// Which set of parts to start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Session,
    /// Before anyone has signed in.
    Greeter,
}

/// The parts of one build, ready to be started.
#[derive(Debug, Clone, PartialEq)]
pub struct Plan {
    /// The folder with `bin/` and `share/`, usually in the Nix store.
    pub build: PathBuf,
    /// In a Folder build, the store path for everything shared by two ordinary app edits.
    pub folder_base: Option<PathBuf>,
    pub parts: Vec<std::sync::Arc<Part>>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Part {
    pub name: String,
    pub role: Role,
    pub program: PathBuf,
    /// Where the links to it lead. Two builds with the same file have the same program.
    pub file: PathBuf,
    pub arguments: Vec<String>,
    /// Added on a virtual screen.
    pub virtual_arguments: Vec<String>,
    /// Starts once these are ready.
    pub after: Vec<String>,
    pub ready: ReadyWhen,
    pub socket: Socket,
    /// It can be opened by its name like an app, although it always runs.
    pub opens: bool,
    /// If it can't be started, a new build has failed as a whole.
    pub required: bool,
    pub ready_within: Duration,
    pub stop_within: Duration,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Role {
    /// Runs for the whole session.
    #[default]
    Part,
    Compositor,
    /// Holds the connections of third-party apps while the compositor is replaced.
    Proxy,
    /// Runs while the session is locked.
    Lock,
    /// Signs somebody in. The session ends when it does.
    Greeter,
    /// Runs while the owner has it open.
    App,
}

/// How a program shows that others can rely on it.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ReadyWhen {
    /// As soon as it runs.
    #[default]
    Started,
    /// It writes a line to `{ready-fd}`.
    Line,
    /// It owns this name on the session bus.
    Bus(String),
}

/// Which socket `WAYLAND_DISPLAY` names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Socket {
    #[default]
    App,
    /// The one with the private globals.
    Shell,
}

// Unknown keys are ignored on purpose: the file may come from a newer build.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "kebab-case")]
struct File {
    version: u32,
    #[serde(default, rename = "part")]
    parts: Vec<Entry>,
    #[serde(default, rename = "app")]
    apps: Vec<Entry>,
    #[serde(default, rename = "greeter")]
    greeter: Vec<Entry>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "kebab-case")]
struct Entry {
    name: String,
    program: String,
    #[serde(default)]
    role: Role,
    #[serde(default)]
    arguments: Vec<String>,
    #[serde(default)]
    virtual_arguments: Vec<String>,
    /// Everything comes after the compositor unless it says something else.
    after: Option<Vec<String>>,
    #[serde(default)]
    ready: ReadyWhen,
    #[serde(default)]
    socket: Socket,
    #[serde(default)]
    opens: bool,
    #[serde(default)]
    required: bool,
    ready_within: Option<f64>,
    stop_within: Option<f64>,
}

impl Plan {
    /// Reads what `build` consists of. Programs that the build doesn't have are left out, except for the compositor.
    pub fn load(build: &Path, kind: Kind) -> Result<Plan> {
        let path = build.join("share/doma/session.toml");
        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => DEFAULT.to_owned(),
            Err(e) => {
                return Err(e).with_context(|| format!("{} can't be read.", path.display()));
            }
        };
        let mut plan = Self::parse(&text, build, kind).with_context(|| {
            format!(
                "The desktop in {} can't be started by this session manager.",
                build.display()
            )
        })?;
        let store = Some(Path::new("/nix/store"));
        if kind == Kind::Session
            && build.parent() == store
            && build.canonicalize().is_ok_and(|path| path == build)
        {
            plan.folder_base = build
                .join("share/doma/folder-base")
                .read_link()
                .ok()
                .filter(|path| path.parent() == store);
        }
        Ok(plan)
    }

    fn parse(text: &str, build: &Path, kind: Kind) -> Result<Plan> {
        // The version alone first: a file from the future may not even have the shape below.
        #[derive(Deserialize)]
        struct Version {
            version: u32,
        }
        let version = toml::from_str::<Version>(text)
            .context("session.toml has no version.")?
            .version;
        if version == 0 || version > VERSION {
            bail!(
                "session.toml has version {version}, and only versions up to {VERSION} are known here. Sign in again to use it."
            );
        }
        let file: File = toml::from_str(text).context("session.toml has a mistake.")?;
        debug_assert_eq!(file.version, version);

        let mut entries = Vec::new();
        match kind {
            Kind::Greeter => entries.extend(file.greeter),
            Kind::Session => {
                entries.extend(file.parts);
                entries.extend(file.apps.into_iter().map(|mut app| {
                    app.role = Role::App;
                    app
                }));
            }
        }

        let mut names = HashSet::new();
        for entry in &entries {
            if entry.name.is_empty() || !names.insert(entry.name.clone()) {
                bail!("session.toml names the part \"{}\" twice.", entry.name);
            }
            // A program is a file in this build, never one from somewhere else.
            if entry.program.is_empty()
                || entry.program.starts_with('.')
                || entry.program.contains('/')
            {
                bail!(
                    "session.toml has the program \"{}\", which isn't a plain name.",
                    entry.program
                );
            }
        }
        let one = |role: Role| entries.iter().filter(|e| e.role == role).count();
        if one(Role::Compositor) != 1 {
            bail!("session.toml has to name exactly one compositor.");
        }
        if one(Role::Proxy) > 1 || one(Role::Lock) > 1 || one(Role::Greeter) > 1 {
            bail!("session.toml names two parts for one role.");
        }
        let compositor = entries
            .iter()
            .find(|e| e.role == Role::Compositor)
            .map(|e| e.name.clone())
            .unwrap_or_default();

        let mut parts = Vec::new();
        for entry in entries {
            let program = build.join("bin").join(&entry.program);
            if !is_program(&program) {
                if entry.role == Role::Compositor || entry.role == Role::Greeter {
                    bail!("{} is missing.", program.display());
                }
                tracing::debug!(part = entry.name, "not in this build");
                continue;
            }
            let after = match (entry.role, entry.after) {
                // Nothing of these may wait for anything else, or a session could be stuck uncovered or without its apps.
                (Role::Compositor | Role::Proxy, _) => Vec::new(),
                (_, None) => vec![compositor.clone()],
                (Role::App | Role::Lock | Role::Greeter, Some(mut after)) => {
                    if !after.contains(&compositor) {
                        after.push(compositor.clone());
                    }
                    after
                }
                (Role::Part, Some(after)) => after,
            };
            parts.push(Part {
                file: program.canonicalize().unwrap_or_else(|_| program.clone()),
                program,
                role: entry.role,
                arguments: entry.arguments,
                virtual_arguments: entry.virtual_arguments,
                after,
                ready: entry.ready,
                socket: entry.socket,
                opens: entry.opens,
                required: entry.required || entry.role == Role::Compositor,
                ready_within: seconds(entry.ready_within, 10.0, &entry.name)?,
                stop_within: seconds(entry.stop_within, 10.0, &entry.name)?,
                name: entry.name,
            });
        }
        check_order(&parts)?;
        Ok(Plan {
            build: build.to_owned(),
            folder_base: None,
            parts: parts.into_iter().map(std::sync::Arc::new).collect(),
        })
    }

    /// Nix also includes the session description, programs outside the plan, data and app dependencies
    /// in the common base. A changed part that runs the desktop always takes the full handover.
    pub fn only_apps_changed(&self, next: &Plan) -> bool {
        self.folder_base.is_some()
            && self.folder_base == next.folder_base
            && self.parts.len() == next.parts.len()
            && self.parts.iter().zip(&next.parts).all(|(old, new)| {
                old.name == new.name
                    && old.role == new.role
                    && (old.role == Role::App || old.file == new.file)
            })
    }

    pub fn has(&self, role: Role) -> bool {
        self.parts.iter().any(|part| part.role == role)
    }

    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.parts.iter().map(|part| part.name.as_str())
    }

    /// The last part of the build's path, such as `abc…-doma-1.0`.
    pub fn build_name(&self) -> String {
        self.build
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default()
    }
}

fn seconds(value: Option<f64>, otherwise: f64, name: &str) -> Result<Duration> {
    let value = value.unwrap_or(otherwise);
    if !(0.01..=600.0).contains(&value) {
        bail!("session.toml gives \"{name}\" {value} seconds. It has to be between 0.01 and 600.");
    }
    Ok(Duration::from_secs_f64(value))
}

fn is_program(path: &Path) -> bool {
    std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

/// Refuses parts that wait for each other in a circle, because none of them would ever start.
fn check_order(parts: &[Part]) -> Result<()> {
    let mut done: HashSet<&str> = HashSet::new();
    loop {
        let before = done.len();
        for part in parts {
            // A name that isn't there belongs to a program this build doesn't have. Nobody waits for it.
            let waits = part.after.iter().any(|name| {
                parts.iter().any(|other| &other.name == name) && !done.contains(name.as_str())
            });
            if !waits {
                done.insert(&part.name);
            }
        }
        if done.len() == parts.len() {
            return Ok(());
        }
        if done.len() == before {
            let stuck: Vec<_> = parts
                .iter()
                .filter(|part| !done.contains(part.name.as_str()))
                .map(|part| part.name.as_str())
                .collect();
            bail!(
                "session.toml has parts that wait for each other: {}.",
                stuck.join(", ")
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A build with these programs in it.
    fn build(programs: &[&str]) -> tempfile::TempDir {
        let folder = tempfile::tempdir().unwrap();
        let bin = folder.path().join("bin");
        std::fs::create_dir(&bin).unwrap();
        for program in programs {
            let path = bin.join(program);
            std::fs::write(&path, "#!/bin/sh\n").unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        folder
    }

    fn names(plan: &Plan) -> Vec<&str> {
        plan.parts.iter().map(|p| p.name.as_str()).collect()
    }

    fn error(text: &str, programs: &[&str]) -> String {
        let folder = build(programs);
        format!(
            "{:#}",
            Plan::parse(text, folder.path(), Kind::Session).unwrap_err()
        )
    }

    #[test]
    fn a_build_without_a_file_gets_the_usual_parts_that_it_has() {
        let folder = build(&["doma-compositor", "doma-profile-service", "doma-explorer"]);
        let plan = Plan::load(folder.path(), Kind::Session).unwrap();
        assert_eq!(
            names(&plan),
            ["profile-service", "compositor", "desktop", "explorer"]
        );
        assert!(!plan.has(Role::Proxy) && !plan.has(Role::Lock));
        let service = &plan.parts[0];
        assert_eq!(service.ready, ReadyWhen::Bus("os.doma.Profile".into()));
        assert!(service.after.is_empty());
        assert_eq!(plan.parts[3].after, ["desktop", "compositor"]);
    }

    #[test]
    fn the_greeter_brings_nothing_else() {
        let folder = build(&["doma-compositor", "doma-greeter", "doma-profile-service"]);
        let plan = Plan::load(folder.path(), Kind::Greeter).unwrap();
        assert_eq!(names(&plan), ["compositor", "greeter"]);
        assert!(plan.parts[0].arguments.contains(&"--greeter".into()));
        assert!(!plan.parts[0].arguments.contains(&"--wayland-fd".into()));
    }

    #[test]
    fn a_build_without_a_compositor_is_refused() {
        let folder = build(&["doma-explorer"]);
        let e = format!(
            "{:#}",
            Plan::load(folder.path(), Kind::Session).unwrap_err()
        );
        assert!(e.contains("doma-compositor is missing"), "{e}");
    }

    #[test]
    fn a_newer_file_is_read_as_far_as_possible() {
        let text = r#"
            version = 1
            look = "new"
            [[part]]
            name = "compositor"
            role = "compositor"
            program = "c"
            color = "yellow"
            [[widget]]
            name = "x"
        "#;
        let folder = build(&["c"]);
        let plan = Plan::parse(text, folder.path(), Kind::Session).unwrap();
        assert_eq!(names(&plan), ["compositor"]);
        let e = error("version = 2\npart = 7", &["c"]);
        assert!(
            e.contains("version 2") && e.contains("Sign in again"),
            "{e}"
        );
    }

    #[test]
    fn mistakes_are_named() {
        let compositor =
            "version = 1\n[[part]]\nname = \"c\"\nrole = \"compositor\"\nprogram = \"c\"\n";
        let programs = ["c", "a", "b"];
        for (more, says) in [
            ("[[part]]\nname = \"c\"\nprogram = \"a\"", "\"c\" twice"),
            (
                "[[part]]\nname = \"a\"\nprogram = \"../a\"",
                "isn't a plain name",
            ),
            (
                "[[part]]\nname = \"a\"\nprogram = \"/bin/sh\"",
                "isn't a plain name",
            ),
            (
                "[[part]]\nname = \"a\"\nprogram = \"..\"",
                "isn't a plain name",
            ),
            (
                "[[part]]\nname = \"a\"\nrole = \"compositor\"\nprogram = \"a\"",
                "exactly one compositor",
            ),
            (
                "[[part]]\nname = \"a\"\nprogram = \"a\"\nafter = [\"b\"]\n[[part]]\nname = \"b\"\nprogram = \"b\"\nafter = [\"a\"]",
                "wait for each other: a, b",
            ),
            (
                "[[part]]\nname = \"a\"\nprogram = \"a\"\nready-within = 1e9",
                "between 0.01 and 600",
            ),
            (
                "[[part]]\nname = \"a\"\nprogram = \"a\"\nstop-within = nan",
                "between 0.01 and 600",
            ),
        ] {
            let e = error(&format!("{compositor}{more}"), &programs);
            assert!(e.contains(says), "{more}: {e}");
        }
        assert!(error("version = 1", &[]).contains("exactly one compositor"));
        assert!(error("nonsense", &[]).contains("no version"));
    }

    #[test]
    fn the_compositor_and_the_lock_screen_cant_be_made_to_wait() {
        let text = r#"
            version = 1
            [[part]]
            name = "slow"
            program = "a"
            after = []
            [[part]]
            name = "c"
            role = "compositor"
            program = "c"
            after = ["slow"]
            [[part]]
            name = "lock"
            role = "lock"
            program = "b"
            after = []
        "#;
        let folder = build(&["a", "b", "c"]);
        let plan = Plan::parse(text, folder.path(), Kind::Session).unwrap();
        assert!(plan.parts[1].after.is_empty());
        assert_eq!(plan.parts[2].after, ["c"]);
    }
}
