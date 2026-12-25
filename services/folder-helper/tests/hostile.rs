//! What a program can try that asks as Amber. The helper is root, so none of it may reach anything that isn't hers.

mod common;

use common::{World, path, world};
use doma_folder_helper::error::Code;
use doma_folder_helper::job::{Step, Steps};
use rustix::io;
use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// A folder of the system that Amber can't read, and mustn't change.
fn plant_secret(w: &World) -> PathBuf {
    let secret = w.root().join("secret");
    fs::create_dir_all(secret.join("inner")).unwrap();
    for file in ["shadow", "inner/shadow"] {
        fs::write(secret.join(file), "SECRET").unwrap();
        fs::set_permissions(secret.join(file), fs::Permissions::from_mode(0o600)).unwrap();
    }
    fs::set_permissions(&secret, fs::Permissions::from_mode(0o700)).unwrap();
    secret
}

/// Looks through everything that Amber can get at now.
fn assert_no_secret(w: &World) {
    for place in [w.root().join("home"), w.base.join("persistent")] {
        let found = Command::new("grep")
            .args(["-rl", "SECRET"])
            .arg(&place)
            .output()
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&found.stdout), "");
    }
    let secret = w.root().join("secret");
    assert_eq!(fs::read_dir(&secret).unwrap().count(), 2);
    assert_eq!(fs::read_dir(secret.join("inner")).unwrap().count(), 1);
}

#[test]
fn links_are_named_and_refused() {
    world("links_are_named_and_refused", |w| {
        plant_secret(w);
        w.put("~/Real/inner/a", "a");
        for (link, target) in [
            ("~/Inside", "Real"),
            ("~/Outside", "../../secret"),
            ("~/Absolute", "/home/amber/Real/inner"),
            ("~/Real/up", "../../../secret"),
        ] {
            symlink(target, w.at(link)).unwrap();
        }
        for (asked, answer) in [
            (
                "~/Inside",
                "~/Inside is a link. Keep the folder it leads to: ~/Real.",
            ),
            (
                "~/Inside/inner",
                "~/Inside is a link. Keep the folder it leads to: ~/Real.",
            ),
            (
                "~/Absolute",
                "~/Absolute is a link. Keep the folder it leads to: ~/Real/inner.",
            ),
            (
                "~/Real/inner/a",
                "~/Real/inner/a is a file. Only folders can be kept.",
            ),
            ("~/nothing", "~/nothing doesn't exist."),
        ] {
            assert_eq!(w.keep(asked).unwrap_err().message, answer);
        }
        for asked in ["~/Outside", "~/Outside/inner", "~/Real/up/inner"] {
            let e = w.keep(asked).unwrap_err();
            assert_eq!(e.code, Code::Refused);
            assert!(!e.message.contains("SECRET"));
        }
        // By hand in the list, too.
        assert!(w.set_list(&["~/Outside/inner", "~/Outside/new"]).is_err());
        assert!(w.list().is_empty());
        assert_no_secret(w);
    });
}

/// Runs something at one step, as a program would that watches and hits the right moment.
struct AtStep<F>(Step, AtomicBool, F);

impl<F: Fn() + Send + Sync> Steps for AtStep<F> {
    fn at(&self, step: Step) -> io::Result<()> {
        if step == self.0 && !self.1.swap(true, Ordering::SeqCst) {
            self.2();
        }
        Ok(())
    }
}

#[test]
fn a_folder_that_becomes_a_link_on_the_way() {
    world("a_folder_that_becomes_a_link_on_the_way", |w| {
        for step in Step::ALL {
            w.renew(true);
            let secret = plant_secret(w);
            w.put("~/Sample/inner/a", "a");
            w.put("~/Sample/b", "b");
            let place = w.at("~/Sample");
            let swap = move || {
                // Fails once the folder is a mount, and that is as it should be.
                if fs::rename(&place, place.with_file_name("Moved")).is_ok() {
                    symlink("../../secret", &place).unwrap();
                }
            };
            let steps = Arc::new(AtStep(*step, AtomicBool::new(false), swap));
            let result = w.keep_with(&w.helper_with(steps.clone()), "~/Sample");
            // Nothing is ever mounted over the secret, and nothing of it is copied.
            assert_eq!(
                fs::read(secret.join("shadow")).unwrap(),
                b"SECRET",
                "{step}"
            );
            assert_no_secret(w);
            // Only a real mount holds on to its place.
            if w.real && w.at("~/Moved").exists() {
                assert!(result.is_err(), "{step}");
            }
            w.reboot_with(&w.helper());
            assert_eq!(
                fs::read_dir(w.root().join("home/amber"))
                    .unwrap()
                    .flatten()
                    .filter(|e| e.file_name() == "Moved")
                    .count(),
                0
            );
            // Every file is in the kept folder or in the previous root.
            let kept = w.at("~/Sample/inner/a").exists();
            let before = w.previous().join("home/amber/Moved/inner/a").exists()
                || w.previous().join("home/amber/Sample/inner/a").exists();
            assert!(kept || before, "{step}");
        }
    });
}

#[test]
fn a_race_that_never_wins() {
    // One folder turns into a link to the secret and back, thousands of times while the folder is copied.
    world("a_race_that_never_wins", |w| {
        if !w.real {
            // Nothing would hide the original from the race, so it would never end.
            return;
        }
        w.renew(true);
        plant_secret(w);
        for i in 0..40 {
            w.put(&format!("~/Sample/{i}/inner/shadow"), "mine");
        }
        let base = w.at("~/Sample");
        for i in 0..40 {
            symlink("../../../secret", base.join(format!("link {i}"))).unwrap();
        }
        let stop = AtomicBool::new(false);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                let mut swaps = 0;
                while !stop.load(Ordering::SeqCst) {
                    for i in 0..40 {
                        let (a, b) = (base.join(format!("{i}")), base.join(format!("link {i}")));
                        use rustix::fs::{CWD, RenameFlags, renameat_with};
                        // The kept folder is mounted over it at some point, and then there is nothing to swap here.
                        let _ = renameat_with(CWD, &a, CWD, &b, RenameFlags::EXCHANGE);
                        swaps += 1;
                    }
                }
                assert!(swaps > 100);
            });
            for _ in 0..5 {
                let _ = w.keep("~/Sample");
                let _ = w.helper().stop_keeping(&w.person, &path("~/Sample"));
            }
            stop.store(true, Ordering::SeqCst);
        });
        assert_no_secret(w);
    });
}

#[test]
fn a_folder_of_somebody_else() {
    world("a_folder_of_somebody_else", |w| {
        if !w.real {
            return;
        }
        w.put("~/Sample/a", "a");
        std::os::unix::fs::chown(w.at("~/Sample"), Some(0), Some(0)).unwrap();
        let e = w.keep("~/Sample").unwrap_err();
        assert_eq!(e.code, Code::Denied);
        // A home folder that isn't hers is no home folder.
        std::os::unix::fs::chown(w.root().join("home/amber"), Some(1001), None).unwrap();
        w.give(&w.at("~/Sample"));
        assert_eq!(w.keep("~/Sample").unwrap_err().code, Code::Denied);
        assert_eq!(w.helper().caller(4711).unwrap_err().code, Code::Denied);
        assert_eq!(w.helper().caller(0).unwrap_err().code, Code::Denied);
    });
}

#[test]
fn a_drive_in_the_folder_is_named() {
    world("a_drive_in_the_folder_is_named", |w| {
        if !w.real {
            return;
        }
        w.put("~/Sample/a", "a");
        w.folder("~/Sample/deep/stick");
        let stick = w.at("~/Sample/deep/stick");
        let mounted = Command::new("mount")
            .args(["-t", "tmpfs", "none"])
            .arg(&stick)
            .status();
        assert!(mounted.unwrap().success());
        fs::create_dir(stick.join("on it")).unwrap();
        w.give(&stick.join("on it"));
        let e = w.keep("~/Sample").unwrap_err();
        assert_eq!(
            e.message,
            "~/Sample/deep/stick is a drive of its own. Eject it first, then keep the folder."
        );
        for p in ["~/Sample/deep/stick", "~/Sample/deep/stick/on it"] {
            let e = w.keep(p).unwrap_err();
            assert!(e.message.contains("on a drive of its own"), "{e}");
        }
        w.assert_tidy();
    });
}

#[test]
fn ids_from_outside_lead_nowhere() {
    world("ids_from_outside_lead_nowhere", |w| {
        w.put("~/Scratch/a", "a");
        w.put("~/Kept/k", "k");
        w.keep("~/Kept").unwrap();
        symlink("../../secret", w.at("~/evil")).unwrap();
        plant_secret(w);
        fs::create_dir_all(w.root().join("home/noor")).unwrap();
        fs::write(w.root().join("home/noor/hers"), "x").unwrap();
        w.reboot();
        plant_secret(w);
        let root = w.previous();
        let root = root.file_name().unwrap().to_str().unwrap();
        for bad in [
            "",
            "/",
            "x",
            "../root/etc",
            "./Scratch",
            &format!("{root}/"),
            &format!("{root}/.."),
            &format!("{root}/../noor/hers"),
            &format!("{root}/%2e%2e/noor/hers"),
            &format!("{root}/%2E%2E%2Fnoor%2Fhers"),
            &format!("{root}//etc/passwd"),
            &format!("{root}/evil/shadow"),
            &format!("{root}/evil/inner"),
            &format!("{root}/Kept"),
            &format!("{root}/Kept/k"),
            &format!("{root}/Scratch/%00"),
            &format!("../old-roots/{root}/Scratch"),
        ] {
            let e = w.helper().bring_back(&w.person, bad).unwrap_err();
            assert!(
                matches!(e.code, Code::Refused | Code::NotFound),
                "{bad}: {e:?}"
            );
            let _ = w.helper().erase(&w.person, &[bad.to_string()]);
        }
        // The link itself comes back as a link.
        let id = format!("{root}/evil");
        assert_eq!(w.helper().bring_back(&w.person, &id).unwrap(), "~/evil");
        assert!(w.at("~/evil").is_symlink());
        assert_eq!(
            w.previous()
                .join("home/noor/hers")
                .metadata()
                .unwrap()
                .len(),
            1
        );
        assert_eq!(
            w.previous()
                .join("home/amber/Scratch/a")
                .metadata()
                .unwrap()
                .len(),
            1
        );
        assert_no_secret(w);
    });
}

#[test]
fn bringing_back_never_goes_through_a_link() {
    world("bringing_back_never_goes_through_a_link", |w| {
        w.put("~/Work/inner/a", "a");
        w.reboot();
        let secret = plant_secret(w);
        symlink("../../secret", w.at("~/Work")).unwrap();
        let id = w
            .helper()
            .cleared(&w.person, &path("~/Work/inner"))
            .unwrap()[0]
            .id
            .clone();
        assert_eq!(
            w.helper().bring_back(&w.person, &id).unwrap(),
            "~/Work 2/inner/a"
        );
        assert_eq!(w.read("~/Work 2/inner/a"), "a");
        assert!(!secret.join("inner/a").exists());
        assert_no_secret(w);
    });
}

#[test]
fn a_changed_list_of_the_helper_is_read_with_care() {
    // Only root can write it. If it says something strange anyway, nothing outside the home folder is touched.
    world("a_changed_list_of_the_helper_is_read_with_care", |w| {
        plant_secret(w);
        w.put("~/Sample/a", "a");
        w.keep("~/Sample").unwrap();
        let list = w.base.join("persistent/doma/folders/amber.json");
        let uid = w.person.uid;
        fs::write(
            &list,
            format!(
                r#"{{"version":1,"user":"amber","uid":{uid},"folders":["~/Sample","~/../../secret","/secret"],"stopped":["~/.."],"carried":["/etc/passwd"]}}"#
            ),
        )
        .unwrap();
        w.reboot();
        assert_eq!(w.read("~/Sample/a"), "a");
        assert_eq!(w.list(), ["~/Sample"]);

        // An account that was removed and made again belongs to somebody else.
        let text = fs::read_to_string(&list).unwrap();
        fs::write(&list, text.replace(&format!("\"uid\":{uid}"), "\"uid\":77")).unwrap();
        let problems = w.reboot_with(&w.helper());
        assert!(problems.iter().all(|p| p.code == Code::Denied) && !problems.is_empty());
        assert!(!w.exists("~/Sample"));
    });
}

#[test]
fn nobody_reaches_the_copy_before_it_is_complete() {
    world("nobody_reaches_the_copy_before_it_is_complete", |w| {
        w.put("~/Sample/a", "a");
        w.keep("~/Sample").unwrap();
        let persistent = w.base.join("persistent");
        for (folder, mode) in [
            ("doma/moves", 0o700),
            ("doma/folders", 0o700),
            ("home/amber", 0o700),
        ] {
            let meta = fs::metadata(persistent.join(folder)).unwrap();
            assert_eq!(meta.mode() & 0o777, mode, "{folder}");
            assert_eq!(meta.uid(), rustix::process::geteuid().as_raw(), "{folder}");
        }
    });
}
