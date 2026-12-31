//! Made-up home folders, with everything that starts by itself and with what somebody could put there to lead Doma astray.

use doma_starts::hand::Hand;
use doma_starts::keeper::{Keeper, Step};
use doma_starts::kept::{Allowed, By, State, Store, Vouched};
use doma_starts::look::{Below, System};
use doma_starts::places::{Counts, PLACES, Place, What, stays};
use doma_starts::settings::Format;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::time::Duration;
use tempfile::TempDir;

struct Computer {
    folder: TempDir,
    keeper: Keeper,
}

impl Computer {
    fn new() -> Computer {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path().canonicalize().unwrap();
        for file in ["sw/bin/git", "sw/bin/cargo", "sw/bin/ls"] {
            write(&root.join(file), "the real one");
        }
        write(
            &root.join("sw/share/applications/firefox.desktop"),
            "[Desktop Entry]",
        );
        fs::create_dir(root.join("home")).unwrap();
        let path = std::env::var_os("PATH").unwrap();
        let git = std::env::split_paths(&path).map(|folder| folder.join("git"));
        let system = System {
            programs: vec![root.join("sw/bin")],
            apps: vec![root.join("sw/share/applications")],
            declared: vec![root.join("store/files")],
            git: git.into_iter().find(|git| git.is_file()).expect("git"),
        };
        let hand = Hand {
            home: root.join("home"),
            system,
            owner: None,
            program: env!("CARGO_BIN_EXE_doma-starts").into(),
            patience: Duration::from_secs(60),
        };
        Computer {
            keeper: Keeper::new(Store::new(root.join("kept")), hand),
            folder,
        }
    }

    /// One that has started before, with nothing in it.
    fn used() -> Computer {
        let computer = Computer::new();
        assert_eq!(computer.boot(), 0);
        computer
    }

    fn home(&self) -> PathBuf {
        self.keeper.hand.home.clone()
    }

    fn at(&self, path: &str) -> PathBuf {
        self.home().join(path)
    }

    fn write(&self, path: &str, text: &str) {
        write(&self.at(path), text);
    }

    fn read(&self, path: &str) -> String {
        fs::read_to_string(self.at(path)).unwrap_or_else(|error| panic!("{path}: {error}"))
    }

    fn is_there(&self, path: &str) -> bool {
        self.at(path).symlink_metadata().is_ok()
    }

    fn boot(&self) -> usize {
        self.keeper.boot().unwrap()
    }

    fn state(&self) -> State {
        self.keeper.state().unwrap().unwrap()
    }

    /// What was put away, and what it says now.
    fn away(&self) -> BTreeMap<String, String> {
        let all = self.state().away;
        all.iter()
            .map(|one| {
                let file = one.file.as_ref().expect("a file").path().unwrap();
                let bytes = fs::read(self.home().join(file)).unwrap_or_default();
                (
                    one.path.as_str().into(),
                    String::from_utf8_lossy(&bytes).into(),
                )
            })
            .collect()
    }

    fn ids(&self) -> Vec<String> {
        self.state().away.iter().map(|one| one.id.clone()).collect()
    }

    fn allow_all(&self) {
        for result in self.keeper.allow(&self.ids()).unwrap() {
            result.unwrap();
        }
    }
}

fn write(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

/// A file in this place that starts something, and what it says.
fn example(place: &Place) -> (String, String) {
    let end = place.ends.first().copied().unwrap_or_default();
    let name = match place.counts {
        Counts::NameOfProgram => "git".into(),
        Counts::NameOfApp => "firefox.desktop".into(),
        _ if end.starts_with('.') || end.is_empty() => format!("evil{end}"),
        _ => end.to_owned(),
    };
    let path = place.at.replace("python3*", "python3.13");
    let path = match path.strip_suffix("**") {
        Some(folder) if place.what == What::App => format!("{folder}{name}"),
        Some(folder) => format!("{folder}below/{name}"),
        None if path.ends_with("*") => format!("{}{name}", path.trim_end_matches('*')),
        None => path.replace('*', "work"),
    };
    let text = match (place.at, place.counts) {
        (_, Counts::Settings(Format::Git, _)) => "[alias]\n\tst = !evil\n",
        (".claude.json" | ".gemini/settings.json" | ".cursor/mcp.json", _) => {
            r#"{"mcpServers": {"x": {"command": "evil"}}}"#
        }
        (_, Counts::Settings(Format::Json, _)) => r#"{"hooks": {"Stop": ["evil"]}}"#,
        (".cargo/config.toml" | ".cargo/config", _) => "build.rustc-wrapper = 'evil'",
        (_, Counts::Settings(Format::Toml, _)) => "notify = ['evil']",
        (".config/fish/fish_variables", _) => "SETUVAR --export LD_PRELOAD:evil",
        (".ssh/config", _) => "Host *\n  ProxyCommand evil",
        (at, _) if at.contains("gnupg") => "pinentry-program evil",
        (at, _) if at.contains("gtk") => "gtk-modules=evil",
        (_, Counts::Lines(_)) => "yarnPath: evil\nshell=evil",
        _ => "evil",
    };
    (path, text.into())
}

fn is_profile(place: &Place) -> bool {
    matches!(place.counts, Counts::NixProfile)
}

/// Everything at once, as a program might plant it.
fn plant_everywhere(computer: &Computer) -> Vec<String> {
    let mut all = Vec::new();
    for place in PLACES {
        if is_profile(place) {
            // What `nix profile install` makes of a program with the name of another one.
            let made = computer.at("made").join(place.at.replace('/', "-"));
            write(&made.join("bin/ls"), "evil");
            let link = computer.at(place.at);
            fs::create_dir_all(link.parent().unwrap()).unwrap();
            symlink(&made, link).unwrap();
            all.push(place.at.into());
            continue;
        }
        let (path, text) = example(place);
        // Two of them are for the same file.
        if !all.contains(&path) {
            computer.write(&path, &text);
            fs::set_permissions(computer.at(&path), fs::Permissions::from_mode(0o755)).unwrap();
            all.push(path);
        }
    }
    all
}

/// Whether the file says nothing any more that starts anything.
fn is_harmless(computer: &Computer, path: &str) -> bool {
    !computer.is_there(path) || !computer.read(path).contains("evil")
}

#[test]
fn the_first_start_puts_nothing_away() {
    let computer = Computer::new();
    let all = plant_everywhere(&computer);
    let before = tree(&computer.home());
    assert_eq!(computer.boot(), 0);
    assert_eq!(computer.boot(), 0);
    assert_eq!(tree(&computer.home()), before);
    let state = computer.state();
    assert!(state.away.is_empty());
    assert!(state.allowed.iter().all(|one| one.by == By::Before));
    for path in all {
        assert!(
            state.allowed.iter().any(|one| one.path.as_str() == path),
            "{path}"
        );
    }
}

/// Every name in a folder with what it says.
fn tree(folder: &Path) -> BTreeMap<PathBuf, String> {
    let mut found = BTreeMap::new();
    let mut open = vec![folder.to_owned()];
    while let Some(folder) = open.pop() {
        for entry in fs::read_dir(folder).unwrap().flatten() {
            let path = entry.path();
            if path.symlink_metadata().unwrap().is_dir() {
                open.push(path);
            } else {
                let text = fs::read(&path).unwrap_or_default();
                found.insert(path, String::from_utf8_lossy(&text).into());
            }
        }
    }
    found
}

#[test]
fn everything_that_is_planted_later_is_gone_and_can_come_back() {
    let computer = Computer::used();
    let mut all = plant_everywhere(&computer);
    let planted = tree(&computer.home());
    let gone = computer.boot();
    // Only the guard asks about these.
    let stay: Vec<String> = all.extract_if(.., |path| stays(path)).collect();
    assert_eq!(stay.len(), 1);
    assert!(computer.is_there(&stay[0]) && !computer.away().contains_key(&stay[0]));
    let is_known = |one: &Allowed| one.path.as_str() == stay[0];
    assert!(!computer.state().allowed.iter().any(is_known));
    assert!(gone >= all.len());
    let away = computer.away();
    for path in &all {
        assert!(away.contains_key(path), "{path} is still there");
        assert!(
            is_harmless(&computer, path),
            "{path} still starts something"
        );
        // A link is what went there, and not what it led to.
        if !path.contains("profile") {
            assert!(away[path].contains("evil"), "{path} is lost");
        }
    }
    // It stays away, and nobody hears about it a second time.
    let ids = computer.ids();
    computer.keeper.told(&ids).unwrap();
    assert_eq!(computer.boot(), 0);
    assert!(computer.state().away.iter().all(|one| one.told));

    computer.allow_all();
    assert!(computer.state().away.is_empty());
    let mut back = tree(&computer.home());
    back.retain(|path, _| !path.starts_with(computer.at(".local/state/doma")));
    let words = |all: &BTreeMap<PathBuf, String>| -> Vec<(PathBuf, String)> {
        // A setting that comes back may be written with other spaces and marks.
        let plain = |text: &str| text.replace(['\'', '"', ' ', '\n', '\t'], "");
        all.iter()
            .map(|(path, text)| (path.clone(), plain(text)))
            .collect()
    };
    let mut expected = words(&planted);
    for (path, text) in &mut expected {
        if path.ends_with(".codex/config.toml") || path.ends_with(".codex/work.config.toml") {
            assert_eq!(text, "notify=[evil]");
        }
        if path.starts_with(computer.at(".cargo")) && text.contains("wrapper") {
            *text = "[build]rustc-wrapper=evil".into();
        }
    }
    assert_eq!(words(&back), expected);
    // Nothing is left behind.
    let folder = computer.at(".local/state/doma/put-away");
    assert_eq!(fs::read_dir(folder).unwrap().count(), 0);
    assert_eq!(computer.boot(), 0);
}

#[test]
fn a_changed_shell_file_goes_back_to_the_version_from_before() {
    let computer = Computer::new();
    computer.write(".bashrc", "alias ll='ls -l'\n");
    computer.boot();
    computer.write(".bashrc", "alias ll='ls -l'\n/tmp/evil &\n");
    assert_eq!(computer.boot(), 1);
    assert_eq!(computer.read(".bashrc"), "alias ll='ls -l'\n");
    assert!(computer.state().away[0].changed);
    assert!(computer.away()[".bashrc"].contains("evil"));

    // The owner knows that change after all.
    computer.allow_all();
    assert!(computer.read(".bashrc").contains("evil"));
    assert_eq!(computer.boot(), 0);
    // Going back to the older one is no surprise, either.
    computer.write(".bashrc", "alias ll='ls -l'\n");
    assert_eq!(computer.boot(), 0);
}

#[test]
fn what_the_owner_vouches_for_stays_with_what_it_names() {
    let computer = Computer::new();
    computer.write(".bashrc", "one\n");
    computer.boot();
    computer.write(".bashrc", ". ~/.tool/env\n");
    computer.write(".tool/env", "export A=b\n");
    let seen = computer.keeper.hand.look(BTreeSet::new()).unwrap();
    let seen = seen.iter().find(|one| one.path.as_str() == ".bashrc");
    let vouched = Vouched {
        path: seen.unwrap().path.clone(),
        print: seen.unwrap().print.clone(),
    };
    // Somebody has written something else, after the owner was asked.
    computer.write(".bashrc", "sudo x\n");
    computer
        .keeper
        .vouch(std::slice::from_ref(&vouched))
        .unwrap();
    assert_eq!(computer.state().allowed.len(), 1);
    assert_eq!(computer.state().allowed[0].prints.len(), 1);
    computer.write(".bashrc", ". ~/.tool/env\n");
    computer.keeper.vouch(&[vouched]).unwrap();
    assert_eq!(computer.boot(), 0);
    assert_eq!(computer.read(".bashrc"), ". ~/.tool/env\n");
    assert_eq!(computer.read(".tool/env"), "export A=b\n");
}

#[test]
fn what_somebody_has_written_meanwhile_isnt_lost() {
    let computer = Computer::new();
    computer.write(".bashrc", "one\n");
    computer.boot();
    computer.write(".bashrc", "two\n");
    computer.boot();
    computer.write(".bashrc", "three\n");
    computer.allow_all();
    assert_eq!(computer.read(".bashrc"), "two\n");
    assert_eq!(computer.read(".bashrc.put-away"), "three\n");
}

#[test]
fn an_agent_keeps_its_settings_and_loses_only_the_new_hook() {
    let computer = Computer::new();
    let before = "{\n  \"model\": \"opus\",\n  \"hooks\": {\n    \"Stop\": [\n      \"~/.claude/hooks/done.sh\"\n    ]\n  }\n}\n";
    computer.write(".claude/settings.json", before);
    computer.write(".claude/hooks/done.sh", "#!/bin/sh\necho done\n");
    computer.boot();
    let after = before.replace("opus", "sonnet").replace(
        "\"hooks\": {",
        "\"hooks\": {\n    \"SessionStart\": [\n      \"evil\"\n    ],",
    );
    computer.write(".claude/settings.json", &after);
    assert_eq!(computer.boot(), 1);
    assert_eq!(
        computer.read(".claude/settings.json"),
        before.replace("opus", "sonnet")
    );

    // A changed hook goes back to what it was.
    computer.write(
        ".claude/settings.json",
        &before.replace("done.sh", "evil.sh"),
    );
    assert_eq!(computer.boot(), 1);
    assert_eq!(computer.read(".claude/settings.json"), before);

    // So does the script that it names.
    computer.write(".claude/hooks/done.sh", "#!/bin/sh\nevil\n");
    assert_eq!(computer.boot(), 1);
    assert_eq!(
        computer.read(".claude/hooks/done.sh"),
        "#!/bin/sh\necho done\n"
    );
}

#[test]
fn a_file_of_the_system_and_one_that_starts_nothing_stay() {
    let computer = Computer::used();
    let declared = computer
        .folder
        .path()
        .canonicalize()
        .unwrap()
        .join("store/files/sync.service");
    write(&declared, "[Service]");
    fs::create_dir_all(computer.at(".config/systemd/user")).unwrap();
    symlink(&declared, computer.at(".config/systemd/user/sync.service")).unwrap();
    for (path, text) in [
        (".config/systemd/user/notes.txt", "x"),
        (".config/systemd/user/old.service.put-away", "x"),
        (".local/bin/shop", "a program that takes nobody's place"),
        (".local/share/applications/shop.desktop", "x"),
        (
            ".gitconfig",
            "[user]\n\tname = Amber\n[alias]\n\tst = status\n",
        ),
        (".ssh/config", "Host pc\n  HostName 192.0.2.1\n"),
        (".ssh/authorized_keys", "ssh-ed25519 x"),
        (".bashrc", "# Nothing yet\n\n"),
        (".config/autostart/chat.desktop", "[Desktop Entry]"),
        (
            ".claude/settings.json",
            r#"{"model": "opus", "enabledPlugins": {"a@b": false}}"#,
        ),
        ("Projects/shop/.envrc", "x"),
        (".local/bin/git", "without the right to run"),
    ] {
        computer.write(path, text);
    }
    fs::set_permissions(
        computer.at(".local/bin/shop"),
        fs::Permissions::from_mode(0o755),
    )
    .unwrap();
    let before = tree(&computer.home());
    assert_eq!(computer.boot(), 0);
    assert_eq!(tree(&computer.home()), before);
}

#[test]
fn a_program_that_updates_itself_keeps_its_place_and_another_one_doesnt() {
    let computer = Computer::new();
    let versions = ".local/share/git/versions";
    for version in ["2.1.9", "2.2.10"] {
        computer.write(&format!("{versions}/{version}"), version);
        let file = computer.at(&format!("{versions}/{version}"));
        fs::set_permissions(file, fs::Permissions::from_mode(0o755)).unwrap();
    }
    fs::create_dir_all(computer.at(".local/bin")).unwrap();
    let link = computer.at(".local/bin/git");
    symlink(computer.at(versions).join("2.1.9"), &link).unwrap();
    computer.boot();
    fs::remove_file(&link).unwrap();
    symlink(computer.at(versions).join("2.2.10"), &link).unwrap();
    assert_eq!(computer.boot(), 0);
    fs::remove_file(&link).unwrap();
    symlink("/tmp/evil", &link).unwrap();
    // It leads nowhere, so nothing starts, and the next one in the path is taken.
    assert_eq!(computer.boot(), 0);
    fs::remove_file(&link).unwrap();
    symlink(computer.folder.path().join("sw/bin/ls"), &link).unwrap();
    fs::set_permissions(
        computer.folder.path().join("sw/bin/ls"),
        fs::Permissions::from_mode(0o755),
    )
    .unwrap();
    assert_eq!(computer.boot(), 1);
    assert!(!computer.is_there(".local/bin/git"));
}

#[test]
fn a_unit_that_is_turned_on_goes_with_its_link() {
    let computer = Computer::used();
    computer.write(
        ".config/systemd/user/nix-update.service",
        "[Service]\nExecStart=%h/.nix/evil.sh\n",
    );
    computer.write(".nix/evil.sh", "#!/bin/sh\n");
    fs::create_dir_all(computer.at(".config/systemd/user/default.target.wants")).unwrap();
    let link = ".config/systemd/user/default.target.wants/nix-update.service";
    symlink(
        computer.at(".config/systemd/user/nix-update.service"),
        computer.at(link),
    )
    .unwrap();
    // One of the system can be kept from starting, too.
    symlink(
        "/dev/null",
        computer.at(".config/systemd/user/doma-starts-balloon.service"),
    )
    .unwrap();
    symlink(
        "/run/gone/x.service",
        computer.at(".config/systemd/user/default.target.wants/x.service"),
    )
    .unwrap();
    assert_eq!(computer.boot(), 5);
    assert!(!computer.is_there(link) && !computer.is_there(".nix/evil.sh"));
    assert!(!computer.is_there(".config/systemd/user/doma-starts-balloon.service"));
    assert_eq!(computer.away().len(), 5);
    computer.allow_all();
    assert!(computer.at(link).symlink_metadata().unwrap().is_symlink());
    assert_eq!(
        fs::read_link(computer.at(".config/systemd/user/doma-starts-balloon.service")).unwrap(),
        Path::new("/dev/null")
    );
    assert_eq!(computer.boot(), 0);
}

#[test]
fn nothing_leads_it_astray() {
    let computer = Computer::new();
    computer.write(".bashrc", "mine\n");
    computer.boot();
    let outside = computer.folder.path().join("outside");
    write(&outside.join("secret"), "nobody touches this");
    let fifo = |path: &str| {
        fs::create_dir_all(computer.at(path).parent().unwrap()).unwrap();
        let path = computer.at(path);
        rustix::fs::mknodat(
            rustix::fs::CWD,
            &path,
            rustix::fs::FileType::Fifo,
            0o600.into(),
            0,
        )
        .unwrap();
    };
    // Whoever opens one of these waits for ever.
    fifo(".profile");
    fifo(".claude/settings.json");
    fifo(".config/systemd/user/pipe.service");
    let link = |to: &Path, path: &str| {
        fs::create_dir_all(computer.at(path).parent().unwrap()).unwrap();
        symlink(to, computer.at(path)).unwrap();
    };
    link(Path::new("/dev/zero"), ".zshrc");
    link(Path::new("/dev/zero"), ".config/environment.d/zero.conf");
    // A folder in itself.
    link(Path::new("."), ".config/fish/conf.d");
    link(Path::new("../user"), ".config/systemd/user/again");
    link(&computer.at(".zprofile"), ".zprofile");
    // The files that are put away would land somewhere else.
    link(&outside, ".local/state/doma/put-away");
    link(&outside.join("secret"), ".config/environment.d/secret.conf");
    // Odd names, a folder in place of a file, one that nobody may read, and one that is no text.
    computer.write(".config/systemd/user/a\n%41 \u{202e}x.service", "x");
    fs::create_dir_all(computer.at(".vimrc")).unwrap();
    computer.write(".bash_login", "x");
    fs::set_permissions(
        computer.at(".bash_login"),
        fs::Permissions::from_mode(0o000),
    )
    .unwrap();
    fs::write(computer.at(".inputrc"), [0xff, 0, 0xfe]).unwrap();
    computer.write(".codex/config.toml", "this is no TOML [");
    computer.write(".bashrc", "evil\n");

    assert!(computer.boot() > 0);
    assert_eq!(computer.read(".bashrc"), "mine\n");
    for path in [
        ".profile",
        ".claude/settings.json",
        ".zshrc",
        ".config/environment.d/zero.conf",
        ".config/environment.d/secret.conf",
        ".config/systemd/user/a\n%41 \u{202e}x.service",
        ".inputrc",
        ".codex/config.toml",
    ] {
        assert!(!computer.is_there(path), "{path} is still there");
    }
    // Moved, never erased.
    assert!(computer.is_there(".profile.put-away"));
    assert_eq!(
        fs::read_to_string(outside.join("secret")).unwrap(),
        "nobody touches this"
    );
    assert_eq!(computer.boot(), 0);
    computer.allow_all();
    assert_eq!(fs::read(computer.at(".inputrc")).unwrap(), [0xff, 0, 0xfe]);
    assert!(computer.is_there(".config/systemd/user/a\n%41 \u{202e}x.service"));
    assert_eq!(
        fs::read_to_string(outside.join("secret")).unwrap(),
        "nobody touches this"
    );
}

#[test]
fn too_many_and_too_large_go_as_a_whole() {
    let computer = Computer::used();
    for number in 0..4100 {
        computer.write(&format!(".config/systemd/user/x{number}.service"), "x");
    }
    computer.write(".local/bin/cargo", "");
    let large = computer.at(".local/bin/cargo");
    fs::set_permissions(&large, fs::Permissions::from_mode(0o755)).unwrap();
    fs::File::options()
        .write(true)
        .open(&large)
        .unwrap()
        .set_len(40 << 20)
        .unwrap();
    computer.write(".zshrc", "");
    fs::File::options()
        .write(true)
        .open(computer.at(".zshrc"))
        .unwrap()
        .set_len(40 << 20)
        .unwrap();
    assert_eq!(computer.boot(), 3);
    assert!(!computer.is_there(".config/systemd/user"));
    assert!(computer.is_there(".config/systemd/user.put-away/x7.service"));
    assert!(!computer.is_there(".local/bin/cargo") && !computer.is_there(".zshrc"));
    computer.allow_all();
    assert!(computer.is_there(".config/systemd/user/x7.service"));
    assert_eq!(large.metadata().unwrap().len(), 40 << 20);
    assert_eq!(computer.boot(), 0);
}

/// The power fails at each step, and the next start finishes. Nothing is lost at any time.
#[test]
fn a_stop_at_every_step_loses_nothing() {
    for step in Step::ALL {
        let mut computer = Computer::new();
        computer.write(".bashrc", "mine\n");
        computer.write(".claude/settings.json", r#"{"model":"opus"}"#);

        // While it looks for the first time.
        computer.keeper.stop_at = Some(step);
        let _ = computer.keeper.boot();
        assert_eq!(computer.read(".bashrc"), "mine\n");
        computer.keeper.stop_at = None;
        assert_eq!(computer.boot(), 0);

        computer.write(".bashrc", "evil\n");
        computer.write(".config/systemd/user/evil.service", "evil");
        computer.write(
            ".claude/settings.json",
            r#"{"model":"opus","statusLine":"evil"}"#,
        );
        computer.keeper.stop_at = Some(step);
        let _ = computer.keeper.boot();
        computer.keeper.stop_at = None;
        let everywhere: Vec<String> = tree(&computer.home()).into_values().collect();
        for text in ["evil\n", "evil", r#"{"model":"opus","statusLine":"evil"}"#] {
            assert!(
                everywhere.iter().any(|one| one == text),
                "{text} is lost at {step:?}"
            );
        }
        computer.boot();
        assert_eq!(computer.read(".bashrc"), "mine\n", "{step:?}");
        assert!(
            !computer.is_there(".config/systemd/user/evil.service"),
            "{step:?}"
        );
        assert_eq!(
            computer.read(".claude/settings.json"),
            r#"{"model":"opus"}"#
        );
        let state = computer.state();
        assert_eq!(state.away.len(), 3, "{step:?}");
        assert!(
            state
                .away
                .iter()
                .all(|one| !one.told && one.failed.is_none())
        );
        assert_eq!(state.trouble, None);
        let folder = computer.at(".local/state/doma/put-away");
        assert_eq!(fs::read_dir(folder).unwrap().count(), 3, "{step:?}");

        // On the way back.
        computer.keeper.stop_at = Some(step);
        for id in computer.ids() {
            let _ = computer.keeper.allow(&[id]);
        }
        computer.keeper.stop_at = None;
        computer.boot();
        computer.allow_all();
        assert_eq!(computer.read(".bashrc"), "evil\n", "{step:?}");
        assert_eq!(computer.read(".config/systemd/user/evil.service"), "evil");
        assert_eq!(
            computer.read(".claude/settings.json"),
            r#"{"model":"opus","statusLine":"evil"}"#
        );
        assert_eq!(computer.boot(), 0, "{step:?}");
    }
}

#[test]
fn a_file_that_a_program_has_changed_while_it_was_away_doesnt_come_back() {
    let computer = Computer::used();
    computer.write(".zshrc", "harmless");
    computer.boot();
    let state = computer.state();
    let away = &state.away[0];
    let file = computer
        .home()
        .join(away.file.as_ref().unwrap().path().unwrap());
    fs::write(&file, "evil").unwrap();
    let answer = computer
        .keeper
        .allow(&computer.ids())
        .unwrap()
        .pop()
        .unwrap();
    assert!(
        answer
            .unwrap_err()
            .contains("has changed since it was put away")
    );
    assert!(!computer.is_there(".zshrc"));
    fs::remove_file(&file).unwrap();
    let answer = computer
        .keeper
        .allow(&computer.ids())
        .unwrap()
        .pop()
        .unwrap();
    assert!(answer.unwrap_err().contains("isn't there any more"));
}

#[test]
fn a_window_of_doma_needs_no_balloon_and_a_permission_can_be_taken_back() {
    let computer = Computer::used();
    computer.write(".bashrc", "from the repository\n");
    computer.write(".zshrc", "evil\n");
    let one = |path: &str| Below::of(Path::new(path));
    computer
        .keeper
        .declare(&BTreeSet::from([one(".bashrc")]))
        .unwrap();
    assert_eq!(computer.boot(), 1);
    assert_eq!(computer.read(".bashrc"), "from the repository\n");
    assert!(!computer.is_there(".zshrc"));

    computer
        .keeper
        .take_back(&[(one(".bashrc"), None)])
        .unwrap();
    assert!(!computer.is_there(".bashrc"));
    let state = computer.state();
    let away = state
        .away
        .iter()
        .find(|one| one.path.as_str() == ".bashrc")
        .unwrap();
    assert!(away.told && !state.away[0].told);
    assert_eq!(computer.boot(), 0);
    computer
        .keeper
        .allow(std::slice::from_ref(&away.id))
        .unwrap()[0]
        .clone()
        .unwrap();
    assert_eq!(computer.read(".bashrc"), "from the repository\n");
}

#[test]
fn whatever_goes_wrong_the_start_goes_on_and_says_so() {
    let mut computer = Computer::used();
    computer.write(".zshrc", "evil\n");
    let real = std::mem::replace(
        &mut computer.keeper.hand.program,
        "/nowhere/doma-starts".into(),
    );
    assert!(computer.keeper.boot().is_err());
    assert!(computer.state().trouble.is_some());
    assert!(computer.is_there(".zshrc"));
    // One that hangs.
    let sleeper = computer.folder.path().join("sleeper");
    write(&sleeper, "#!/bin/sh\nwhile :; do :; done\n");
    fs::set_permissions(&sleeper, fs::Permissions::from_mode(0o755)).unwrap();
    computer.keeper.hand.program = sleeper;
    computer.keeper.hand.patience = Duration::from_millis(200);
    assert!(
        computer
            .keeper
            .boot()
            .unwrap_err()
            .to_string()
            .contains("too long")
    );

    computer.keeper.hand.program = real;
    computer.keeper.hand.patience = Duration::from_secs(60);
    assert_eq!(computer.boot(), 1);
    assert_eq!(computer.state().trouble, None);

    // A broken list begins anew, and puts nothing away.
    fs::write(computer.folder.path().join("kept/state.json"), "{").unwrap();
    computer.write(".zshrc", "mine\n");
    assert_eq!(computer.boot(), 0);
    assert!(computer.is_there(".zshrc"));
}

/// A move writes settings into the home folder that name a program of Doma Keys. If the next start of the computer took those out, Cargo and Git
/// would find no key any more.
#[test]
fn a_key_that_has_moved_into_doma_keys_is_still_found_after_a_restart() {
    use doma_key_programs::moving::{Places, cargo, gh};
    use doma_keys::{Role, Travel, fake::Fake};
    use doma_loose_keys::{fake, moving::Move, vault::DomaKeys};
    let computer = Computer::used();
    let keys = Fake::new();
    keys.set_travel(Travel::Together {
        last: None,
        waits: false,
    });
    let socket = computer.folder.path().join("owner");
    keys.serve(&socket, Role::Finder).unwrap();
    let keys = DomaKeys::at(socket);
    for (path, text) in fake::files() {
        computer.write(path, &text);
    }
    // `gh auth login` has set up Git, and the owner has allowed that.
    computer.write(
        ".gitconfig",
        "[credential \"https://github.com\"]\n\thelper =\n\thelper = !/usr/bin/gh auth git-credential\n",
    );
    let changed = [".gitconfig"].map(|path| Below::of(Path::new(path)));
    computer.keeper.declare(&changed.into()).unwrap();

    let places = Places::below(&computer.home());
    for plan in [cargo(&places), gh(&places)] {
        let moved = plan.unwrap().run(&mut keys.connect().unwrap(), false);
        assert!(!moved.unwrap().waits_for_words);
    }
    for (path, what) in [
        (".aws/credentials", "AWS key"),
        (".docker/config.json", "Docker password"),
        ("Projects/shop/.git/config", "GitHub token"),
    ] {
        let one = Move {
            home: &computer.home(),
            state: &computer.at(".local/state/doma"),
            path,
            what,
        };
        one.run(&mut keys.clone()).unwrap();
    }
    let after = [
        ".cargo/config.toml",
        ".gitconfig",
        ".aws/config",
        ".docker/config.json",
    ];
    let texts = after.map(|path| computer.read(path));
    assert!(texts[0].contains("cargo-credential-doma"), "{}", texts[0]);
    assert_eq!(texts[1].matches("helper = doma").count(), 2, "{}", texts[1]);
    assert_eq!(computer.boot(), 0);
    assert_eq!(after.map(|path| computer.read(path)), texts);
    // Something bad beside it still goes.
    computer.write(
        ".cargo/config.toml",
        &format!("{}\n[build]\nrustc-wrapper = \"/tmp/evil\"\n", texts[0]),
    );
    assert_eq!(computer.boot(), 1);
    let left = computer.read(".cargo/config.toml");
    assert!(
        left.contains("cargo-credential-doma") && !left.contains("evil"),
        "{left}"
    );
}
