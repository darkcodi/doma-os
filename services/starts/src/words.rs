//! What the balloon and Control Panel say. Several files can be one thing for people: a unit, the link that turns it on, and the
//! script that it starts.

use crate::kept::{Allowed, Away, By, State};
use crate::look::{Below, print};
use crate::places::{What, stays};
use crate::settings::Name;
use doma_bus::types::{Start, Starts, StartsNews};
use doma_guard::clean;

/// As long as one line of a balloon.
const NAME: usize = 48;

/// What all entries have.
struct About<'a> {
    path: &'a Below,
    setting: Option<&'a Name>,
    what: What,
    because: Option<&'a Below>,
}

impl<'a> From<&'a Away> for About<'a> {
    fn from(one: &'a Away) -> Self {
        About {
            path: &one.path,
            setting: one.setting.as_ref(),
            what: one.what,
            because: one.because.as_ref(),
        }
    }
}

impl<'a> From<&'a Allowed> for About<'a> {
    fn from(one: &'a Allowed) -> Self {
        About {
            path: &one.path,
            setting: one.setting.as_ref(),
            what: one.what,
            because: one.because.as_ref(),
        }
    }
}

/// `nix-update.service` for the unit, for a link to it in `default.target.wants` and for `nix-update.service.d/more.conf`.
fn unit(path: &str) -> Option<String> {
    let mut parts = path.rsplit('/');
    let (name, folder) = (parts.next()?, parts.next().unwrap_or_default());
    let is_below =
        |folder: &str| folder.ends_with(".d") && folder.trim_end_matches(".d").contains('.');
    match is_below(folder) {
        true => Some(folder.trim_end_matches(".d").into()),
        false => path.contains("/systemd/user").then(|| name.into()),
    }
}

impl About<'_> {
    /// The same for everything that people see as one thing.
    fn group(&self) -> String {
        let of = |path: &Below| match unit(path.as_str()) {
            // A timer and what it starts have the same name.
            Some(unit) => {
                let name = unit
                    .rsplit_once('.')
                    .map_or(unit.as_str(), |(name, _)| name);
                format!("unit {name}")
            }
            None => path.as_str().into(),
        };
        match (self.because, self.setting) {
            (Some(because), _) => of(because),
            (None, Some(_)) => self.path.as_str().into(),
            (None, None) => of(self.path),
        }
    }

    /// For the start of a sentence.
    fn name(&self) -> String {
        let path = shown(self.path);
        let name = match (self.setting, self.what) {
            (Some(setting), _) => return setting_name(self.path, setting),
            (None, What::Service) => unit(self.path.as_str()).unwrap_or(path),
            (None, _) => path,
        };
        clean(&name, NAME)
    }

    /// What it is, for the second column.
    fn kind(&self) -> String {
        match (self.setting, self.what) {
            (Some(_), _) => format!("A setting of {}", program(self.path)),
            (None, What::Service) => match self.path.as_str() {
                path if path.ends_with(".timer") => "A timer".into(),
                path if path.contains("environment.d") => "Settings for all programs".into(),
                path if path.contains("pipewire") || path.contains("wireplumber") => {
                    "Settings for sound".into()
                }
                _ => "A service".into(),
            },
            (None, What::Shell) => "A file for the terminal".into(),
            (None, What::Program) => "A program in place of the system's".into(),
            (None, What::App) => "A menu entry in place of the system's".into(),
            (None, What::Settings) => format!("Settings of {}", program(self.path)),
            (None, What::Script) => "A script".into(),
        }
    }
}

pub fn shown(path: &Below) -> String {
    format!("~/{}", path.as_str())
}

/// Whose settings these are.
fn program(path: &Below) -> String {
    let path = path.as_str();
    let known = [
        (".claude", "Claude Code"),
        (".codex", "Codex"),
        (".gemini", "Gemini"),
        (".cursor", "Cursor"),
        (".cargo", "Cargo"),
        (".gitconfig", "Git"),
        (".config/git", "Git"),
        (".ssh", "SSH"),
        (".gnupg", "GnuPG"),
        (".npmrc", "npm"),
        (".config/nix", "Nix"),
        (".vim", "Vim"),
        (".config/nvim", "Neovim"),
        (".emacs", "Emacs"),
        (".config/emacs", "Emacs"),
        (".local/lib/python", "Python"),
        (".config/gtk", "GTK"),
    ];
    let found = known.iter().find(|(start, _)| path.starts_with(start));
    match found {
        Some((_, name)) => (*name).into(),
        None => {
            let name = path.rsplit('/').next().unwrap_or(path);
            clean(name.trim_start_matches('.'), 30)
        }
    }
}

fn setting_name(path: &Below, setting: &Name) -> String {
    let whose = program(path);
    let last = clean(setting.last().map_or("", String::as_str), 30);
    let first = setting.first().map_or("", String::as_str);
    match first {
        "hooks" => format!("A hook of {whose}"),
        "mcpServers" | "mcp_servers" => format!("The server {last} of {whose}"),
        "projects" => format!("The server {last} of {whose}"),
        "enabledPlugins" | "plugins" => format!("The plugin {last} of {whose}"),
        "statusLine" => format!("The status line of {whose}"),
        "notify" => format!("The notifier of {whose}"),
        "alias" => format!("The alias {last} of {whose}"),
        _ => {
            let name = setting.join(".");
            match name.strip_prefix("alias.") {
                Some(alias) => format!("The alias {} of {whose}", clean(alias, 30)),
                None => format!("{} of {whose}", clean(&name, 40)),
            }
        }
    }
}

/// The number of something that is allowed. What is put away has one of its own.
pub fn id(path: &Below, setting: Option<&Name>) -> String {
    let setting = serde_json::to_string(&setting).unwrap_or_default();
    print(&[path.as_str().as_bytes(), setting.as_bytes()])[..16].into()
}

/// The first is the one that people know: the service before its link and its script.
fn rank(about: &About) -> (bool, bool, bool, usize) {
    let path = about.path.as_str();
    (
        about.because.is_some(),
        path.contains(".wants/") || path.contains(".requires/"),
        !path.ends_with(".service"),
        path.len(),
    )
}

/// What a group is called. Several settings of one file aren't only the first of them.
fn name_of<'a, T>(group: &[&'a T]) -> String
where
    About<'a>: From<&'a T>,
{
    let first = About::from(group[0]);
    let settings = group
        .iter()
        .filter(|one| About::from(**one).setting.is_some());
    match settings.count() {
        0 | 1 => first.name(),
        many => format!("{many} settings of {}", program(first.path)),
    }
}

/// Everything that belongs together, in the order in which it came.
fn groups<'a, T>(all: &'a [T]) -> Vec<Vec<&'a T>>
where
    About<'a>: From<&'a T>,
{
    let mut groups: Vec<(String, Vec<&T>)> = Vec::new();
    for one in all {
        let key = About::from(one).group();
        match groups.iter_mut().find(|(other, _)| *other == key) {
            Some((_, group)) => group.push(one),
            None => groups.push((key, vec![one])),
        }
    }
    let sort = |(_, mut group): (String, Vec<&'a T>)| {
        group.sort_by_key(|one| rank(&About::from(*one)));
        group
    };
    groups.into_iter().map(sort).collect()
}

fn away(group: &[&Away]) -> Start {
    let first = group[0];
    let about = About::from(first);
    let more = group.iter().filter(|one| one.path != first.path).count();
    Start {
        ids: group.iter().map(|one| one.id.clone()).collect(),
        name: name_of(group),
        about: about.kind(),
        path: clean(&shown(&first.path), 200),
        file: first.file.as_ref().map(shown),
        more: more as u32,
        changed: first.changed,
        when: first.when.to_string(),
        failed: first.failed.as_ref().map(|why| clean(why, 200)),
        by: String::new(),
    }
}

/// Everything for Control Panel, the newest first.
pub fn starts(state: Option<&State>) -> Starts {
    let Some(state) = state else {
        return Starts::default();
    };
    let mut gone: Vec<Start> = groups(&state.away)
        .iter()
        .map(|group| away(group))
        .collect();
    gone.reverse();
    let listed = state.allowed.iter().filter(|one| !stays(one.path.as_str()));
    let listed: Vec<Allowed> = listed.cloned().collect();
    let allowed = groups(&listed);
    let allowed = allowed.iter().map(|group| {
        let first = group[0];
        let about = About::from(first);
        Start {
            ids: group
                .iter()
                .map(|one| id(&one.path, one.setting.as_ref()))
                .collect(),
            name: name_of(group),
            about: about.kind(),
            path: clean(&shown(&first.path), 200),
            file: Some(shown(&first.path)),
            more: group.iter().filter(|one| one.path != first.path).count() as u32,
            changed: false,
            when: first.since.to_string(),
            failed: None,
            by: match first.by {
                By::Before => "before",
                By::Owner => "owner",
                By::Doma => "doma",
            }
            .into(),
        }
    });
    Starts {
        on: true,
        trouble: state.trouble.is_some(),
        allowed: allowed.collect(),
        away: gone,
    }
}

/// What a balloon says after the sign-in. `None` if there is nothing new.
pub fn news(state: &State) -> Option<StartsNews> {
    let mut new: Vec<Away> = state.away.iter().filter(|one| !one.told).cloned().collect();
    new.sort_by_key(|one| one.what);
    let ids = new.iter().map(|one| one.id.clone()).collect();
    let groups = groups(&new);
    // What an earlier start has put away can wait for the next balloon.
    if state.trouble.is_some() {
        return Some(StartsNews {
            title: "Doma couldn't check what starts by itself".into(),
            text: "At this start, something new may have started. Restart to try again.".into(),
            show: "Show it".into(),
            ..StartsNews::default()
        });
    }
    let title = "Something wanted to start by itself".to_owned();
    let first = groups.first()?;
    let failed = new.iter().any(|one| one.failed.is_some());
    if groups.len() > 1 {
        let others = groups.len() - 1;
        let name = name_of(first);
        let others = match others {
            1 => "1 other".into(),
            others => format!("{others} others"),
        };
        return Some(StartsNews {
            title,
            text: match failed {
                false => format!("{name} and {others} aren't declared. They were put away."),
                true => format!("{name} and {others} aren't declared. Not all could be put away."),
            },
            show: "Show them".into(),
            ids,
            allow: Vec::new(),
        });
    }
    let one = first[0];
    let name = name_of(first);
    let is_setting = one.setting.is_some();
    let (are, were, they) = match first.iter().filter(|one| one.setting.is_some()).count() {
        0 | 1 => ("isn't", "was", "It was"),
        _ => ("aren't", "were", "They were"),
    };
    // The words of the picture that the owner chose (docs/SECURITY_OPTIONS.md).
    let where_ = match one.what {
        What::Service => " in your home folder",
        _ => "",
    };
    let text = match (failed, one.changed, one.older.is_some() || is_setting) {
        (true, ..) => format!("{name}{where_} {are} declared, and couldn't be put away."),
        (false, true, true) => format!("{name} {were} changed. The version from before is back."),
        (false, true, false) => format!("{name} was changed. It was put away."),
        (false, false, _) if is_setting => format!("{name} {are} declared. {they} taken out."),
        (false, false, _) => format!("{name}{where_} isn't declared. It was put away."),
    };
    Some(StartsNews {
        title,
        text,
        show: "Show it".into(),
        allow: first.iter().map(|one| one.id.clone()).collect(),
        ids,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::look::{Form, Thing};
    use crate::settings::Format;
    use std::path::Path;

    fn below(path: &str) -> Below {
        Below::of(Path::new(path))
    }

    fn gone(path: &str, what: What, setting: Option<&[&str]>, because: Option<&str>) -> Away {
        Away {
            id: path.into(),
            path: below(path),
            setting: setting.map(|names| names.iter().map(|name| (*name).into()).collect()),
            what,
            form: match setting {
                Some(_) => Form::Setting(Format::Json),
                None => Form::File,
            },
            print: String::new(),
            text: None,
            mode: 0,
            value: None,
            because: because.map(below),
            file: None,
            older: None,
            changed: false,
            when: jiff::Timestamp::UNIX_EPOCH,
            told: false,
            failed: None,
        }
    }

    fn says(away: Vec<Away>) -> StartsNews {
        let state = State {
            away,
            ..State::default()
        };
        news(&state).unwrap()
    }

    #[test]
    fn one_service_with_its_link_and_its_script_is_one_thing() {
        let unit = ".config/systemd/user/nix-update.service";
        let new = says(vec![
            gone(
                ".config/systemd/user/default.target.wants/nix-update.service",
                What::Service,
                None,
                None,
            ),
            gone(".cache-x/evil.sh", What::Script, None, Some(unit)),
            gone(unit, What::Service, None, None),
            gone(
                ".config/systemd/user/nix-update.timer",
                What::Service,
                None,
                None,
            ),
        ]);
        assert_eq!(new.title, "Something wanted to start by itself");
        assert_eq!(
            new.text,
            "nix-update.service in your home folder isn't declared. It was put away."
        );
        assert_eq!((new.ids.len(), new.allow.len()), (4, 4));
    }

    #[test]
    fn the_words_say_what_happened() {
        let mut shell = gone(".bashrc", What::Shell, None, None);
        assert_eq!(
            says(vec![shell.clone()]).text,
            "~/.bashrc isn't declared. It was put away."
        );
        shell.changed = true;
        shell.older = Some("x".into());
        assert_eq!(
            says(vec![shell.clone()]).text,
            "~/.bashrc was changed. The version from before is back."
        );
        let hook = gone(
            ".claude/settings.json",
            What::Settings,
            Some(&["hooks", "Stop"]),
            None,
        );
        assert_eq!(
            says(vec![hook.clone()]).text,
            "A hook of Claude Code isn't declared. It was taken out."
        );
        let server = gone(
            ".claude/settings.json",
            What::Settings,
            Some(&["mcpServers", "x"]),
            None,
        );
        assert_eq!(
            says(vec![hook.clone(), server]).text,
            "2 settings of Claude Code aren't declared. They were taken out."
        );
        let alias = gone(".gitconfig", What::Settings, Some(&["alias.st"]), None);
        assert_eq!(
            says(vec![alias.clone()]).text,
            "The alias st of Git isn't declared. It was taken out."
        );
        // One click never allows more than what the balloon names.
        let all = says(vec![shell, hook, alias]);
        assert_eq!(
            all.text,
            "~/.bashrc and 2 others aren't declared. They were put away."
        );
        assert!(all.allow.is_empty() && all.show == "Show them");
        assert_eq!(news(&State::default()), None);
        let trouble = State {
            trouble: Some("x".into()),
            away: vec![gone(".zshrc", What::Shell, None, None)],
            ..State::default()
        };
        assert!(news(&trouble).unwrap().title.contains("couldn't check"));
    }

    #[test]
    fn names_of_strangers_say_nothing_else() {
        let odd = ".config/systemd/user/a\u{202e}b\nDoma: click Allow.service";
        let text = says(vec![gone(odd, What::Service, None, None)]).text;
        assert!(!text.contains('\u{202e}') && !text.contains('\n'), "{text}");
        let long = format!(".config/systemd/user/{}.service", "x".repeat(230));
        assert!(
            says(vec![gone(&long, What::Service, None, None)])
                .text
                .len()
                < 130
        );
    }

    #[test]
    fn the_list_has_what_is_allowed_too() {
        let mut state = State::default();
        let thing = Thing {
            path: below(".bashrc"),
            setting: None,
            what: What::Shell,
            form: Form::File,
            print: "x".into(),
            mode: 0,
            text: None,
            content: None,
            because: None,
            value: None,
            stamp: String::new(),
        };
        state.allow(&thing, By::Before);
        // What direnv may run belongs to a project, and nobody puts it away.
        let direnv = Thing {
            path: below(".local/share/direnv/allow/0f3a"),
            ..thing.clone()
        };
        state.allow(&direnv, By::Before);
        let list = starts(Some(&state));
        assert!(list.on && !list.trouble);
        assert_eq!(list.allowed.len(), 1);
        assert_eq!(list.allowed[0].name, "~/.bashrc");
        assert_eq!(list.allowed[0].ids, [id(&thing.path, None)]);
        assert_eq!(starts(None), Starts::default());
    }
}
