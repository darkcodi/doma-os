//! Clicks and keys through Protected files, with a guard that exists only here.

use super::tests::Screen;
use crate::pages::protected::ReadApps;
use crate::testing::Fake;
use doma_guard::files::{Program, Rules, Seen, Step};
use doma_protected_windows::{Apps, address_of_new};
use doma_taskbar::installed::Places;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::Arc;

const PAGE: &str = "doma:settings/protected-files";
const LIST: &str = "settings.protected-files.list";
const WHO: &str = "settings.protected-files.who";
const OK: &str = "protected.pick.ok";

/// The programs of a computer with a few apps.
pub fn apps(home: &Path) -> ReadApps {
    let home = home.to_owned();
    Arc::new(move || {
        let bin = home.join("bin");
        let entries = home.join("share/applications");
        fs::create_dir_all(&bin).unwrap();
        fs::create_dir_all(&entries).unwrap();
        for (id, name) in [
            ("gimp", "GIMP"),
            ("krita", "Krita"),
            ("libreoffice", "LibreOffice"),
            ("restic", ""),
            ("bash", ""),
        ] {
            let program = bin.join(id);
            fs::write(&program, "#!/bin/sh\n").unwrap();
            fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
            let entry = format!(
                "[Desktop Entry]\nType=Application\nName={name}\nIcon={id}\nExec={}\n",
                program.display()
            );
            if !name.is_empty() {
                fs::write(entries.join(format!("{id}.desktop")), entry).unwrap();
            }
        }
        let places = Places::from_environment(|name| match name {
            "XDG_DATA_HOME" => Some(home.join("share").into()),
            "XDG_DATA_DIRS" => Some(home.join("nothing").into()),
            _ => None,
        });
        Apps::read(places, home.clone(), vec![bin])
    })
}

fn open(place: &str) -> Screen {
    knowing(Screen::at(Fake::new(), &format!("{PAGE}{place}")))
}

/// With a guard that knows these programs.
fn knowing(screen: Screen) -> Screen {
    let bin = screen.home().canonicalize().unwrap().join("bin");
    // As the guard would say it for the real ones.
    let real = |file: &str| {
        let path = format!("/nix/store/fhydhyv46w7dz1m0jm3bnvbxyim32xh0-{file}");
        screen.protected.files.sees(&path)
    };
    for (name, seen) in [
        ("bash", real("bash-5.3/bin/bash")),
        ("restic", real("restic-0.18.1/bin/restic")),
        (
            "libreoffice",
            Seen {
                name: "LibreOffice".into(),
                program: Some("libreoffice:*".into()),
                ..Seen::default()
            },
        ),
    ] {
        let path = bin.join(name).display().to_string();
        screen.protected.files.knows(&path, seen);
    }
    screen
}

impl Screen {
    /// What a line of the list says who may open it.
    fn who(&self, name: &str) -> String {
        let state = self.protected.files.has();
        let row = state.rows.iter().find(|row| row.name == name);
        row.map(|row| row.who()).unwrap_or_default()
    }

    fn programs_of(&self, thing: &str) -> Vec<String> {
        let programs = self.protected.files.rules().programs(thing);
        programs.iter().map(Program::to_string).collect()
    }
}

#[test]
fn the_window_shows_the_list_at_every_scale() {
    let mut screen = open("");
    assert_eq!(screen.app.active_window(), "protected-files");
    let names: Vec<String> = (0..6)
        .map(|at| screen.name(&format!("{LIST}.{at}")))
        .collect();
    let expected = [
        "SSH keys",
        "GitHub token",
        "Firefox",
        "1Password",
        "Telegram",
        "Passwords of apps",
    ];
    assert_eq!(names, expected);
    assert!(screen.app.node("settings.protected-files.allow").disabled);
    screen.click(&format!("{LIST}.0"));
    screen.pictures("protected-files");
    screen.click("settings.protected-files.refused");
    assert_eq!(screen.opened(), ["events doma:events/protected-files"]);
}

#[test]
fn an_address_opens_it_at_one_line() {
    let mut screen = open("/telegram");
    assert!(screen.app.node(&format!("{LIST}.4")).selected);
    screen.press("Return");
    assert_eq!(screen.app.active_window(), "protected-files.programs");
    assert_eq!(screen.name(&format!("{WHO}.0")), "Telegram");
}

#[test]
fn one_of_the_usual_things_goes_and_comes_back() {
    let mut screen = open("/github-token");
    assert_eq!(screen.name("settings.protected-files.remove"), "Remove");
    screen.click("settings.protected-files.remove");
    assert_eq!(screen.who("GitHub token"), "every program");
    assert_eq!(screen.name("settings.protected-files.remove"), "Protect");
    screen.pictures("protected-files-open");
    // Its programs can't be chosen now, because everybody may.
    screen.app.double_click(&format!("{LIST}.1"));
    screen.app.wait();
    assert!(screen.app.node(&format!("{WHO}.0")).disabled);
    screen.pictures("protected-files-open-programs");
    screen.press("Escape");
    screen.click("settings.protected-files.remove");
    assert_eq!(screen.protected.files.rules(), Rules::default());
}

#[test]
fn the_switch_turns_all_of_it_off() {
    let mut screen = open("/on");
    screen.click("settings.protected-files.on");
    assert!(!screen.protected.files.rules().on);
    let says = screen.name("settings.protected-files.says");
    assert!(says.starts_with("Every program can open"), "{says}");
    screen.pictures("protected-files-off");
    screen.click("settings.protected-files.on");
    assert!(screen.protected.files.rules().on);
}

#[test]
fn a_program_is_allowed_from_the_list_or_by_its_name() {
    let mut screen = open("/ssh-keys");
    screen.click("settings.protected-files.allow");
    assert_eq!(screen.app.active_window(), "protected-files.pick");
    assert!(screen.app.node(OK).disabled);
    // GIMP, Krita and LibreOffice.
    screen.click("protected.pick.list.2");
    assert!(!screen.app.node(OK).disabled);
    screen.pictures("protected-files-pick");
    // A shell can't be on the list, and the window says why.
    screen.fill("protected.pick.other", "bash");
    screen.app.wait();
    let note = screen.name("protected.pick.note");
    assert!(note.starts_with("It does whatever it is told"), "{note}");
    assert!(screen.app.node(OK).disabled);
    screen.pictures("protected-files-pick-no");
    screen.fill("protected.pick.other", "borg");
    screen.app.wait();
    let note = screen.name("protected.pick.note");
    assert_eq!(note, "There is no program called “borg”.");
    screen.fill("protected.pick.other", "restic");
    screen.app.wait();
    let note = screen.name("protected.pick.note");
    assert!(note.starts_with("It copies files to anywhere"), "{note}");
    screen.pictures("protected-files-pick-careful");
    screen.press("Return");
    assert_eq!(screen.app.active_window(), "protected-files");
    assert_eq!(screen.who("SSH keys"), "ssh, restic");
}

#[test]
fn single_programs_go_and_come_back() {
    let mut screen = open("/ssh-keys");
    let program = "restic:bin/restic".into();
    let thing = "ssh-keys".into();
    screen.protected.files.does(Step::Allow { thing, program });
    screen.protected.tell();
    screen.press("Return");
    screen.pictures("protected-files-programs");
    screen.click(&format!("{WHO}.1"));
    // It was added, so its line goes with its tick.
    assert!(!screen.app.has(&format!("{WHO}.1")));
    screen.click(&format!("{WHO}.0"));
    assert_eq!(screen.who("SSH keys"), "nobody");
    // And this one is on Doma's own list.
    assert_eq!(screen.app.node(&format!("{WHO}.0")).checked, Some(false));
    screen.pictures("protected-files-nobody");
    screen.click(&format!("{WHO}.0"));
    assert_eq!(screen.protected.files.rules(), Rules::default());
    screen.press("Escape");
    assert_eq!(screen.app.active_window(), "protected-files");
}

#[test]
fn a_folder_is_added_with_who_uses_it() {
    let mut screen = open("");
    let seen = |name: &str, program: &str| Seen {
        name: name.into(),
        program: Some(program.into()),
        ..Seen::default()
    };
    screen
        .protected
        .files
        .is_used_by(vec![seen("LibreOffice", "libreoffice:*")]);
    screen.click("settings.protected-files.add");
    // The home folder itself is what is open, and it can't be.
    screen.click("settings.chooser.choose");
    let note = screen.name("settings.chooser.note");
    assert!(note.starts_with("Your whole home folder can't"), "{note}");
    screen.pictures("protected-files-choose");
    screen.click("settings.protected-files.hidden");
    screen.click("settings.chooser.item..ssh");
    screen.click("settings.chooser.choose");
    let note = screen.name("settings.chooser.note");
    assert!(note.ends_with("as a part of your SSH keys."), "{note}");
    screen.click("settings.chooser.item.Documents");
    screen.click("settings.chooser.choose");
    assert_eq!(screen.app.active_window(), "protected-files.add");
    assert_eq!(screen.name(&format!("{WHO}.0")), "LibreOffice");
    screen.click(&format!("{WHO}.3"));
    screen.pictures("protected-files-add");
    // One more, which gets its line before the folder is on the list.
    screen.click("settings.protected-files.allow");
    screen.fill("protected.pick.other", "restic");
    screen.app.wait();
    screen.press("Return");
    assert_eq!(screen.app.active_window(), "protected-files.add");
    assert!(screen.protected.files.steps().is_empty());
    screen.click("settings.protected-files.ok");
    let programs = screen.programs_of("~/Documents");
    assert_eq!(programs.len(), 7, "{programs:?}");
    assert!(programs.contains(&"restic:bin/restic".to_owned()));
    assert!(!programs.contains(&"doma-paint:bin/doma-paint".to_owned()));
    assert!(screen.app.node(&format!("{LIST}.6")).selected);
    screen.pictures("protected-files-folder");
    screen.click("settings.protected-files.remove");
    assert_eq!(screen.protected.files.rules(), Rules::default());
}

/// **Protect the file…** in the window for keys that lie around opens this address. Every program can, so nothing happens before **OK**.
#[test]
fn an_address_proposes_a_single_file() {
    let file = "~/.netrc";
    let address = address_of_new(file, &["restic", "bash", "none"]);
    let mut screen = knowing(Screen::new(Fake::new()));
    fs::write(screen.home().join(".netrc"), "password x").unwrap();
    let go = |screen: &mut Screen| {
        screen.app.activate_window(crate::app::MAIN);
        screen.fill("settings.address", &address);
        screen.press("Return");
        screen.app.wait();
    };
    go(&mut screen);
    assert_eq!(screen.app.active_window(), "protected-files.add");
    assert_eq!(screen.name(&format!("{WHO}.0")), "restic");
    let note = screen.name("settings.protected-files.open");
    assert!(
        note.starts_with("bash will be refused at first. "),
        "{note}"
    );
    screen.pictures("protected-files-file");
    assert!(screen.protected.files.steps().is_empty());
    screen.click("settings.protected-files.ok");
    assert_eq!(screen.programs_of(file), ["restic:bin/restic"]);
    // Programs that everybody could use can't be on a list.
    fs::write(screen.home().join("notes"), "password x").unwrap();
    screen.app.activate_window(crate::app::MAIN);
    let both = address_of_new("~/notes", &["bash", "gimp"]);
    screen.fill("settings.address", &both);
    screen.press("Return");
    screen.app.wait();
    let note = screen.name("settings.protected-files.open");
    assert!(
        note.starts_with("bash and gimp can't be on this list,"),
        "{note}"
    );
    screen.click("settings.protected-files.cancel");
    // The next time, it leads to the line that is there.
    go(&mut screen);
    assert_eq!(screen.app.active_window(), "protected-files");
    assert!(screen.app.node(&format!("{LIST}.6")).selected);
}

#[test]
fn what_is_wrong_takes_the_place_of_the_sentence() {
    let mut screen = open("");
    let why = "The kernel of this computer doesn't take Doma's protection, so nothing is protected. Doma tries again at the next start.";
    screen.protected.files.has_trouble(why);
    screen.protected.tell();
    screen.app.wait();
    assert_eq!(screen.name("settings.protected-files.says"), why);
    screen.pictures("protected-files-trouble");
    // Nobody answers any more. The list stays, and nothing can be changed.
    screen.protected.vanish(Some(
        "The part of Doma that looks after this doesn't answer.",
    ));
    screen.app.wait();
    assert!(screen.app.node("settings.protected-files.add").disabled);
    assert!(
        screen
            .name("settings.protected-files.says")
            .contains("doesn't answer")
    );
    screen.protected.vanish(None);
    screen.app.wait();
    assert!(!screen.app.node("settings.protected-files.add").disabled);
    let gone = Screen::at(Fake::new(), "");
    gone.protected.vanish(Some(
        "The part of Doma that looks after this doesn't answer.",
    ));
    let mut gone = gone;
    gone.go("protected-files");
    gone.app.wait();
    assert!(
        gone.name("settings.protected-files.gone")
            .contains("doesn't answer")
    );
    gone.pictures("protected-files-gone");
}
