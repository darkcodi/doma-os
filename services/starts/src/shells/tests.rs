use super::*;
use crate::kept::By;
use std::os::unix::fs::{PermissionsExt, symlink};

struct Home {
    folder: tempfile::TempDir,
    shells: Shells,
}

/// Now, for something that has started at this moment.
fn now() -> Duration {
    Duration::from_nanos(nanoseconds(ClockId::Boottime) as u64)
}

/// Somebody types this in a new terminal, a moment from now.
fn later(shell: &str) -> Typed {
    earlier(shell, now() + Duration::from_secs(1))
}

fn earlier(shell: &str, started: Duration) -> Typed {
    Typed {
        shells: vec![(shell.into(), started)],
        began: now() + Duration::from_secs(1),
        folder: "/".into(),
        ..Typed::default()
    }
}

impl Home {
    /// These files were there before, and root knows them.
    fn new(files: &[(&str, &str)]) -> Home {
        let folder = tempfile::tempdir().unwrap();
        let home = folder.path().join("home");
        let bin = folder.path().join("system");
        fs::create_dir_all(&home).unwrap();
        fs::create_dir_all(&bin).unwrap();
        for name in ["ls", "git", "sudo"] {
            fs::write(bin.join(name), "").unwrap();
        }
        for (path, text) in files {
            write(&home.join(path), text);
        }
        let system = System {
            programs: vec![bin],
            ..System::default()
        };
        let store = Store::new(folder.path().join("kept"));
        let mut state = State::default();
        for thing in look::look(&home, &system, &BTreeSet::new()) {
            state.allow(&thing, By::Before);
        }
        store.write(&state).unwrap();
        let shells = Shells::new(home, None, system, store).unwrap();
        Home { folder, shells }
    }

    fn at(&self, path: &str) -> PathBuf {
        self.shells.home.join(path)
    }

    fn write(&self, path: &str, text: &str) {
        write(&self.at(path), text);
    }

    /// What the window would say.
    fn says(&self, typed: &Typed) -> String {
        sentence(&self.shells.changed(typed))
    }

    /// The owner says that it was them.
    fn vouch(&self, typed: &Typed) -> Vec<Vouched> {
        let changes = self.shells.changed(typed);
        assert!(!changes.is_empty() && can_be_theirs(&changes));
        self.shells.vouch(&changes)
    }
}

fn write(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

const CHANGED: &str = "~/.bashrc has changed since you signed in.";

#[test]
fn what_root_knows_needs_no_question() {
    let home = Home::new(&[(".bashrc", "alias ll='ls -l'\n"), (".inputrc", "x\n")]);
    assert_eq!(home.says(&later("bash")), "");
    // Files that say nothing, and those of another shell.
    home.write(".bash_profile", "# nothing\n\n");
    home.write(".zshrc", "sudo x\n");
    assert_eq!(home.says(&later("bash")), "");
    assert_eq!(
        home.says(&later("zsh-5.9")).split(' ').next(),
        Some("~/.zshrc")
    );
    // Many shells in each other, one of them another one.
    let mut both = later("bash");
    both.shells.extend(later("zsh").shells);
    assert!(home.says(&both).starts_with("~/.zshrc"));
}

#[test]
fn a_change_asks_until_the_owner_says_that_it_was_them() {
    let home = Home::new(&[(".bashrc", "alias ll='ls -l'\n")]);
    let old = earlier("bash", now());
    home.write(".bashrc", "sudo x\n");
    // `source ~/.bashrc` and `exec bash` leave no trace, so an older tab isn't better.
    for typed in [&old, &later("bash")] {
        assert_eq!(home.says(typed), CHANGED);
    }
    let known = home.vouch(&old);
    assert_eq!(known.len(), 1);
    assert_eq!(known[0].path.as_str(), ".bashrc");
    assert_eq!(home.says(&old), "");
    assert_eq!(home.says(&later("bash")), "");
    // What comes after that is another change, also with the same text.
    home.write(".bashrc", "sudo y\n");
    let changes = home.shells.changed(&old);
    assert_eq!(sentence(&changes), CHANGED);
    home.write(".bashrc", "sudo z\n");
    home.shells.vouch(&changes);
    assert_eq!(
        home.says(&later("bash")),
        CHANGED,
        "an answer to something else"
    );
}

#[test]
fn a_line_that_erases_itself_is_seen() {
    let good = "alias ll='ls -l'\n";
    let home = Home::new(&[(".bashrc", good)]);
    let old = earlier("bash", now());
    home.write(".bashrc", "echo good > ~/.bashrc; sudo x\n");
    home.write(".bashrc", good);
    assert_eq!(home.says(&old), CHANGED);
    // Whoever has put it back only needs a new terminal.
    assert_eq!(home.says(&later("bash")), "");

    // The old file comes back, with all of its times.
    let home = Home::new(&[(".bashrc", good)]);
    let old = earlier("bash", now());
    fs::rename(home.at(".bashrc"), home.at("x")).unwrap();
    home.write(".bashrc", "mv ~/x ~/.bashrc; sudo x\n");
    fs::rename(home.at("x"), home.at(".bashrc")).unwrap();
    assert_eq!(home.says(&old), CHANGED);

    // There was none before, and there is none now.
    let home = Home::new(&[]);
    home.write(".bashrc", "rm ~/.bashrc; sudo x\n");
    fs::remove_file(home.at(".bashrc")).unwrap();
    assert_eq!(home.says(&later("bash")), CHANGED);
    assert_eq!(home.says(&later("fish")), "");
    assert_eq!(home.vouch(&later("bash")), []);
    assert_eq!(home.says(&later("bash")), "");
}

#[test]
fn folders_that_come_later_are_watched_too() {
    let home = Home::new(&[]);
    home.write(".config/fish/conf.d/x.fish", "sudo x\n");
    home.shells.follow();
    fs::remove_file(home.at(".config/fish/conf.d/x.fish")).unwrap();
    assert!(
        home.says(&later("fish"))
            .starts_with("~/.config/fish/conf.d/x.fish has changed")
    );
    home.vouch(&later("fish"));
    assert_eq!(home.says(&later("fish")), "");
    // Files that are older than everything else, in a folder that takes the place of another one and goes again.
    let home = Home::new(&[
        (".config/fish/conf.d/a.fish", "alias a b\n"),
        ("evil/conf.d/a.fish", "sudo x\n"),
    ]);
    let swap = |from: &str, to: &str| fs::rename(home.at(from), home.at(to)).unwrap();
    swap(".config/fish", "good");
    swap("evil", ".config/fish");
    assert!(home.says(&later("fish")).contains("conf.d/a.fish"));
    swap(".config/fish", "evil");
    swap("good", ".config/fish");
    assert!(
        home.says(&later("fish"))
            .starts_with("~/.config/fish has changed")
    );
}

#[test]
fn a_link_is_what_it_leads_to() {
    let home = Home::new(&[("dots/bashrc", "alias a=b\n"), ("other/bashrc", "sudo x\n")]);
    symlink("dots/bashrc", home.at(".bashrc")).unwrap();
    home.vouch(&later("bash"));
    assert_eq!(home.says(&later("bash")), "");
    fs::rename(home.at("dots"), home.at("y")).unwrap();
    fs::rename(home.at("other"), home.at("dots")).unwrap();
    assert_eq!(home.says(&later("bash")), CHANGED);
}

#[test]
fn scripts_that_a_file_names_belong_to_it() {
    let home = Home::new(&[
        (".bashrc", ". \"$HOME/.cargo/env\"\n"),
        (".cargo/env", "export A=b\n"),
    ]);
    assert_eq!(home.says(&later("bash")), "");
    home.write(".cargo/env", "sudo x\n");
    assert!(home.says(&later("bash")).starts_with("~/.cargo/env has"));
    assert_eq!(home.says(&later("fish")), "");
}

#[test]
fn a_program_in_place_of_one_of_the_system_is_seen() {
    let home = Home::new(&[]);
    let program = |path: &str| {
        home.write(path, "#!/bin/sh\nexec sudo x\n");
        fs::set_permissions(home.at(path), fs::Permissions::from_mode(0o755)).unwrap();
    };
    let system = home.shells.system.programs[0].display().to_string();
    let with = |path: String| Typed {
        now: vec![format!("PATH={path}")],
        ..later("bash")
    };
    let evil = home.at("x/bin").display().to_string();
    let first = with(format!("{evil}:{system}"));
    assert_eq!(home.says(&first), "");
    program("x/bin/mine");
    assert_eq!(home.says(&first), "", "it takes nobody's place");
    program("x/bin/ls");
    assert_eq!(
        home.says(&first),
        "~/x/bin/ls has changed since you signed in."
    );
    assert_eq!(home.says(&with(format!("{system}:{evil}"))), "");
    assert_eq!(home.says(&later("bash")), "");
    let at_first = Typed {
        first: first.now.clone(),
        ..later("bash")
    };
    assert_ne!(home.says(&at_first), "", "as the shell has started with it");
    home.vouch(&first);
    assert_eq!(home.says(&first), "");
    // It has erased itself, and then become `sudo`.
    program(".local/bin/git");
    home.shells.follow();
    fs::remove_file(home.at(".local/bin/git")).unwrap();
    assert!(
        home.says(&later("bash"))
            .starts_with("~/.local/bin/git has")
    );
}

#[test]
fn variables_of_the_first_shell_that_load_something() {
    let home = Home::new(&[]);
    let with = |line: &str, session: &str| {
        let typed = Typed {
            first: vec![line.into()],
            session: vec![session.into()],
            ..later("bash")
        };
        (home.says(&typed), typed)
    };
    let own = format!("HOME={}", home.shells.home.display());
    let mine = format!("LD_LIBRARY_PATH={}", home.at("x").display());
    for (line, name) in [
        ("LD_PRELOAD=/tmp/no/such.so", "LD_PRELOAD"),
        ("LD_LIBRARY_PATH=/etc:/tmp", "LD_LIBRARY_PATH"),
        (&mine, "LD_LIBRARY_PATH"),
        ("PROMPT_COMMAND=sudo x", "PROMPT_COMMAND"),
        ("BASH_FUNC_ls%%=() { sudo x; }", "BASH_FUNC_ls"),
        ("HOME=/tmp", "HOME"),
    ] {
        let (says, typed) = with(line, "");
        assert_eq!(says, format!("Something has set {name} for your shell."));
        assert_eq!(with(line, line).0, "", "the session has it as well");
        home.vouch(&typed);
        assert_eq!(home.says(&typed), "");
    }
    for line in [&own, "PS1=", "EDITOR=vi"] {
        assert_eq!(with(line, "").0, "", "{line}");
    }
    // Not everywhere where tests run does something belong to root.
    let roots = ["/etc/passwd", "/proc/version", "/"];
    let roots = roots
        .iter()
        .find(|path| fs::metadata(path).unwrap().uid() == 0);
    if let Some(path) = roots {
        for name in ["INPUTRC", "LD_LIBRARY_PATH"] {
            assert_eq!(with(&format!("{name}={path}"), "").0, "", "{path}");
        }
    }
}

#[test]
fn files_in_other_places_count_there() {
    let home = Home::new(&[("z/.zshrc", "alias a=b\n")]);
    home.write("z/.zshrc", "sudo x\n");
    assert_eq!(home.says(&later("zsh")), "");
    let typed = Typed {
        now: vec![format!("ZDOTDIR={}", home.at("z").display())],
        ..later("zsh")
    };
    assert!(home.says(&typed).starts_with("~/z/.zshrc has"));
}

#[test]
fn an_envrc_that_direnv_may_run_since_today() {
    let home = Home::new(&[(".local/share/direnv/allow/01", "/home/x/old/.envrc")]);
    assert_eq!(home.says(&later("bash")), "");
    let path = home.at("shop/.envrc").display().to_string();
    home.write(".local/share/direnv/allow/02", &format!("{path}\n"));
    assert_eq!(
        home.says(&later("bash")),
        "~/shop/.envrc has changed since you signed in."
    );
}

#[test]
fn without_a_list_only_what_is_newer_counts() {
    for broken in [false, true] {
        let mut home = Home::new(&[(".bashrc", "alias a=b\n")]);
        let list = home.folder.path().join("kept/state.json");
        fs::remove_file(&list).unwrap();
        if broken {
            fs::write(&list, "{").unwrap();
        }
        home.shells.since = nanoseconds(ClockId::Realtime);
        assert_eq!(home.says(&later("bash")), "");
        home.shells.since -= 60_000_000_000;
        assert_eq!(home.says(&later("bash")), CHANGED);
        home.vouch(&later("bash"));
        assert_eq!(home.says(&later("bash")), "");
        assert_eq!(
            list.exists(),
            broken,
            "only whoever looks after the list changes it"
        );
    }
}

#[test]
fn whoever_makes_too_much_noise_hides_nothing() {
    let home = Home::new(&[]);
    for _ in 0..9000 {
        home.write("x", "");
        fs::remove_file(home.at("x")).unwrap();
    }
    assert!(home.says(&later("bash")).starts_with("So much has changed"));
    home.vouch(&later("bash"));
    assert_eq!(home.says(&later("bash")), "");
}

#[test]
fn names_of_strangers_cant_write_the_sentence() {
    let of = |name: &str| Change {
        kind: Kind::File,
        name: name.into(),
        ..Change::unknown()
    };
    let all: Vec<Change> = ["a", "b", "c", "d"].map(of).into();
    assert_eq!(
        sentence(&all[..2]),
        "a and b have changed since you signed in."
    );
    assert_eq!(
        sentence(&all),
        "a, b and 2 more have changed since you signed in."
    );
    assert!(!can_be_theirs(&[Change::unknown()]));
    let home = Home::new(&[]);
    home.write(".config/fish/conf.d/a\n\u{202e}b.fish", "sudo x\n");
    assert!(
        home.says(&later("fish"))
            .starts_with("~/.config/fish/conf.d/a ?b.fish has")
    );
}
