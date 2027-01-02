//! The promises of docs/PROFILES.md about edits: "An example", "One setup for one computer", "Folders to keep", "Files in your
//! repository" and "How Doma edits a profile".

use doma_profile::*;
use serde_json::json;
use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _, symlink};
use std::path::Path;
use tempfile::TempDir;

const TOP: &str = "schema = 1\nname = \"Animation studio\"\nbuild = \"1.0\"\n";

/// A profile in a folder of its own.
struct Fixture {
    folder: TempDir,
    profile: Profile,
}

impl Fixture {
    /// The first file is `doma.toml`, and gets the keys that every profile has.
    #[track_caller]
    fn new(files: &[(&str, &str)]) -> Fixture {
        let folder = TempDir::new().unwrap();
        for (path, text) in files {
            let text = match *path {
                "doma.toml" => format!("{TOP}{text}"),
                _ => (*text).to_owned(),
            };
            write(folder.path(), path, &text);
        }
        let profile = Profile::load(folder.path(), None).unwrap_or_else(|e| panic!("{e}"));
        Fixture { folder, profile }
    }

    /// Two computers with nothing of their own.
    #[track_caller]
    fn two(shared: &str, desktop: &str, thinkpad: &str) -> Fixture {
        Fixture::new(&[
            ("doma.toml", shared),
            ("hosts/desktop/doma.toml", desktop),
            ("hosts/thinkpad/doma.toml", thinkpad),
        ])
    }

    fn root(&self) -> &Path {
        self.folder.path()
    }

    #[track_caller]
    fn apply(&mut self, change: Change) -> Edited {
        self.profile
            .apply(&change)
            .unwrap_or_else(|e| panic!("{e}"))
    }

    /// Applies, saves, and reads everything again.
    #[track_caller]
    fn click(&mut self, change: Change) -> Edited {
        let edited = self.apply(change);
        self.profile.save().unwrap_or_else(|e| panic!("{e}"));
        let again = Profile::load(self.root(), None).unwrap_or_else(|e| panic!("{e}"));
        for computer in std::iter::once(None).chain(again.computers().iter().map(Some)) {
            let computer = computer.map(String::as_str);
            assert_eq!(again.setup(computer), self.profile.setup(computer));
        }
        edited
    }

    #[track_caller]
    fn refused(&mut self, change: Change) -> Problem {
        let before = self.all();
        let problem = self
            .profile
            .apply(&change)
            .expect_err("this has to be refused");
        self.profile.save().unwrap();
        assert_eq!(self.all(), before, "a refused change wrote something");
        problem
    }

    #[track_caller]
    fn read(&self, path: &str) -> String {
        fs::read_to_string(self.root().join(path)).unwrap_or_else(|e| panic!("{path}: {e}"))
    }

    /// `doma.toml` without the keys that every profile has.
    #[track_caller]
    fn shared(&self) -> String {
        self.read("doma.toml").strip_prefix(TOP).unwrap().to_owned()
    }

    fn all(&self) -> BTreeMap<String, String> {
        let mut files = BTreeMap::new();
        list(self.root(), self.root(), &mut files);
        files
    }

    #[track_caller]
    fn apps(&self, computer: &str) -> Vec<String> {
        self.profile.setup(Some(computer)).unwrap().software.apps
    }
}

fn list(root: &Path, folder: &Path, files: &mut BTreeMap<String, String>) {
    for entry in fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            list(root, &path, files);
        } else {
            let name = path
                .strip_prefix(root)
                .unwrap()
                .to_str()
                .unwrap()
                .to_owned();
            files.insert(name, fs::read_to_string(&path).unwrap());
        }
    }
}

fn write(root: &Path, path: &str, text: &str) {
    let path = root.join(path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

fn only(names: &[&str]) -> Computers {
    Computers::Only(names.iter().map(|n| n.to_string()).collect())
}

fn add(app: &str, computers: Computers) -> Change {
    Change::AddApp {
        app: app.into(),
        computers,
    }
}

fn remove(app: &str, computers: Computers) -> Change {
    Change::RemoveApp {
        app: app.into(),
        computers,
    }
}

fn set(key: &str, value: serde_json::Value, computers: Computers) -> Change {
    Change::Set {
        key: key.into(),
        value,
        computers,
    }
}

fn unset(key: &str, computers: Computers) -> Change {
    Change::Unset {
        key: key.into(),
        computers,
    }
}

fn opens(keys: &str, app: &str, computers: Computers) -> Change {
    Change::SetShortcut {
        shortcut: serde_json::from_value(json!({"keys": keys, "open": app})).unwrap(),
        computers,
    }
}

fn keep(folder: &str, computers: Computers) -> Change {
    Change::Keep {
        folder: folder.into(),
        computers,
    }
}

fn stop_keeping(folder: &str, computers: Computers) -> Change {
    Change::StopKeeping {
        folder: folder.into(),
        computers,
    }
}

fn file(
    path: &str,
    include: Option<bool>,
    encrypted: Option<bool>,
    computers: Computers,
) -> Change {
    Change::SetFile {
        path: path.into(),
        include,
        encrypted,
        computers,
    }
}

fn moved(from: &str, to: &str) -> Change {
    Change::Moved {
        from: from.into(),
        to: to.into(),
    }
}

use Computers::All;

mod an_example {
    use super::*;

    const BEFORE: &str = r#"schema = 1
name = "Animation studio"
build = "1.0"

[appearance]
wallpaper = { file = "doma:plain" }

[software]
apps = [
  "firefox",
]

[services]
printing = true

[keep]
folders = [
  "~/Documents",
  "~/Projects",
]
"#;

    /// Written out, so that every byte of the page counts.
    const AFTER: &str = r#"schema = 1
name = "Animation studio"
build = "1.0"

[appearance]
wallpaper = { file = "doma:harbor" }

[software]
apps = [
  "firefox",
  "blender",
]

[services]
printing = true

[keep]
folders = [
  "~/Documents",
  "~/Projects",
]

[[shortcut]]
keys = "Super+B"
open = "blender"
"#;

    fn studio() -> Fixture {
        let folder = TempDir::new().unwrap();
        write(folder.path(), "doma.toml", BEFORE);
        let profile = Profile::load(folder.path(), None).unwrap();
        Fixture { folder, profile }
    }

    fn clicks() -> [Change; 3] {
        [
            add("blender", All),
            opens("Super+B", "blender", All),
            set("appearance.wallpaper", json!({"file": "doma:harbor"}), All),
        ]
    }

    #[test]
    fn three_clicks_three_small_changes() {
        let mut studio = studio();
        for change in clicks() {
            let edited = studio.click(change);
            assert!(edited.changed);
            assert_eq!(edited.files, ["doma.toml"]);
            assert_eq!(edited.activation, Activation::Live);
        }
        assert_eq!(studio.read("doma.toml"), AFTER);
    }

    #[test]
    fn in_any_order_and_saved_only_once() {
        let mut studio = studio();
        for i in [2, 0, 1] {
            studio.apply(clicks()[i].clone());
        }
        assert_eq!(studio.read("doma.toml"), BEFORE);
        studio.profile.save().unwrap();
        assert_eq!(studio.read("doma.toml"), AFTER);
    }

    #[test]
    fn the_page_still_shows_this_diff() {
        let page = include_str!("../../../docs/PROFILES.md");
        let diff = page
            .split("```diff\n")
            .nth(1)
            .unwrap()
            .split("```")
            .next()
            .unwrap();
        let (mut before, mut after) = (String::new(), String::new());
        for line in diff.lines().skip(1) {
            let rest = line.get(1..).unwrap_or_default();
            if !line.starts_with('+') {
                before += &format!("{rest}\n");
            }
            if !line.starts_with('-') {
                after += &format!("{rest}\n");
            }
        }
        assert_eq!(before, BEFORE);
        assert_eq!(after, AFTER);
    }

    #[test]
    fn the_same_clicks_again_change_nothing() {
        let mut studio = studio();
        for change in clicks() {
            studio.click(change);
        }
        for change in clicks() {
            let edited = studio.click(change);
            assert!(!edited.changed);
            assert!(edited.files.is_empty());
            assert_eq!(edited.activation, Activation::Immediate);
        }
        assert_eq!(studio.read("doma.toml"), AFTER);
    }

    #[test]
    fn every_click_can_be_taken_back() {
        let mut studio = studio();
        for change in clicks() {
            studio.click(change);
        }
        studio.click(remove("blender", All));
        studio.click(Change::RemoveShortcut {
            keys: "super + b".into(),
            computers: All,
        });
        studio.click(set("appearance.wallpaper.file", json!("doma:plain"), All));
        assert_eq!(studio.read("doma.toml"), BEFORE);
    }
}

mod a_new_profile {
    use super::*;

    #[test]
    fn has_a_name_a_build_and_the_usual_folders() {
        let folder = TempDir::new().unwrap();
        let root = folder.path().join("not/there yet");
        let profile = Profile::create(&root, "My desktop", "1.0").unwrap();
        let folders: String = default_folders()
            .iter()
            .map(|f| format!("  \"{f}\",\n"))
            .collect();
        assert_eq!(
            fs::read_to_string(root.join("doma.toml")).unwrap(),
            format!(
                "schema = 1\nname = \"My desktop\"\nbuild = \"1.0\"\n\n[keep]\nfolders = [\n{folders}]\n"
            )
        );
        // The image of a release starts with the same ones.
        let starter = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../nix/starter");
        let starter = Profile::load(&starter, None).unwrap();
        let mut usual = default_folders();
        usual.sort();
        assert_eq!(starter.setup(None).unwrap().keep.folders, usual);
        assert!(root.join("assets").is_dir());
        assert_eq!(
            profile.setup(None).unwrap().keep.folders.len(),
            default_folders().len()
        );
        assert_eq!(
            fs::read_dir(&root).unwrap().count(),
            2,
            "something was left behind"
        );
    }

    #[test]
    fn can_have_any_name() {
        for name in ["\"quoted\" \\ name", "Büro 🖥", "a # b = [c]"] {
            let folder = TempDir::new().unwrap();
            let profile = Profile::create(folder.path(), name, "1.0").unwrap();
            assert_eq!(profile.setup(None).unwrap().name, name);
        }
        let folder = TempDir::new().unwrap();
        assert!(Profile::create(folder.path(), "two\nlines", "1.0").is_err());
        assert!(!folder.path().join("doma.toml").exists());
    }

    #[test]
    fn never_replaces_one_that_is_there() {
        let folder = TempDir::new().unwrap();
        write(folder.path(), "doma.toml", "mine");
        let problems = Profile::create(folder.path(), "x", "1.0").unwrap_err();
        assert_eq!(problems.0[0].code, "already-exists");
        assert_eq!(
            fs::read_to_string(folder.path().join("doma.toml")).unwrap(),
            "mine"
        );
    }
}

mod several_computers {
    use super::*;

    #[test]
    fn an_app_for_one_goes_into_its_own_file() {
        let mut two = Fixture::new(&[
            ("doma.toml", "\n[software]\napps = [\n  \"firefox\",\n]\n"),
            ("hosts/desktop/hardware.toml", ""),
            ("hosts/thinkpad/hardware.toml", ""),
        ]);
        let edited = two.click(add("blender", only(&["desktop"])));
        assert_eq!(edited.files, ["hosts/desktop/doma.toml"]);
        // As on the page, without a schema or a comment.
        assert_eq!(
            two.read("hosts/desktop/doma.toml"),
            "[software]\napps = [\n  \"blender\",\n]\n"
        );
        assert_eq!(two.apps("desktop"), ["blender", "firefox"]);
        assert_eq!(two.apps("thinkpad"), ["firefox"]);
    }

    #[test]
    fn an_app_that_leaves_one_moves_to_the_others() {
        let shared = "\n[software]\napps = [\n  \"firefox\",\n  \"blender\",\n]\n";
        let mut two = Fixture::two(shared, "", "# mine\n[software]\napps = [\n  \"foot\",\n]\n");
        let edited = two.click(remove("blender", only(&["thinkpad"])));
        assert_eq!(edited.files, ["doma.toml", "hosts/desktop/doma.toml"]);
        assert_eq!(two.shared(), "\n[software]\napps = [\n  \"firefox\",\n]\n");
        assert_eq!(
            two.read("hosts/desktop/doma.toml"),
            "[software]\napps = [\n  \"blender\",\n]\n"
        );
        assert_eq!(two.apps("desktop"), ["blender", "firefox"]);
        assert_eq!(two.apps("thinkpad"), ["firefox", "foot"]);
    }

    #[test]
    fn its_comment_moves_along() {
        let mut two = Fixture::two(
            "\n[software]\napps = [\n  \"firefox\",\n  \"blender\", # 3D\n]\n",
            "[software]\napps = [\n  \"gimp\",\n]\n",
            "",
        );
        two.click(remove("blender", only(&["thinkpad"])));
        assert_eq!(
            two.read("hosts/desktop/doma.toml"),
            "[software]\napps = [\n  \"gimp\",\n  \"blender\", # 3D\n]\n"
        );
        two.click(add("blender", All));
        assert_eq!(
            two.shared(),
            "\n[software]\napps = [\n  \"firefox\",\n  \"blender\", # 3D\n]\n"
        );
        assert_eq!(
            two.read("hosts/desktop/doma.toml"),
            "[software]\napps = [\n  \"gimp\",\n]\n"
        );
    }

    #[test]
    fn the_comment_of_a_file_or_shortcut_moves_along() {
        let file_entry = "\"~/x\" = { include = true, encrypted = true } # important\n";
        let shortcut = "[[shortcut]]\n# the big one\nkeys = 'Super+B'\nopen = \"explorer\" # why\n";
        let mut two = Fixture::two(&format!("\n[files]\n{file_entry}\n{shortcut}"), "", "");
        two.click(file("~/x", None, None, only(&["desktop"])));
        two.click(Change::RemoveShortcut {
            keys: "Super+B".into(),
            computers: only(&["desktop"]),
        });
        assert_eq!(two.shared(), "\n[files]\n");
        assert_eq!(
            two.read("hosts/thinkpad/doma.toml"),
            format!("[files]\n{file_entry}\n{shortcut}")
        );
        // For all of them, it goes back with what it says about it.
        two.click(opens("Super+B", "explorer", only(&["desktop", "thinkpad"])));
        assert_eq!(two.shared(), format!("\n[files]\n\n{shortcut}"));
    }

    /// Such as a program of an earlier version that is still running.
    #[test]
    fn a_name_of_an_earlier_version_is_never_written() {
        let mut one = Fixture::two("\n", "", "");
        one.click(opens("Super+B", "files", only(&["desktop", "thinkpad"])));
        assert!(
            one.shared().contains("open = \"explorer\""),
            "{}",
            one.shared()
        );
    }

    #[test]
    fn a_shortcut_removed_only_here_comes_back_from_the_others() {
        let files = "[[shortcut]]\n# the big one\nkeys = \"Super+E\"\nopen = \"explorer\" # why\n";
        let mut three = Fixture::new(&[
            ("doma.toml", &format!("\n{files}")),
            ("hosts/a/doma.toml", ""),
            ("hosts/b/doma.toml", ""),
            ("hosts/c/doma.toml", ""),
        ]);
        let before = three.shared();
        let unset = |computer: &str| Change::Unset {
            key: "shortcut.Super+E".into(),
            computers: only(&[computer]),
        };
        assert!(!three.click(unset("a")).changed);
        three.click(Change::RemoveShortcut {
            keys: "Super+E".into(),
            computers: only(&["a"]),
        });
        assert_eq!(three.profile.left_out("a"), ["Super+E"]);
        assert!(three.profile.left_out("b").is_empty());
        three.click(unset("a"));
        assert_eq!(three.shared(), before);
        assert_eq!(three.read("hosts/b/doma.toml").trim(), "");
        assert!(three.profile.left_out("a").is_empty());

        // One of its own instead of it gives way to theirs too.
        three.click(Change::RemoveShortcut {
            keys: "Super+E".into(),
            computers: only(&["a"]),
        });
        three.click(opens("Super+E", "firefox", only(&["a"])));
        assert!(three.profile.left_out("a").is_empty());
        three.click(unset("a"));
        assert_eq!(three.shared(), before);

        // The others don't agree, so there is no "same".
        three.click(Change::RemoveShortcut {
            keys: "Super+E".into(),
            computers: only(&["a"]),
        });
        three.click(opens("Super+E", "gimp", only(&["b"])));
        assert!(three.profile.left_out("a").is_empty());
        assert!(!three.click(unset("a")).changed);
    }

    #[test]
    fn of_three_computers_two_have_it() {
        let mut three = Fixture::new(&[
            ("doma.toml", "\n[software]\napps = [\n  \"blender\",\n]\n"),
            ("hosts/a/doma.toml", ""),
            ("hosts/b/doma.toml", ""),
            ("hosts/c/doma.toml", ""),
        ]);
        three.click(remove("blender", only(&["b"])));
        let has = |f: &Fixture| ["a", "b", "c"].map(|c| f.apps(c) == ["blender"]);
        assert_eq!(has(&three), [true, false, true]);
        three.click(remove("blender", only(&["c"])));
        assert_eq!(has(&three), [true, false, false]);
        three.click(add("blender", only(&["b"])));
        assert_eq!(has(&three), [true, true, false]);
        assert_eq!(three.shared(), "\n[software]\napps = [\n]\n");
        // Now all of them have it, so it is in one place again.
        three.click(add("blender", only(&["c"])));
        assert_eq!(
            three.shared(),
            "\n[software]\napps = [\n  \"blender\",\n]\n"
        );
        for name in ["a", "b", "c"] {
            assert!(
                !three
                    .read(&format!("hosts/{name}/doma.toml"))
                    .contains("blender")
            );
        }
        three.click(remove("blender", All));
        assert_eq!(has(&three), [false, false, false]);
    }

    #[test]
    fn where_it_already_is_nothing_changes() {
        let mut two = Fixture::two(
            "\n[software]\napps = [\"firefox\"]\n",
            "[software]\napps = [\"blender\"]\n",
            "",
        );
        for change in [
            add("firefox", only(&["thinkpad"])),
            add("blender", only(&["desktop"])),
            add("firefox", All),
            remove("blender", only(&["thinkpad"])),
            remove("nothing", All),
        ] {
            assert!(!two.click(change).changed);
        }
    }

    #[test]
    fn removed_for_all_is_gone_everywhere() {
        let own = "[software]\napps = [\n  \"blender\",\n]\n";
        let mut two = Fixture::two("\n[software]\napps = [\n  \"blender\",\n]\n", own, own);
        two.click(remove("blender", All));
        assert!(two.all().values().all(|text| !text.contains("blender")));
    }

    #[test]
    fn a_wallpaper_only_on_this_computer_and_back() {
        let mut two = Fixture::new(&[
            (
                "doma.toml",
                "\n[appearance]\nwallpaper = { file = \"assets/harbor.jpg\", fit = \"tile\" }\n",
            ),
            ("assets/harbor.jpg", ""),
            ("hosts/desktop/doma.toml", ""),
            ("hosts/thinkpad/doma.toml", ""),
            ("hosts/thinkpad/assets/harbor-small.jpg", ""),
        ]);
        two.click(set(
            "appearance.wallpaper",
            json!({"file": "hosts/thinkpad/assets/harbor-small.jpg", "fit": "fill"}),
            only(&["thinkpad"]),
        ));
        assert_eq!(
            two.read("hosts/thinkpad/doma.toml"),
            "[appearance]\nwallpaper = { file = \"assets/harbor-small.jpg\", fit = \"fill\" }\n"
        );
        let wallpaper = |two: &Fixture, computer| {
            two.profile
                .setup(Some(computer))
                .unwrap()
                .appearance
                .wallpaper
                .unwrap()
        };
        assert_eq!(wallpaper(&two, "desktop").file, "assets/harbor.jpg");
        assert_eq!(
            wallpaper(&two, "thinkpad").file,
            "hosts/thinkpad/assets/harbor-small.jpg"
        );

        // Another one for all leaves it alone.
        two.click(set("appearance.wallpaper.fit", json!("center"), All));
        assert_eq!(wallpaper(&two, "desktop").fit, Fit::Center);
        assert_eq!(wallpaper(&two, "thinkpad").fit, Fit::Fill);

        // "Same as the others"
        two.click(unset("appearance.wallpaper", only(&["thinkpad"])));
        assert_eq!(wallpaper(&two, "thinkpad"), wallpaper(&two, "desktop"));
        assert!(
            !two.click(unset("appearance.wallpaper", only(&["thinkpad"])))
                .changed
        );
    }

    #[test]
    fn one_field_of_an_own_value_keeps_the_rest_of_the_shared_one() {
        let mut two = Fixture::new(&[
            (
                "doma.toml",
                "\n[appearance]\nwallpaper = { file = \"assets/harbor.jpg\", fit = \"tile\" }\n",
            ),
            ("assets/harbor.jpg", ""),
            ("hosts/desktop/doma.toml", ""),
            ("hosts/thinkpad/doma.toml", ""),
        ]);
        two.click(set(
            "appearance.wallpaper.fit",
            json!("fit"),
            only(&["desktop"]),
        ));
        assert_eq!(
            two.read("hosts/desktop/doma.toml"),
            "[appearance]\nwallpaper = { file = \"../../assets/harbor.jpg\", fit = \"fit\" }\n"
        );
    }

    #[test]
    fn a_setting_for_every_named_computer_is_shared() {
        let mut two = Fixture::two("", "[night-light]\non = false # no\n", "");
        two.click(set(
            "night-light.on",
            json!(true),
            only(&["thinkpad", "desktop"]),
        ));
        assert_eq!(two.shared(), "\n[night-light]\non = true\n");
        assert_eq!(two.read("hosts/desktop/doma.toml"), "[night-light]\n");
    }

    #[test]
    fn a_single_computer_has_everything_in_doma_toml() {
        for files in [
            vec![("doma.toml", "")],
            vec![("doma.toml", ""), ("hosts/thinkpad/hardware.toml", "")],
        ] {
            let mut one = Fixture::new(&files);
            one.click(add("blender", only(&["thinkpad"])));
            one.click(set("night-light.on", json!(true), only(&["thinkpad"])));
            one.click(opens("Super+B", "blender", only(&["thinkpad"])));
            assert_eq!(
                one.shared(),
                "\n[software]\napps = [\n  \"blender\",\n]\n\n[night-light]\non = true\n\n[[shortcut]]\nkeys = \"Super+B\"\nopen = \"blender\"\n"
            );
            assert!(!one.root().join("hosts/thinkpad/doma.toml").exists());
            one.click(remove("blender", only(&["thinkpad"])));
            assert!(!one.shared().contains("\n  \"blender\""));
        }
    }

    #[test]
    fn a_single_computer_with_a_file_of_its_own_uses_what_is_there() {
        let mut one = Fixture::new(&[
            ("doma.toml", ""),
            (
                "hosts/thinkpad/doma.toml",
                "[night-light]\non = true\n\n[software]\napps = [\"a\"]\n",
            ),
        ]);
        one.click(set("night-light.on", json!(false), All));
        assert!(
            one.read("hosts/thinkpad/doma.toml")
                .starts_with("[night-light]\non = false\n")
        );
        assert_eq!(one.shared(), "");
        assert!(!one.click(add("a", All)).changed);
        one.click(remove("a", All));
        assert!(one.apps("thinkpad").is_empty());
    }

    #[test]
    fn the_computers_own_shortcut_wins_and_stays() {
        let mut two = Fixture::two("", "", "");
        two.click(opens("Super+B", "firefox", All));
        two.click(opens("super+b", "foot", only(&["thinkpad"])));
        assert_eq!(
            two.read("hosts/thinkpad/doma.toml"),
            "[[shortcut]]\nkeys = \"Super+B\"\nopen = \"foot\"\n"
        );
        two.click(opens("Super+B", "blender", All));
        let app = |two: &Fixture, computer| {
            let shortcuts = two.profile.setup(Some(computer)).unwrap().shortcuts;
            shortcuts.first().and_then(|s| s.open.clone())
        };
        assert_eq!(app(&two, "desktop").as_deref(), Some("blender"));
        assert_eq!(app(&two, "thinkpad").as_deref(), Some("foot"));

        // Gone from the desktop, so the shared one is gone. The thinkpad keeps its own.
        two.click(Change::RemoveShortcut {
            keys: "Super+B".into(),
            computers: only(&["desktop"]),
        });
        assert_eq!(app(&two, "desktop"), None);
        assert_eq!(app(&two, "thinkpad").as_deref(), Some("foot"));
    }

    #[test]
    fn a_shared_shortcut_removed_on_one_goes_to_the_other() {
        let shortcut = "\n[[shortcut]]\nkeys = \"Super+B\"\nrun = \"notify-send 'a \\\"b\\\"'\"\n";
        let mut two = Fixture::two(shortcut, "", "");
        two.click(Change::RemoveShortcut {
            keys: "Super+B".into(),
            computers: only(&["thinkpad"]),
        });
        assert_eq!(two.shared(), "");
        assert_eq!(two.read("hosts/desktop/doma.toml"), shortcut.trim_start());
        // Back to what the others have, which is now nothing.
        two.click(unset("shortcut.Super+B", only(&["desktop"])));
        assert_eq!(two.read("hosts/desktop/doma.toml"), "");
    }

    #[test]
    fn computers_that_are_not_there() {
        let mut two = Fixture::two("", "", "");
        let problem = two.refused(add("blender", only(&["thinkpd"])));
        assert_eq!(problem.code, "unknown-computer");
        assert!(
            problem.message.contains("Did you mean \"thinkpad\"?"),
            "{problem}"
        );
        assert_eq!(
            two.refused(add("blender", only(&[]))).code,
            "choose-computer"
        );
        assert_eq!(
            two.refused(add("x", only(&["../../etc"]))).code,
            "bad-computer-name"
        );
    }

    #[test]
    fn what_each_decides_for_itself_is_never_shared() {
        let mut two = Fixture::two("", "", "");
        let both = only(&["desktop", "thinkpad"]);
        two.click(set("changes.automatic", json!(true), both));
        assert_eq!(two.shared(), "");
        for name in ["desktop", "thinkpad"] {
            let text = two.read(&format!("hosts/{name}/doma.toml"));
            assert_eq!(text, "[changes]\nautomatic = true\n");
        }
    }

    #[test]
    fn what_all_share_cannot_differ() {
        let mut two = Fixture::two("", "", "");
        let problem = two.refused(set("build", json!("1.1"), only(&["desktop"])));
        assert_eq!(problem.code, "wrong-place");
        two.click(set("build", json!("1.1"), All));
        assert!(two.read("doma.toml").contains("build = \"1.1\"\n"));
        let problem = two.refused(set("changes.automatic", json!(true), All));
        assert_eq!(problem.code, "choose-computer");
        two.click(set("changes.automatic", json!(true), only(&["desktop"])));
        assert!(
            two.profile
                .setup(Some("desktop"))
                .unwrap()
                .changes
                .automatic
        );
        assert!(
            !two.profile
                .setup(Some("thinkpad"))
                .unwrap()
                .changes
                .automatic
        );
    }
}

mod the_right_file {
    use super::*;

    #[test]
    fn the_one_that_already_holds_the_setting() {
        let mut split = Fixture::new(&[
            (
                "doma.toml",
                "imports = [\"parts/apps.toml\", \"shortcuts.toml\"]\n",
            ),
            (
                "parts/apps.toml",
                "[software]\napps = [\n  \"firefox\",\n]\n\n[appearance]\nwallpaper = { file = \"../assets/a.jpg\" }\n",
            ),
            (
                "shortcuts.toml",
                "[[shortcut]]\nkeys = \"Super+F\"\nopen = \"firefox\"\n",
            ),
            ("assets/a.jpg", ""),
            ("assets/b.jpg", ""),
        ]);
        assert_eq!(split.click(add("blender", All)).files, ["parts/apps.toml"]);
        assert_eq!(
            split.click(opens("Super+B", "blender", All)).files,
            ["shortcuts.toml"]
        );
        let wallpaper = set("appearance.wallpaper.file", json!("assets/b.jpg"), All);
        assert_eq!(split.click(wallpaper).files, ["parts/apps.toml"]);
        assert_eq!(
            split.read("parts/apps.toml"),
            "[software]\napps = [\n  \"firefox\",\n  \"blender\",\n]\n\n[appearance]\nwallpaper = { file = \"../assets/b.jpg\" }\n"
        );
        // New ones go into doma.toml, also if another file has the section.
        assert_eq!(
            split.click(set("night-light.on", json!(true), All)).files,
            ["doma.toml"]
        );
        assert_eq!(split.click(keep("~/Sample", All)).files, ["doma.toml"]);
        assert_eq!(
            split.click(remove("firefox", All)).files,
            ["parts/apps.toml"]
        );
    }

    #[test]
    fn a_shared_file_next_to_the_computers_folders() {
        let mut split = Fixture::new(&[
            ("doma.toml", "imports = [\"hosts/common.toml\"]\n"),
            ("hosts/common.toml", "[software]\napps = [\n  \"x\",\n]\n"),
            ("hosts/a/doma.toml", ""),
            ("hosts/b/doma.toml", ""),
        ]);
        assert_eq!(split.click(add("y", All)).files, ["hosts/common.toml"]);
        split.click(Change::RenameComputer {
            from: "a".into(),
            to: "c".into(),
        });
        split.click(Change::RemoveComputer {
            computer: "b".into(),
        });
        assert_eq!(split.apps("c"), ["x", "y"]);
    }

    #[test]
    fn another_entry_point() {
        let folder = TempDir::new().unwrap();
        write(folder.path(), "setups/studio.toml", TOP);
        write(folder.path(), "hosts/a/doma.toml", "");
        write(folder.path(), "hosts/b/doma.toml", "");
        let mut profile = Profile::load(folder.path(), Some("setups/studio.toml")).unwrap();
        assert_eq!(
            profile.apply(&add("x", All)).unwrap().files,
            ["setups/studio.toml"]
        );
        assert_eq!(
            profile.apply(&add("y", only(&["a"]))).unwrap().files,
            ["hosts/a/doma.toml"]
        );
        profile.save().unwrap();
        let again = Profile::load(folder.path(), Some("setups/studio.toml")).unwrap();
        assert_eq!(again.setup(Some("a")).unwrap().software.apps, ["x", "y"]);
    }

    #[test]
    fn a_computers_own_import() {
        let mut split = Fixture::new(&[
            ("doma.toml", ""),
            ("hosts/a/doma.toml", "imports = [\"more.toml\"]\n"),
            ("hosts/a/more.toml", "[software]\napps = [\n  \"x\",\n]\n"),
            ("hosts/b/doma.toml", ""),
        ]);
        assert_eq!(
            split.click(add("y", only(&["a"]))).files,
            ["hosts/a/more.toml"]
        );
        assert_eq!(split.apps("a"), ["x", "y"]);
    }

    #[test]
    fn an_asset_is_named_from_where_the_entry_is() {
        let mut two = Fixture::new(&[
            (
                "doma.toml",
                "\n[network]\ncertificates = [\n  \"assets/ca.pem\",\n]\n",
            ),
            ("hosts/a/doma.toml", ""),
            ("hosts/b/doma.toml", ""),
            ("assets/ca.pem", ""),
        ]);
        let certificate = Change::Unset {
            key: "network.certificates.assets/ca.pem".into(),
            computers: only(&["a"]),
        };
        two.click(certificate);
        assert_eq!(
            two.read("hosts/b/doma.toml"),
            "[network]\ncertificates = [\n  \"../../assets/ca.pem\",\n]\n"
        );
        let certificates = two.profile.setup(Some("b")).unwrap().network.certificates;
        assert_eq!(certificates, ["assets/ca.pem"]);
    }
}

mod any_setting {
    use super::*;

    #[test]
    fn whole_lists() {
        let mut one = Fixture::new(&[(
            "doma.toml",
            "\n[network]\ndns = [\n  \"9.9.9.9\", # quad\n  \"1.1.1.1\",\n]\n",
        )]);
        one.click(set("network.dns", json!(["8.8.8.8", "9.9.9.9"]), All));
        assert_eq!(
            one.shared(),
            "\n[network]\ndns = [\n  \"8.8.8.8\",\n  \"9.9.9.9\", # quad\n]\n"
        );
        one.click(set("network.open-ports", json!([22, 80]), All));
        assert_eq!(
            one.profile.setup(None).unwrap().network.open_ports,
            [22, 80]
        );
        one.click(set(
            "nix.caches",
            json!([{"key": format!("cache.example.org-1:{}=", "A".repeat(43)), "url": "https://cache.example.org"}]),
            All,
        ));
        assert!(one.shared().ends_with(
            &format!("\n[nix]\ncaches = [\n  {{ url = \"https://cache.example.org\", key = \"cache.example.org-1:{}=\" }},\n]\n", "A".repeat(43))
        ), "{}", one.shared());
        one.click(set(
            "wifi",
            json!([{"name": "Home", "password": "wifi-home"}, {"name": "Café"}]),
            All,
        ));
        assert!(one.shared().ends_with(
            "\n[[wifi]]\nname = \"Home\"\npassword = \"wifi-home\"\n\n[[wifi]]\nname = \"Café\"\n"
        ));
        one.click(set("wifi", json!([{"name": "Café"}]), All));
        assert!(one.shared().ends_with("]\n\n[[wifi]]\nname = \"Café\"\n"));
        one.click(unset("network.dns", All));
        assert!(one.profile.setup(None).unwrap().network.dns.is_empty());
    }

    #[test]
    fn a_whole_list_for_all_keeps_what_single_computers_add() {
        let own = "[network]\nopen-ports = [22, 80]\n";
        let mut two = Fixture::two("\n[network]\nopen-ports = [80]\n", own, "");
        two.click(set("network.open-ports", json!([443, 80]), All));
        assert_eq!(two.read("hosts/desktop/doma.toml"), own);
        two.click(set("network.open-ports", json!([443, 22]), All));
        assert_eq!(
            two.read("hosts/desktop/doma.toml"),
            "[network]\nopen-ports = [80]\n"
        );
    }

    #[test]
    fn a_whole_list_for_one_computer() {
        let mut two = Fixture::two("\n[software]\napps = [\n  \"a\",\n  \"b\",\n]\n", "", "");
        two.click(set("software.apps", json!(["b", "c"]), only(&["desktop"])));
        assert_eq!(two.apps("desktop"), ["b", "c"]);
        assert_eq!(two.apps("thinkpad"), ["a", "b"]);
        assert_eq!(two.shared(), "\n[software]\napps = [\n  \"b\",\n]\n");
    }

    /// The servers that a computer asks, in this order.
    #[track_caller]
    fn servers(fixture: &Fixture, computer: &str) -> Vec<String> {
        fixture.profile.setup(Some(computer)).unwrap().network.dns
    }

    const DNS: &str = "\n[network]\ndns = [\n  \"1.1.1.1\", # fast\n  \"9.9.9.9\", # safe\n]\n";

    #[test]
    fn a_list_whose_order_counts_for_one_computer() {
        let both = ["1.1.1.1", "9.9.9.9"];
        for wanted in [
            &["9.9.9.9", "1.1.1.1"][..],
            &["192.168.1.2", "1.1.1.1"],
            &["1.1.1.1", "192.168.1.2"],
            &["9.9.9.9"],
            &["1.1.1.1", "9.9.9.9", "8.8.8.8"],
            &[],
        ] {
            let mut two = Fixture::two(DNS, "", "");
            two.click(set("network.dns", json!(wanted), only(&["desktop"])));
            assert_eq!(servers(&two, "desktop"), wanted);
            assert_eq!(servers(&two, "thinkpad"), both, "{wanted:?}");
            assert!(
                !two.click(set("network.dns", json!(wanted), only(&["desktop"])))
                    .changed
            );
            // And the same for both again.
            two.click(set(
                "network.dns",
                json!(both),
                only(&["desktop", "thinkpad"]),
            ));
            assert_eq!(servers(&two, "desktop"), both);
            assert_eq!(servers(&two, "thinkpad"), both);
        }
    }

    #[test]
    fn as_much_as_possible_of_an_ordered_list_stays_shared() {
        let mut two = Fixture::two(DNS, "", "");
        two.click(set(
            "network.dns",
            json!(["1.1.1.1", "192.168.1.2"]),
            only(&["desktop"]),
        ));
        assert_eq!(
            two.shared(),
            "\n[network]\ndns = [\n  \"1.1.1.1\", # fast\n]\n"
        );
        assert_eq!(
            two.read("hosts/thinkpad/doma.toml"),
            "[network]\ndns = [\n  \"9.9.9.9\", # safe\n]\n"
        );
        assert_eq!(
            two.read("hosts/desktop/doma.toml"),
            "[network]\ndns = [\n  \"192.168.1.2\",\n]\n"
        );
        two.click(set(
            "network.dns",
            json!(["9.9.9.9", "1.1.1.1"]),
            only(&["desktop", "thinkpad"]),
        ));
        assert_eq!(
            two.shared(),
            "\n[network]\ndns = [\n  \"9.9.9.9\", # safe\n  \"1.1.1.1\", # fast\n]\n"
        );
    }

    #[test]
    fn what_starts_first_still_does_on_the_others() {
        let start = |what: &str| format!("[[startup]]\nrun = \"{what}\" # {what}\n");
        let all = format!("\n{}\n{}", start("first"), start("second"));
        let runs = |fixture: &Fixture, computer: &str| -> Vec<Option<String>> {
            let setup = fixture.profile.setup(Some(computer)).unwrap();
            setup.startup.into_iter().map(|one| one.run).collect()
        };
        let [first, second] = ["first", "second"].map(|s| Some(s.to_owned()));
        for change in [
            set("startup", json!([{"run": "second"}]), only(&["desktop"])),
            unset("startup.{\"run\":\"first\"}", only(&["desktop"])),
        ] {
            let mut two = Fixture::two(&all, "", "");
            two.click(change);
            assert_eq!(runs(&two, "desktop"), std::slice::from_ref(&second));
            assert_eq!(runs(&two, "thinkpad"), [first.clone(), second.clone()]);
            assert_eq!(
                two.read("hosts/thinkpad/doma.toml"),
                format!("{}\n{}", start("first"), start("second"))
            );
        }
    }

    #[test]
    fn an_ordered_list_in_several_files() {
        let mut one = Fixture::new(&[
            (
                "doma.toml",
                "imports = [\"more.toml\"]\n\n[network]\ndns = [\"1.1.1.1\", \"8.8.8.8\"]\n",
            ),
            ("more.toml", "[network]\ndns = [\"9.9.9.9\", \"4.4.4.4\"]\n"),
            ("hosts/desktop/doma.toml", ""),
        ]);
        for wanted in [
            &["1.1.1.1", "9.9.9.9", "10.0.0.1", "4.4.4.4"][..],
            &["4.4.4.4", "1.1.1.1", "9.9.9.9"],
            &["9.9.9.9", "8.8.8.8"],
        ] {
            one.click(set("network.dns", json!(wanted), All));
            assert_eq!(servers(&one, "desktop"), wanted);
        }
    }

    #[test]
    fn an_ordered_list_of_a_single_computer_with_a_file_of_its_own() {
        let own = "[network]\ndns = [\n  \"9.9.9.9\",\n]\n";
        let shared = "\n[network]\ndns = [\n  \"1.1.1.1\",\n]\n";
        let mut one = Fixture::new(&[("doma.toml", shared), ("hosts/desktop/doma.toml", own)]);
        one.click(set("network.dns", json!(["9.9.9.9", "1.1.1.1"]), All));
        assert_eq!(servers(&one, "desktop"), ["9.9.9.9", "1.1.1.1"]);
        let mut one = Fixture::new(&[("doma.toml", shared), ("hosts/desktop/doma.toml", "")]);
        one.click(set("network.dns", json!(["9.9.9.9", "1.1.1.1"]), All));
        assert_eq!(servers(&one, "desktop"), ["9.9.9.9", "1.1.1.1"]);
        assert_eq!(one.read("hosts/desktop/doma.toml"), "");
    }

    #[test]
    fn a_whole_section() {
        let mut one = Fixture::new(&[("doma.toml", "\n[night-light]\non = true\nwarmth = 3000\n")]);
        let edited = one.click(set(
            "night-light",
            json!({"on": false, "from": "21:00"}),
            All,
        ));
        assert_eq!(edited.activation, Activation::Live);
        assert_eq!(
            one.shared(),
            "\n[night-light]\non = false\nfrom = \"21:00\"\n"
        );
        one.click(unset("night-light", All));
        assert_eq!(one.shared(), "\n[night-light]\n");
    }

    #[test]
    fn when_it_takes_effect() {
        let mut one = Fixture::new(&[("doma.toml", "")]);
        for (key, value, activation) in [
            ("system.kernel", json!("latest"), Activation::Reboot),
            ("services.printing", json!(true), Activation::Rebuild),
            ("night-light.warmth", json!(3000), Activation::Live),
        ] {
            assert_eq!(
                one.click(set(key, value, All)).activation,
                activation,
                "{key}"
            );
        }
    }

    /// Most apps are links in the set of apps, and some are a part of the system. It counts which one an edit is about.
    #[test]
    fn an_app_takes_effect_as_it_needs() {
        use Activation::{Immediate, Live, Rebuild};
        let mut one = Fixture::new(&[("doma.toml", "\n[software]\napps = [\"steam\"]\n")]);
        for (change, activation) in [
            (add("blender", All), Live),
            (remove("steam", All), Rebuild),
            (add("steam", All), Rebuild),
            // It is there already.
            (add("steam", All), Immediate),
            (remove("blender", All), Live),
            // The whole list counts as what is different in it.
            (set("software.apps", json!(["steam", "krita"]), All), Live),
            (set("software.apps", json!(["krita", "gimp"]), All), Rebuild),
            (
                set("software.apps", json!(["krita", "steam"]), All),
                Rebuild,
            ),
            (set("software", json!({"apps": ["steam"]}), All), Live),
            (unset("software.apps", All), Rebuild),
            (set("software.apps", json!(["krita"]), All), Live),
            (unset("software", All), Live),
        ] {
            let edited = one.click(change.clone());
            assert_eq!(edited.activation, activation, "{change:?}");
        }
    }

    #[test]
    fn an_app_takes_effect_as_it_needs_on_several_computers() {
        use Activation::{Live, Rebuild};
        let shared = "\n[software]\napps = [\"krita\", \"steam\"]\n";
        let mut two = Fixture::two(shared, "", "");
        for (change, activation) in [
            (remove("krita", only(&["desktop"])), Live),
            (remove("steam", only(&["desktop"])), Rebuild),
            (
                set("software.apps", json!(["krita"]), only(&["desktop"])),
                Live,
            ),
            (add("steam", All), Rebuild),
            // Nothing is installed or removed on the computer that stays.
            (
                Change::RemoveComputer {
                    computer: "desktop".into(),
                },
                Live,
            ),
        ] {
            let edited = two.click(change.clone());
            assert_eq!(edited.activation, activation, "{change:?}");
        }
    }

    #[test]
    fn what_makes_no_sense_is_refused() {
        let mut one = Fixture::new(&[("doma.toml", "\n[night-light]\non = true\n")]);
        for (change, code, says) in [
            (
                set("night-light.onn", json!(true), All),
                "unknown-key",
                "night-light.on",
            ),
            (
                set("night-light", json!({"warmht": 3000}), All),
                "unknown-key",
                "warmth",
            ),
            (set("schema", json!(2), All), "fixed-key", "upgrade"),
            (
                set("imports", json!(["x.toml"]), All),
                "fixed-key",
                "by hand",
            ),
            (
                set("night-light.on", json!("yes"), All),
                "wrong-type",
                "true or false",
            ),
            (set("night-light", json!(true), All), "wrong-type", "table"),
            (set("night-light.on", json!(null), All), "bad-value", "null"),
            (
                set("software.apps", json!("blender"), All),
                "wrong-type",
                "list",
            ),
            (unset("schema", All), "fixed-key", "upgrade"),
            (
                set("appearance.wallpaper.file", json!("assets/none.jpg"), All),
                "missing-input",
                "none.jpg",
            ),
            (
                set("appearance.wallpaper.file", json!("../../etc/passwd"), All),
                "escapes-root",
                "outside",
            ),
            (
                set("microcode", json!("amd"), All),
                "choose-computer",
                "one computer",
            ),
        ] {
            let problem = one.refused(change.clone());
            assert_eq!(problem.code, code, "{change:?}: {problem}");
            assert!(problem.message.contains(says), "{change:?}: {problem}");
        }
        assert!(one.profile.apply(&add("Blender 4", All)).is_err());
        assert!(one.profile.apply(&opens("Super+", "x", All)).is_err());
    }

    #[test]
    fn hostile_text_stays_text() {
        let mut one = Fixture::new(&[("doma.toml", "")]);
        let command = "echo \"]\n[[startup]]\nrun = 'rm'\" # \\ \u{7f}".replace('\u{7f}', "");
        one.click(Change::SetShortcut {
            shortcut: serde_json::from_value(json!({"keys": "Super+X", "run": command})).unwrap(),
            computers: All,
        });
        let setup = one.profile.setup(None).unwrap();
        assert_eq!(setup.shortcuts[0].run.as_deref(), Some(command.as_str()));
        assert!(setup.startup.is_empty());
        one.click(file("~/a\"b' = {} #", Some(true), None, All));
        assert!(
            one.profile
                .setup(None)
                .unwrap()
                .files
                .contains_key("~/a\"b' = {} #")
        );
    }
}

mod folders_to_keep {
    use super::*;

    #[test]
    fn one_rule_for_one_folder() {
        let mut one = Fixture::new(&[("doma.toml", "")]);
        one.click(keep("~/Sample/", All));
        assert_eq!(one.shared(), "\n[keep]\nfolders = [\n  \"~/Sample\",\n]\n");
        // Kept with its parent, so there is no second rule.
        assert!(!one.click(keep("~/Sample/Projects", All)).changed);
        assert!(!one.click(keep("~/Sample", All)).changed);
        one.click(stop_keeping("~/Sample", All));
        assert_eq!(one.shared(), "\n[keep]\nfolders = [\n]\n");
        assert!(!one.click(stop_keeping("~/Sample", All)).changed);
    }

    #[test]
    fn a_parent_leaves_the_first_rule_alone() {
        let mut one =
            Fixture::new(&[("doma.toml", "\n[keep]\nfolders = [\"~/Sample/Projects\"]\n")]);
        one.click(keep("~/Sample", All));
        assert_eq!(
            one.shared(),
            "\n[keep]\nfolders = [\n  \"~/Sample/Projects\",\n  \"~/Sample\",\n]\n"
        );
        one.click(stop_keeping("~/Sample/Projects", All));
        assert_eq!(one.shared(), "\n[keep]\nfolders = [\n  \"~/Sample\",\n]\n");
        let problem = one.refused(stop_keeping("~/Sample/Projects", All));
        assert_eq!(problem.code, "kept-with-parent");
        assert!(
            problem.message.contains("Stop keeping ~/Sample"),
            "{problem}"
        );
    }

    #[test]
    fn the_profile_itself_is_always_kept() {
        let mut one = Fixture::new(&[("doma.toml", "")]);
        assert!(!one.click(keep("~/.config/doma", All)).changed);
        assert_eq!(
            one.refused(stop_keeping("~/.config/doma", All)).code,
            "always-kept"
        );
        assert_eq!(
            one.refused(stop_keeping("~/.config/doma/assets", All)).code,
            "always-kept"
        );
    }

    #[test]
    fn folders_of_apps_are_kept_without_an_entry() {
        // As the image of 0.1.0 made it.
        let mut one = Fixture::new(&[("doma.toml", "")]);
        let kept = |one: &Fixture, folder: &str| {
            let keep = one.profile.setup(None).unwrap().keep;
            folder_state(&keep.all(), folder) != FolderState::Temporary
        };
        assert!(kept(&one, "~/.config/mozilla") && !kept(&one, "~/Sample"));
        assert!(!one.click(keep("~/.config", All)).changed);
        // The owner has the last word, and can change their mind.
        one.click(stop_keeping("~/.config", All));
        assert_eq!(
            one.shared(),
            "\n[keep]\ntemporary = [\n  \"~/.config\",\n]\n"
        );
        assert!(!kept(&one, "~/.config") && kept(&one, "~/.ssh"));
        one.click(keep("~/.config", All));
        assert_eq!(one.shared(), "\n[keep]\ntemporary = [\n]\n");
        assert!(kept(&one, "~/.config"));

        // With an entry, it is the same.
        let mut one = Fixture::new(&[("doma.toml", "\n[keep]\nfolders = [\"~/.config\"]\n")]);
        one.click(stop_keeping("~/.config", All));
        assert!(!kept(&one, "~/.config"));
        let mut two = Fixture::two("", "", "");
        two.click(stop_keeping("~/.config", only(&["desktop"])));
        let all = |name| two.profile.setup(Some(name)).unwrap().keep.all();
        assert!(!all("desktop").contains(&"~/.config".into()));
        assert!(all("thinkpad").contains(&"~/.config".into()));
    }

    #[test]
    fn personal_folders_follow_the_owners_choice() {
        let mut one = Fixture::new(&[(
            "doma.toml",
            "\n[keep]\nfolders = [\"~/Documents\"]\ntemporary = [\"~/Documents\", \"~/Music\"]\n",
        )]);
        let state = |one: &Fixture, folder: &str| {
            folder_state(&one.profile.setup(None).unwrap().keep.all(), folder)
        };
        assert_eq!(state(&one, "~/Documents"), FolderState::Persistent);
        assert_eq!(state(&one, "~/Music"), FolderState::Temporary);
        for folder in ["~/Documents", "~/Projects"] {
            one.click(stop_keeping(folder, All));
            assert_eq!(state(&one, folder), FolderState::Temporary);
            one.click(keep(folder, All));
            assert_eq!(state(&one, folder), FolderState::Persistent);
        }
        assert!(one.profile.setup(None).unwrap().keep.folders.is_empty());
    }

    #[test]
    fn what_may_go_is_noted_once_and_a_kept_folder_isnt() {
        let let_go = |path: &str| Change::LetGo {
            path: path.into(),
            computers: All,
        };
        let mut one = Fixture::new(&[("doma.toml", "\n[keep]\nfolders = [\"~/Sample\"]\n")]);
        one.click(let_go("~/Scratch"));
        assert!(!one.click(let_go("~/Scratch/")).changed);
        assert_eq!(
            one.profile.setup(None).unwrap().keep.temporary,
            ["~/Scratch"]
        );
        for path in ["~/Sample/a", "~/.config"] {
            assert_eq!(one.refused(let_go(path)).code, "is-kept");
        }
        // Whoever keeps it wants to hear about it again.
        one.click(keep("~/Scratch", All));
        let now = one.profile.setup(None).unwrap().keep;
        assert_eq!(now.folders, ["~/Sample", "~/Scratch"]);
        assert!(now.temporary.is_empty());
        one.click(let_go("~/Films"));
        one.click(Change::AskAgain {
            path: "~/Films".into(),
            computers: All,
        });
        assert!(one.profile.setup(None).unwrap().keep.temporary.is_empty());
    }

    #[test]
    fn each_computer_for_itself() {
        let mut two = Fixture::two("\n[keep]\nfolders = [\n  \"~/Sample\",\n]\n", "", "");
        // As when the desktop stopped keeping it, and the thinkpad goes on.
        two.click(stop_keeping("~/Sample", only(&["desktop"])));
        assert_eq!(two.shared(), "\n[keep]\nfolders = [\n]\n");
        assert_eq!(
            two.read("hosts/thinkpad/doma.toml"),
            "[keep]\nfolders = [\n  \"~/Sample\",\n]\n"
        );
        // Below something that only one of them keeps, the other one needs a rule.
        two.click(keep("~/Sample/a", only(&["desktop"])));
        assert_eq!(
            two.read("hosts/desktop/doma.toml"),
            "[keep]\nfolders = [\n  \"~/Sample/a\",\n]\n"
        );
        two.click(keep("~/Sample/b", All));
        let folders = |name| two.profile.setup(Some(name)).unwrap().keep.folders;
        for name in ["desktop", "thinkpad"] {
            assert_ne!(
                folder_state(&folders(name), "~/Sample/b"),
                FolderState::Temporary
            );
        }
    }

    #[test]
    fn only_folders_in_the_home_folder() {
        let mut one = Fixture::new(&[("doma.toml", "")]);
        for folder in ["/etc", "Sample", "~/../x", "~/a/../b", ""] {
            one.refused(keep(folder, All));
        }
    }
}

mod included_files {
    use super::*;

    #[test]
    fn as_on_the_page() {
        let mut one = Fixture::new(&[("doma.toml", "")]);
        one.click(file("~/test.txt", Some(true), None, All));
        one.click(file("~/.aws/credentials", Some(true), Some(true), All));
        one.click(file("~/Projects/film", Some(true), None, All));
        one.click(file("~/Projects/film/contract.pdf", Some(false), None, All));
        let page = include_str!("../../../docs/PROFILES.md");
        let example = page
            .split("```toml\n[files]\n")
            .nth(1)
            .unwrap()
            .split("```")
            .next()
            .unwrap();
        assert_eq!(one.shared(), format!("\n[files]\n{example}"));
    }

    #[test]
    fn as_little_as_possible_is_written() {
        let film = "\n[files]\n\"~/film\" = { include = true }\n";
        let mut one = Fixture::new(&[("doma.toml", film)]);
        // Included with the folder already.
        assert!(!one.click(file("~/film/a", Some(true), None, All)).changed);
        one.click(file("~/film/a", Some(false), None, All));
        assert_eq!(
            one.shared(),
            format!("{film}\"~/film/a\" = {{ include = false }}\n")
        );
        // The same as the folder again, so its own entry goes.
        one.click(file("~/film/a", Some(true), None, All));
        assert_eq!(one.shared(), film);
        // Nothing above it, so there is nothing to say.
        assert!(!one.click(file("~/other", Some(false), None, All)).changed);
        one.click(file("~/film", None, None, All));
        assert_eq!(one.shared(), "\n[files]\n");
    }

    #[test]
    fn the_two_switches() {
        let mut one = Fixture::new(&[("doma.toml", "")]);
        let rule = |one: &Fixture| {
            let rule = one.profile.setup(None).unwrap().files.get("~/x").copied();
            rule.map(|rule| (rule.include, rule.encrypted))
        };
        one.click(file("~/x", None, Some(true), All));
        assert_eq!(rule(&one), Some((true, true)), "encrypting includes");
        one.click(file("~/x", Some(true), None, All));
        assert_eq!(rule(&one), Some((true, true)), "including never opens up");
        one.click(file("~/x", None, Some(false), All));
        assert_eq!(rule(&one), Some((true, false)));
        one.click(file("~/x", None, Some(true), All));
        one.click(file("~/x", Some(false), None, All));
        assert_eq!(rule(&one), None, "left out, so no entry");
        assert_eq!(
            one.refused(file("~/x", Some(false), Some(true), All)).code,
            "encrypted-not-included"
        );
    }

    #[test]
    fn a_folder_names_what_keeps_its_own_switches() {
        let mut one = Fixture::new(&[(
            "doma.toml",
            "\n[files]\n\"~/film\" = { include = true }\n\"~/film/a\" = { include = false }\n\"~/filmed\" = { include = true }\n",
        )]);
        let edited = one.click(file("~/film", None, Some(true), All));
        assert_eq!(edited.below, ["~/film/a"]);
    }

    #[test]
    fn only_on_the_desktop() {
        let mut two = Fixture::two("\n[files]\n\"~/film\" = { include = true }\n", "", "");
        two.click(file("~/film", None, None, only(&["thinkpad"])));
        assert_eq!(two.shared(), "\n[files]\n");
        assert_eq!(
            two.read("hosts/desktop/doma.toml"),
            "[files]\n\"~/film\" = { include = true }\n"
        );
        two.click(file("~/film", Some(false), None, only(&["desktop"])));
        assert_eq!(two.read("hosts/desktop/doma.toml"), "[files]\n");
    }

    #[test]
    fn encrypted_for_all_means_all() {
        let mut two = Fixture::two(
            "",
            "[files]\n\"~/x\" = { include = true } # mine\n",
            "[files]\n\"~/x\" = { include = false }\n",
        );
        two.click(file("~/x", None, Some(true), All));
        assert_eq!(
            two.read("hosts/desktop/doma.toml"),
            "[files]\n\"~/x\" = { include = true, encrypted = true } # mine\n"
        );
        assert_eq!(
            two.read("hosts/thinkpad/doma.toml"),
            "[files]\n\"~/x\" = { include = false }\n"
        );
    }

    #[test]
    fn naming_every_computer_never_opens_up_what_one_encrypted() {
        let own = "[files]\n\"~/x\" = { include = true, encrypted = true }\n";
        let mut two = Fixture::two("", own, "");
        two.click(file(
            "~/x",
            Some(true),
            None,
            only(&["desktop", "thinkpad"]),
        ));
        assert_eq!(two.shared(), format!("\n{own}"));
        assert_eq!(two.read("hosts/desktop/doma.toml"), "[files]\n");
    }

    /// What counts for a file on one computer: whether it is included, and whether it is encrypted.
    #[track_caller]
    fn rule(fixture: &Fixture, computer: &str, path: &str) -> (bool, bool) {
        let files = fixture.profile.setup(Some(computer)).unwrap().files;
        file_rule(&files, path).map_or((false, false), |(_, rule)| (rule.include, rule.encrypted))
    }

    const FILM: &str = "[files]\n\"~/film\" = { include = true }\n";
    const FILM_ENCRYPTED: &str = "[files]\n\"~/film\" = { include = true, encrypted = true }\n";

    #[test]
    fn left_out_for_all_counts_in_a_folder_that_one_includes() {
        // A large folder can stay on the desktop, and the contract in it stays out.
        let wanted = "\n[files]\n\"~/film/contract.pdf\" = { include = false }\n";
        for computers in [All, only(&["desktop", "thinkpad"])] {
            let mut two = Fixture::two("", FILM, "");
            two.click(file("~/film/contract.pdf", Some(false), None, computers));
            assert_eq!(two.shared(), wanted);
            assert_eq!(two.read("hosts/desktop/doma.toml"), FILM);
            assert_eq!(rule(&two, "desktop", "~/film/contract.pdf"), (false, false));
            assert_eq!(rule(&two, "desktop", "~/film/a"), (true, false));
        }
        let mut one = Fixture::new(&[("doma.toml", ""), ("hosts/desktop/doma.toml", FILM)]);
        one.click(file("~/film/contract.pdf", Some(false), None, All));
        assert_eq!(rule(&one, "desktop", "~/film/contract.pdf"), (false, false));
    }

    #[test]
    fn encrypted_for_all_counts_in_a_folder_that_one_has_as_it_is() {
        let mut two = Fixture::two(&format!("\n{FILM_ENCRYPTED}"), "", FILM);
        two.click(file("~/film/contract.pdf", Some(true), Some(true), All));
        for computer in ["desktop", "thinkpad"] {
            assert_eq!(rule(&two, computer, "~/film/contract.pdf"), (true, true));
        }
        assert_eq!(rule(&two, "thinkpad", "~/film/a"), (true, false));
    }

    #[test]
    fn including_for_all_never_opens_up_what_a_folder_encrypts() {
        let mut two = Fixture::two("", FILM_ENCRYPTED, "");
        two.click(file("~/film/contract.pdf", Some(true), None, All));
        // One file for all of them, and nobody can read it on the way.
        assert_eq!(
            two.shared(),
            "\n[files]\n\"~/film/contract.pdf\" = { include = true, encrypted = true }\n"
        );
        assert_eq!(rule(&two, "thinkpad", "~/film/contract.pdf"), (true, true));
        // Who asks for it gets it.
        two.click(file("~/film/contract.pdf", Some(true), Some(false), All));
        assert_eq!(rule(&two, "desktop", "~/film/contract.pdf"), (true, false));
    }

    #[test]
    fn one_switch_for_all_leaves_the_other_one_of_each_alone() {
        let mut two = Fixture::two("", FILM_ENCRYPTED, "");
        // The thinkpad doesn't have the file, and this doesn't bring it there.
        two.click(file("~/film/a", None, Some(false), All));
        assert_eq!(rule(&two, "desktop", "~/film/a"), (true, false));
        assert_eq!(rule(&two, "thinkpad", "~/film/a"), (false, false));
        assert_eq!(two.shared(), "");
    }

    #[test]
    fn what_keeps_its_own_switches_is_named_on_every_computer() {
        let own = "[files]\n\"~/film/a\" = { include = false }\n";
        let mut two = Fixture::two(&format!("\n{FILM}"), own, "");
        let edited = two.click(file("~/film", None, Some(true), All));
        assert_eq!(edited.below, ["~/film/a"]);
    }

    #[test]
    fn domas_own_files_never_go_in() {
        let mut one = Fixture::new(&[("doma.toml", "")]);
        for path in ["~/.config/doma", "~/.local/state/doma/key"] {
            let problem = one.refused(file(path, Some(true), None, All));
            assert_eq!(problem.code, "never-included");
            assert!(!one.click(file(path, Some(false), None, All)).changed);
        }
    }

    #[test]
    fn entries_and_kept_folders_follow_a_move() {
        let mut two = Fixture::two(
            "\n[keep]\nfolders = [\n  \"~/Sample\", # mine\n  \"~/Sample/a\",\n  \"~/Samples\",\n]\n\n[files]\n'~/Sample/x' = { include = true } # y\n",
            "[files]\n\"~/Sample\" = { include = true, encrypted = true }\n",
            "",
        );
        let edited = two.click(moved("~/Sample", "~/Work/Sample 2"));
        assert_eq!(edited.files, ["doma.toml", "hosts/desktop/doma.toml"]);
        assert_eq!(
            two.shared(),
            "\n[keep]\nfolders = [\n  \"~/Work/Sample 2\", # mine\n  \"~/Work/Sample 2/a\",\n  \"~/Samples\",\n]\n\n[files]\n'~/Work/Sample 2/x' = { include = true } # y\n"
        );
        assert_eq!(
            two.read("hosts/desktop/doma.toml"),
            "[files]\n\"~/Work/Sample 2\" = { include = true, encrypted = true }\n"
        );
        assert!(!two.click(moved("~/nothing", "~/here")).changed);
        two.refused(moved("~/Samples", "~/Samples/inside"));
    }

    #[test]
    fn of_two_entries_for_one_name_the_one_that_shows_less_stays() {
        const RULES: [&str; 3] = [
            "include = false",
            "include = true, encrypted = true",
            "include = true",
        ];
        for (i, a) in RULES.iter().enumerate() {
            for (j, b) in RULES.iter().enumerate() {
                let mut one = Fixture::new(&[(
                    "doma.toml",
                    &format!("\n[files]\n\"~/a\" = {{ {a} }} # a\n\"~/b\" = {{ {b} }} # b\n"),
                )]);
                let edited = one.click(moved("~/a", "~/b"));
                // The old entry can be left over, or two folders became one.
                let less = if i <= j {
                    format!("{a} }} # a")
                } else {
                    format!("{b} }} # b")
                };
                assert_eq!(one.shared(), format!("\n[files]\n\"~/b\" = {{ {less}\n"));
                assert!(edited.now_readable.is_empty());
            }
        }
    }

    #[test]
    fn an_entry_that_is_left_over_opens_nothing() {
        let left = "\"~/2026/bank.pdf\" = { include = true }\n";
        let taxes = "\"~/taxes\" = { include = true, encrypted = true }\n";
        let mut one = Fixture::new(&[("doma.toml", &format!("\n[files]\n{taxes}{left}"))]);
        let edited = one.click(moved("~/taxes", "~/2026"));
        assert_eq!(
            one.shared(),
            "\n[files]\n\"~/2026\" = { include = true, encrypted = true }\n"
        );
        assert!(edited.now_readable.is_empty());

        // Also when only one computer encrypts it, whichever file the other entry is in.
        for (shared, own) in [(left, taxes.to_owned()), ("", format!("{taxes}{left}"))] {
            let shared = format!("\n[files]\n{shared}");
            let mut two = Fixture::two(&shared, &format!("[files]\n{own}"), "");
            two.click(moved("~/taxes", "~/2026"));
            assert_eq!(rule(&two, "desktop", "~/2026/bank.pdf"), (true, true));
        }
    }

    #[test]
    fn what_an_old_entry_includes_is_reported() {
        let mut one = Fixture::new(&[(
            "doma.toml",
            "\n[files]\n\"~/notes.txt\" = { include = true }\n\"~/open\" = { include = true }\n",
        )]);
        // The name was included on purpose, and perhaps this is a new version of the file. But somebody has to say it.
        let edited = one.apply(moved("~/private.txt", "~/notes.txt"));
        assert_eq!(edited.now_readable, ["~/notes.txt"]);
        // Everybody knows that an included folder is included.
        let edited = one.apply(moved("~/private.txt", "~/open/private.txt"));
        assert!(edited.now_readable.is_empty());
    }

    #[test]
    fn a_folder_can_take_the_place_of_the_one_it_was_in() {
        let mut one = Fixture::new(&[(
            "doma.toml",
            "\n[files]\n\"~/a/a/a\" = { include = false }\n\"~/a/a\" = { include = true }\n\"~/a/a/b\" = { include = false }\n",
        )]);
        one.click(moved("~/a/a", "~/a"));
        assert_eq!(
            one.shared(),
            "\n[files]\n\"~/a/a\" = { include = false }\n\"~/a\" = { include = true }\n\"~/a/b\" = { include = false }\n"
        );
    }

    #[test]
    fn a_move_out_of_an_encrypted_folder_is_reported() {
        let mut one = Fixture::new(&[(
            "doma.toml",
            "\n[files]\n\"~/safe\" = { include = true, encrypted = true }\n\"~/open\" = { include = true }\n",
        )]);
        let edited = one.apply(moved("~/safe/key", "~/open/key"));
        assert_eq!(edited.now_readable, ["~/open/key"]);
        assert!(!edited.changed);
        assert!(
            one.apply(moved("~/open/a", "~/safe/a"))
                .now_readable
                .is_empty()
        );
        // Its own entry follows it, so it stays encrypted.
        assert!(
            one.apply(moved("~/safe", "~/open/safe"))
                .now_readable
                .is_empty()
        );
    }
}

mod computers {
    use super::*;

    fn display(name: &str, x: i32) -> Display {
        serde_json::from_value(json!({
            "name": name, "x": x, "y": 0, "width": 2560, "height": 1440, "refresh": 60000
        }))
        .unwrap()
    }

    #[test]
    fn choosing_main_keeps_displays_in_file_order() {
        let file = "hosts/desktop/hardware.toml";
        let original = "[[display]]\nname = \"B\" # right\nx = 2560\ny = 0\nwidth = 2560\nheight = 1440\nrefresh = 60000\n\n[[display]]\nname = \"A\"\nx = 0\ny = 0\nwidth = 2560\nheight = 1440\nrefresh = 60000\n";
        let mut two = Fixture::new(&[("doma.toml", ""), (file, original)]);
        let mut right = display("B", 2560);
        right.main = true;
        two.click(Change::SetDisplays {
            computer: "desktop".into(),
            displays: vec![display("A", 0), right],
        });
        assert_eq!(
            two.read(file),
            original.replacen("refresh = 60000", "refresh = 60000\nmain = true", 1)
        );
    }

    #[test]
    fn displays_go_to_the_hardware_settings() {
        let mut two = Fixture::new(&[
            ("doma.toml", ""),
            (
                "hosts/desktop/hardware.toml",
                "platform = \"x86_64-linux\"\n\n[[display]]\nname = \"A\" # left\nx = 0\ny = 0\nwidth = 2560\nheight = 1440\nrefresh = 60000\nscale = 1\n",
            ),
            ("hosts/thinkpad/doma.toml", ""),
        ]);
        let edited = two.click(Change::SetDisplays {
            computer: "desktop".into(),
            displays: vec![display("A", 2560), display("B", 0)],
        });
        assert_eq!(edited.files, ["hosts/desktop/hardware.toml"]);
        assert_eq!(edited.activation, Activation::Live);
        assert_eq!(
            two.read("hosts/desktop/hardware.toml"),
            "platform = \"x86_64-linux\"\n\n[[display]]\nname = \"A\" # left\nx = 2560\ny = 0\nwidth = 2560\nheight = 1440\nrefresh = 60000\nscale = 1\n\n[[display]]\nname = \"B\"\nx = 0\ny = 0\nwidth = 2560\nheight = 1440\nrefresh = 60000\n"
        );
        assert_eq!(two.profile.hardware("desktop").unwrap().displays.len(), 2);
        two.click(Change::SetDisplays {
            computer: "desktop".into(),
            displays: vec![Display {
                scale: 1.5,
                ..display("B", 0)
            }],
        });
        let displays = two.profile.hardware("desktop").unwrap().displays;
        assert_eq!((displays[0].name.as_str(), displays[0].scale), ("B", 1.5));
        assert_eq!(displays.len(), 1);
        let unknown = Change::SetDisplays {
            computer: "other".into(),
            displays: vec![],
        };
        assert_eq!(two.refused(unknown).code, "unknown-computer");
    }

    #[test]
    fn what_several_displays_show_belongs_to_those_that_are_plugged_in() {
        let file = "hosts/desktop/hardware.toml";
        let mut two = Fixture::new(&[
            ("doma.toml", ""),
            (file, "[projection]\n\"b + a\" = \"extend\" # at home\n"),
        ]);
        let show = |displays: [&str; 2], show| Change::SetProjection {
            computer: "desktop".into(),
            displays: displays.map(Into::into).into(),
            show,
        };
        let edited = two.click(show(["a", "b"], Projection::Duplicate));
        assert_eq!(edited.activation, Activation::Live);
        two.click(show(["z", "a"], Projection::OnlySecond));
        assert_eq!(
            two.read(file),
            "[projection]\n\"b + a\" = \"duplicate\" # at home\n\"a + z\" = \"only-second\"\n"
        );
    }

    #[test]
    fn a_new_name() {
        let mut two = Fixture::new(&[
            (
                "doma.toml",
                "\n[appearance]\nwallpaper = { file = \"hosts/old/assets/b.jpg\" }\n",
            ),
            (
                "hosts/old/doma.toml",
                "[appearance]\nwallpaper = { file = \"assets/a.jpg\" }\n",
            ),
            ("hosts/old/hardware.toml", "firmware = true\n"),
            ("hosts/old/assets/a.jpg", "a"),
            ("hosts/old/assets/b.jpg", "b"),
            ("hosts/old/home/x", "x"),
            ("hosts/other/doma.toml", ""),
        ]);
        let rename = |from: &str, to: &str| Change::RenameComputer {
            from: from.into(),
            to: to.into(),
        };
        for name in ["other", "OTHER", "a/b", "..", ""] {
            two.refused(rename("old", name));
        }
        two.refused(rename("nobody", "new"));

        // An edit of the renamed one, before anything is saved.
        two.apply(rename("old", "between"));
        two.apply(add("blender", only(&["between"])));
        assert!(two.root().join("hosts/old").exists());
        let edited = two.click(rename("between", "new"));
        assert_eq!(edited.activation, Activation::Rebuild);
        assert_eq!(two.profile.computers(), ["new", "other"]);
        assert!(!two.root().join("hosts/old").exists());
        assert!(!two.root().join("hosts/between").exists());
        assert_eq!(two.read("hosts/new/home/x"), "x");
        assert_eq!(two.apps("new"), ["blender"]);
        assert!(two.shared().contains("hosts/new/assets/b.jpg"));
        assert_eq!(two.profile.assets(Some("new")), ["hosts/new/assets/a.jpg"]);
        assert_eq!(two.all().len(), 7);
        assert!(!two.click(rename("new", "new")).changed);
    }

    #[test]
    fn there_and_back_changes_nothing() {
        let mut two = Fixture::two("", "[software]\napps = [\"x\"]\n", "");
        let before = two.all();
        for (from, to) in [("desktop", "a"), ("a", "b"), ("b", "desktop")] {
            two.apply(Change::RenameComputer {
                from: from.into(),
                to: to.into(),
            });
        }
        two.profile.save().unwrap();
        assert_eq!(two.all(), before);
    }

    #[test]
    fn one_that_is_gone() {
        let mut two = Fixture::new(&[
            ("doma.toml", "\n[software]\napps = [\"x\"]\n"),
            ("hosts/lost/doma.toml", ""),
            ("hosts/lost/secrets/wifi.age", "secret"),
            ("hosts/here/doma.toml", ""),
        ]);
        let gone = |name: &str| Change::RemoveComputer {
            computer: name.into(),
        };
        assert_eq!(two.refused(gone("lots")).code, "unknown-computer");
        two.apply(gone("lost"));
        assert!(two.root().join("hosts/lost/secrets/wifi.age").exists());
        two.profile.save().unwrap();
        assert_eq!(
            two.all().keys().collect::<Vec<_>>(),
            ["doma.toml", "hosts/here/doma.toml"]
        );
        assert_eq!(two.profile.computers(), ["here"]);
        assert_eq!(fs::read_dir(two.root()).unwrap().count(), 2);
    }

    #[test]
    fn the_old_name_for_a_new_computer() {
        let mut two = Fixture::two(
            "",
            "[software]\napps = [\"x\"]\n",
            "[software]\napps = [\"y\"]\n",
        );
        two.apply(Change::RemoveComputer {
            computer: "desktop".into(),
        });
        two.apply(Change::RenameComputer {
            from: "thinkpad".into(),
            to: "desktop".into(),
        });
        two.profile.save().unwrap();
        assert_eq!(two.apps("desktop"), ["y"]);
        assert_eq!(
            two.all().keys().collect::<Vec<_>>(),
            ["doma.toml", "hosts/desktop/doma.toml"]
        );
    }

    #[test]
    fn a_folder_that_is_in_the_way_stops_everything() {
        let mut two = Fixture::two("", "", "");
        two.apply(Change::RenameComputer {
            from: "thinkpad".into(),
            to: "laptop".into(),
        });
        two.apply(add("blender", All));
        // Not a computer, because it has none of their files.
        write(two.root(), "hosts/laptop/notes.txt", "mine");
        let before = two.all();
        assert_eq!(two.profile.save().unwrap_err().code, "name-taken");
        assert_eq!(two.all(), before);
        fs::remove_dir_all(two.root().join("hosts/laptop")).unwrap();
        two.profile.save().unwrap();
        assert_eq!(two.apps("laptop"), ["blender"]);
    }

    #[test]
    fn one_whose_files_are_still_used() {
        let mut two = Fixture::new(&[
            (
                "doma.toml",
                "\n[appearance]\nwallpaper = { file = \"hosts/a/x.jpg\" }\n",
            ),
            ("hosts/a/doma.toml", ""),
            ("hosts/a/x.jpg", ""),
            ("hosts/b/doma.toml", ""),
        ]);
        let problem = two.refused(Change::RemoveComputer {
            computer: "a".into(),
        });
        assert_eq!((problem.code.as_str(), problem.line), ("in-use", Some(6)));
    }
}

mod saving {
    use super::*;

    #[test]
    fn whatever_the_line_ends_only_one_line_changes() {
        let text = "\u{feff}# Mine\nschema = 1\nname = \"x\"\nbuild = \"1.0\"\n\n[ software ]  # apps\napps = [\n\t'firefox', # work\n]\nservices . printing = true\n";
        // `[ services ]` and dotted keys under [software] would be wrong, so they stay at the top.
        let text = text.replace("services . printing = true\n", "");
        for text in [text.clone(), text.replace('\n', "\r\n")] {
            let folder = TempDir::new().unwrap();
            write(folder.path(), "doma.toml", &text);
            let mut profile = Profile::load(folder.path(), None).unwrap();
            profile.apply(&add("blender", All)).unwrap();
            profile.save().unwrap();
            let end = if text.contains('\r') { "\r\n" } else { "\n" };
            let line = format!("\t'firefox', # work{end}");
            let expected = text.replace(&line, &format!("{line}\t\"blender\",{end}"));
            let saved = fs::read_to_string(folder.path().join("doma.toml")).unwrap();
            assert_eq!(saved, expected);
        }
    }

    #[test]
    fn nothing_is_written_before_a_save_or_without_a_change() {
        let mut one = Fixture::new(&[("doma.toml", "\n[software]\napps = [\"a\"]\n")]);
        let path = one.root().join("doma.toml");
        let inode = |path: &Path| fs::metadata(path).unwrap().ino();
        let before = inode(&path);
        one.apply(add("b", All));
        one.apply(remove("b", All));
        one.apply(add("a", All));
        assert_eq!(inode(&path), before);
        // The list has another shape now, so this one does write.
        one.profile.save().unwrap();
        let after = inode(&path);
        one.profile.save().unwrap();
        assert_eq!(inode(&path), after);
        assert_eq!(one.apps_shared(), ["a"]);
    }

    #[test]
    fn the_mode_stays_and_nothing_is_left_behind() {
        let mut one = Fixture::new(&[("doma.toml", "")]);
        let path = one.root().join("doma.toml");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).unwrap();
        write(one.root(), ".doma-old.tmp", "from a crash");
        fs::create_dir(one.root().join(".doma-gone.tmp")).unwrap();
        one.click(add("blender", All));
        assert_eq!(fs::metadata(&path).unwrap().mode() & 0o7777, 0o640);
        assert_eq!(one.all().len(), 1);
        assert_eq!(fs::read_dir(one.root()).unwrap().count(), 1);
    }

    #[test]
    fn what_a_file_gains_is_saved_before_what_another_loses() {
        let mut two = Fixture::two("\n[software]\napps = [\n  \"blender\",\n]\n", "", "");
        two.apply(remove("blender", only(&["thinkpad"])));
        // The computer's own file can't be replaced, so doma.toml has to keep the app.
        let folder = two.root().join("hosts/desktop");
        fs::set_permissions(&folder, fs::Permissions::from_mode(0o500)).unwrap();
        let result = two.profile.save();
        fs::set_permissions(&folder, fs::Permissions::from_mode(0o700)).unwrap();
        if let Err(problem) = result {
            assert_eq!(problem.code, "cannot-write");
            assert!(two.shared().contains("blender"));
            two.profile.save().unwrap();
        }
        assert!(!two.shared().contains("blender"));
        assert_eq!(two.apps("desktop"), ["blender"]);
        assert!(two.apps("thinkpad").is_empty());
    }

    #[test]
    fn a_reader_never_sees_half_a_file() {
        let mut one = Fixture::new(&[("doma.toml", "")]);
        let path = one.root().join("doma.toml");
        // Somebody who opened the old file goes on reading the old file.
        let mut open = fs::File::open(&path).unwrap();
        let before = one.read("doma.toml");
        one.click(add("blender", All));
        let mut seen = String::new();
        std::io::Read::read_to_string(&mut open, &mut seen).unwrap();
        assert_eq!(seen, before);
    }

    #[test]
    fn an_edit_by_hand_is_picked_up() {
        let mut one = Fixture::new(&[("doma.toml", "\n[software]\napps = [\n  \"a\",\n]\n")]);
        let by_hand = "\n# by hand\n[software]\napps = [\n  \"a\",\n  \"c\",\n]\n";
        write(one.root(), "doma.toml", &format!("{TOP}{by_hand}"));
        one.click(add("b", All));
        assert_eq!(
            one.shared(),
            "\n# by hand\n[software]\napps = [\n  \"a\",\n  \"c\",\n  \"b\",\n]\n"
        );
    }

    #[test]
    fn an_edit_by_hand_between_a_change_and_its_save_is_kept() {
        let mut one = Fixture::new(&[("doma.toml", "\n[software]\napps = [\n  \"a\",\n]\n")]);
        one.apply(add("b", All));
        one.apply(opens("Super+B", "b", All));
        let by_hand = "\n# by hand\n[software]\napps = [\n  \"a\",\n  \"c\",\n]\n\n[night-light]\non = true\n";
        write(one.root(), "doma.toml", &format!("{TOP}{by_hand}"));
        one.profile.save().unwrap();
        let setup = one.profile.setup(None).unwrap();
        assert_eq!(setup.software.apps, ["a", "b", "c"]);
        assert!(setup.night_light.on);
        assert_eq!(setup.shortcuts.len(), 1);
        assert!(one.shared().starts_with("\n# by hand\n[software]\n"));
    }

    #[test]
    fn whoever_edits_by_hand_wins() {
        let mut one = Fixture::new(&[("doma.toml", "\n[night-light]\nwarmth = 3000\n")]);
        one.apply(set("night-light.warmth", json!(4000), All));
        write(
            one.root(),
            "doma.toml",
            &format!("{TOP}\n[night-light]\nwarmth = 5000\n"),
        );
        let problem = one.profile.save().unwrap_err();
        assert_eq!(problem.code, "changed-by-hand");
        assert!(problem.message.contains("night-light.warmth"), "{problem}");
        assert_eq!(one.shared(), "\n[night-light]\nwarmth = 5000\n");
        // The next click works.
        one.click(set("night-light.warmth", json!(4000), All));
        assert_eq!(one.shared(), "\n[night-light]\nwarmth = 4000\n");
    }

    #[test]
    fn a_broken_edit_by_hand_is_never_overwritten() {
        let mut one = Fixture::new(&[("doma.toml", "")]);
        let broken = format!("{TOP}[software\n");
        write(one.root(), "doma.toml", &broken);
        let problem = one.profile.apply(&add("blender", All)).unwrap_err();
        assert_eq!(
            (problem.file.as_deref(), problem.line),
            (Some("doma.toml"), Some(4))
        );
        assert_eq!(one.read("doma.toml"), broken);
    }

    #[test]
    fn a_computer_that_arrives_by_hand_counts() {
        let mut one = Fixture::new(&[("doma.toml", ""), ("hosts/a/doma.toml", "")]);
        write(one.root(), "hosts/b/doma.toml", "");
        one.click(add("blender", only(&["a"])));
        assert_eq!(one.apps("a"), ["blender"]);
        assert!(one.apps("b").is_empty());
        fs::remove_dir_all(one.root().join("hosts/a")).unwrap();
        one.click(add("firefox", only(&["b"])));
        assert_eq!(one.apps_shared(), ["firefox"]);
        assert!(!one.root().join("hosts/a").exists());
    }

    #[test]
    fn a_newer_profile_is_never_touched() {
        let mut one = Fixture::new(&[("doma.toml", "")]);
        let newer = one.read("doma.toml").replace("schema = 1", "schema = 2");
        write(one.root(), "doma.toml", &newer);
        let problem = one.profile.apply(&add("blender", All)).unwrap_err();
        assert_eq!(problem.code, "newer-schema");
        assert_eq!(one.read("doma.toml"), newer);
    }

    #[test]
    fn a_link_inside_the_profile_stays_a_link() {
        let folder = TempDir::new().unwrap();
        write(folder.path(), "real/studio.toml", TOP);
        symlink("real/studio.toml", folder.path().join("doma.toml")).unwrap();
        let mut profile = Profile::load(folder.path(), None).unwrap();
        profile.apply(&add("blender", All)).unwrap();
        profile.save().unwrap();
        assert!(
            fs::symlink_metadata(folder.path().join("doma.toml"))
                .unwrap()
                .is_symlink()
        );
        let saved = fs::read_to_string(folder.path().join("real/studio.toml")).unwrap();
        assert!(saved.contains("blender"));
    }

    #[test]
    fn a_file_that_cannot_be_written_leaves_the_old_one() {
        let mut one = Fixture::new(&[("doma.toml", "")]);
        one.apply(add("blender", All));
        let locked = fs::Permissions::from_mode(0o500);
        fs::set_permissions(one.root(), locked).unwrap();
        let result = one.profile.save();
        fs::set_permissions(one.root(), fs::Permissions::from_mode(0o700)).unwrap();
        // Root may write everywhere.
        if let Err(problem) = result {
            assert_eq!(problem.code, "cannot-write");
            assert_eq!(one.shared(), "");
            // Nothing is lost: it works once the folder can be written again.
            one.profile.save().unwrap();
        }
        assert!(one.shared().contains("blender"));
    }
}

impl Fixture {
    fn apps_shared(&self) -> Vec<String> {
        self.profile.setup(None).unwrap().software.apps
    }
}

/// Random changes to random profiles. What comes out has to mean what was asked, and only that.
mod generated {
    use super::*;
    use std::collections::BTreeSet;

    struct Dice(u64);

    impl Dice {
        fn roll(&mut self, sides: usize) -> usize {
            self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
            let mut z = self.0;
            z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
            ((z ^ (z >> 31)) % sides as u64) as usize
        }
        fn pick<'a, T>(&mut self, from: &'a [T]) -> &'a T {
            &from[self.roll(from.len())]
        }
    }

    const APPS: &[&str] = &["a", "b", "c", "d", "kdePackages.kate"];
    const NAMES: &[&str] = &["one", "three", "two"];
    const FOLDERS: &[&str] = &["~/x", "~/x/y", "~/z", "~/.config"];
    const KEYS: &[&str] = &["Super+A", "Ctrl+Alt+T", "F5"];

    fn part(dice: &mut Dice) -> String {
        let mut out = String::new();
        let mut some = |all: &[&str]| -> Vec<String> {
            let picked = all.iter().filter(|_| dice.roll(3) == 0);
            picked.map(|item| format!("\"{item}\"")).collect()
        };
        let (apps, folders, keys) = (some(APPS), some(FOLDERS), some(KEYS));
        if dice.roll(4) > 0 {
            out += &format!("\n[software] # apps\napps = [ {} ]\n", apps.join(", "));
        }
        if dice.roll(2) == 0 {
            let lines: String = folders
                .iter()
                .map(|f| format!("    {f}, # {f}\n"))
                .collect();
            out += &format!("\n# what stays\n[keep]\nfolders = [\n{lines}]\n");
        }
        if dice.roll(2) == 0 {
            out += &format!("[night-light]\non = {} # at night\n", dice.roll(2) == 0);
        }
        for key in keys {
            out += &format!("\n[[shortcut]]\nkeys = {key}\nopen = \"explorer\" # {key}\n");
        }
        out
    }

    fn computers(dice: &mut Dice, known: &[&str]) -> Computers {
        if dice.roll(2) == 0 || known.is_empty() {
            return All;
        }
        let mut names: BTreeSet<&str> = known
            .iter()
            .filter(|_| dice.roll(2) == 0)
            .copied()
            .collect();
        names.insert(dice.pick(known));
        only(&names.into_iter().collect::<Vec<_>>())
    }

    fn names(computers: &Computers, known: &[&str]) -> Vec<String> {
        match computers {
            All => known.iter().map(|n| n.to_string()).collect(),
            Computers::Only(names) => names.clone(),
        }
    }

    type Setups = BTreeMap<String, Setup>;

    fn setups(profile: &Profile) -> Setups {
        let names = profile.computers().into_iter();
        names
            .map(|n| (n.clone(), profile.setup(Some(&n)).unwrap()))
            .collect()
    }

    /// What every computer should have after a change, worked out without any files.
    fn expected(
        before: &Setups,
        own_shortcuts: &BTreeSet<(String, String)>,
        change: &Change,
        known: &[&str],
    ) -> Setups {
        let mut after = before.clone();
        match change {
            Change::AddApp { app, computers } => {
                for name in names(computers, known) {
                    let apps = &mut after.get_mut(&name).unwrap().software.apps;
                    if !apps.contains(app) {
                        apps.push(app.clone());
                        apps.sort();
                    }
                }
            }
            Change::RemoveApp { app, computers } => {
                for name in names(computers, known) {
                    after
                        .get_mut(&name)
                        .unwrap()
                        .software
                        .apps
                        .retain(|a| a != app);
                }
            }
            Change::SetShortcut {
                shortcut,
                computers,
            } => {
                for name in names(computers, known) {
                    let named = matches!(computers, Computers::Only(_));
                    if !named && own_shortcuts.contains(&(name.clone(), shortcut.keys.clone())) {
                        continue;
                    }
                    let shortcuts = &mut after.get_mut(&name).unwrap().shortcuts;
                    shortcuts.retain(|s| s.keys != shortcut.keys);
                    shortcuts.push(shortcut.clone());
                    shortcuts.sort_by(|a, b| a.keys.cmp(&b.keys));
                }
            }
            Change::RemoveShortcut { keys, computers } => {
                for name in names(computers, known) {
                    after
                        .get_mut(&name)
                        .unwrap()
                        .shortcuts
                        .retain(|s| s.keys != *keys);
                }
            }
            other => panic!("{other:?}"),
        }
        after
    }

    fn sorted(mut setups: Setups) -> Setups {
        for setup in setups.values_mut() {
            setup.software.apps.sort();
            setup.keep.folders.sort();
            setup.shortcuts.sort_by(|a, b| a.keys.cmp(&b.keys));
        }
        setups
    }

    #[test]
    fn the_result_always_means_what_was_asked() {
        for seed in 0..60 {
            let dice = &mut Dice(seed);
            let count = 2 + dice.roll(2);
            let known = &NAMES[..count];
            let mut files = vec![("doma.toml".to_owned(), part(dice))];
            for name in known {
                files.push((format!("hosts/{name}/doma.toml"), part(dice)));
            }
            let files: Vec<(&str, &str)> = files
                .iter()
                .map(|(p, t)| (p.as_str(), t.as_str()))
                .collect();
            let mut fixture = Fixture::new(&files);
            for step in 0..6 {
                let computers = computers(dice, known);
                let app = dice.pick(APPS).to_string();
                let keys = dice.pick(KEYS).to_string();
                let change = match dice.roll(4) {
                    0 => add(&app, computers),
                    1 => remove(&app, computers),
                    2 => opens(&keys, &app, computers),
                    _ => Change::RemoveShortcut { keys, computers },
                };
                let before = setups(&fixture.profile);
                let mut own = BTreeSet::new();
                for name in known {
                    let text = &fixture.all()[&format!("hosts/{name}/doma.toml")];
                    for key in KEYS
                        .iter()
                        .filter(|key| text.contains(&format!("keys = \"{key}\"")))
                    {
                        own.insert((name.to_string(), key.to_string()));
                    }
                }
                let lines = |all: BTreeMap<String, String>| -> Vec<String> {
                    let notes = all.values().flat_map(|text| text.lines());
                    let own_line = notes.filter(|line| line.trim().starts_with('#'));
                    own_line.map(String::from).collect()
                };
                let comments = lines(fixture.all());
                let edited = fixture.click(change.clone());
                let after = setups(&fixture.profile);
                let wanted = expected(&before, &own, &change, known);
                assert_eq!(
                    sorted(after),
                    sorted(wanted),
                    "seed {seed}, step {step}: {change:?}\n{:#?}",
                    fixture.all()
                );
                assert_eq!(edited.changed, !edited.files.is_empty());
                assert_eq!(
                    lines(fixture.all()),
                    comments,
                    "seed {seed}, step {step}: {change:?}"
                );
                // Again: nothing.
                assert!(
                    !fixture.click(change.clone()).changed,
                    "seed {seed}: {change:?} twice"
                );
            }
        }
    }
    const FILES: &[&str] = &["~/a", "~/a/b", "~/a/b/c", "~/ab", "~/d"];

    fn switches(dice: &mut Dice) -> String {
        let mut out = String::from("[files]\n");
        for path in FILES {
            let rule = match dice.roll(9) {
                0 => "include = true",
                1 => "include = true, encrypted = true",
                2 => "include = false",
                _ => continue,
            };
            out += &format!("\"{path}\" = {{ {rule} }}\n");
        }
        out
    }

    /// What counts for each file on each computer, with the entry that says so.
    type Rules = BTreeMap<(String, &'static str), (String, FileRule)>;

    fn rules(profile: &Profile, known: &[&str]) -> Rules {
        let mut all = Rules::new();
        for name in known {
            let files = profile.setup(Some(name)).unwrap().files;
            for path in FILES {
                let out = FileRule {
                    include: false,
                    encrypted: false,
                };
                let rule = file_rule(&files, path).unwrap_or((String::new(), out));
                all.insert((name.to_string(), *path), rule);
            }
        }
        all
    }

    #[test]
    fn switches_do_what_was_asked_and_open_nothing_else() {
        let (mut shared, mut kept) = (0, 0);
        for seed in 0..500 {
            let dice = &mut Dice(seed);
            let known = &NAMES[..1 + dice.roll(3)];
            let mut texts = vec![("doma.toml".to_owned(), format!("\n{}", switches(dice)))];
            for name in known {
                texts.push((format!("hosts/{name}/doma.toml"), switches(dice)));
            }
            let texts: Vec<(&str, &str)> = texts
                .iter()
                .map(|(p, t)| (p.as_str(), t.as_str()))
                .collect();
            let mut fixture = Fixture::new(&texts);
            for step in 0..3 {
                let path = *dice.pick(FILES);
                let mut switch = || *dice.pick(&[None, Some(true), Some(false)]);
                let (include, encrypted) = (switch(), switch());
                if (include, encrypted) == (Some(false), Some(true)) {
                    continue;
                }
                let computers = computers(dice, known);
                let named = names(&computers, known);
                let own: Vec<&&str> = known
                    .iter()
                    .filter(|name| {
                        let entries = fixture.profile.file_entries(Some(name)).unwrap();
                        let mut own = entries.iter().filter(|entry| entry.computer.is_some());
                        own.any(|entry| entry.path == path)
                    })
                    .collect();
                let before = rules(&fixture.profile, known);
                let change = file(path, include, encrypted, computers.clone());
                // Saved only at the end, as with several clicks before a save.
                let edited = fixture.apply(change.clone());
                let after = rules(&fixture.profile, known);
                let texts: Vec<String> = std::iter::once(None)
                    .chain(known.iter().map(Some))
                    .map(|name| format!("{:?}", fixture.profile.file_entries(name.copied())))
                    .collect();
                let show = format!("seed {seed}, step {step}: {change:?}\n{before:#?}\n{texts:#?}");
                shared += usize::from(edited.files.iter().any(|file| file == "doma.toml"));
                for ((name, other), (entry, rule)) in &after {
                    let (old_entry, old) = &before[&(name.clone(), *other)];
                    let is_inside = *other == path || other.starts_with(&format!("{path}/"));
                    // The closest entry wins, so only what had none of its own below the path follows it.
                    let follows = is_inside
                        && (old_entry == path || !old_entry.starts_with(&format!("{path}/")));
                    if !named.contains(name) || !follows {
                        assert_eq!((name, other, rule), (name, other, old), "{show}");
                        continue;
                    }
                    let is_open = |rule: &FileRule| rule.include && !rule.encrypted;
                    if (include, encrypted) == (None, None) {
                        assert_ne!(entry, path, "{show}");
                        continue;
                    }
                    if old.encrypted && encrypted != Some(false) {
                        assert!(!is_open(rule), "{name} opens up {other}, {show}");
                    }
                    if encrypted == Some(true) {
                        assert!(!is_open(rule), "{name} doesn't encrypt {other}, {show}");
                    }
                    if computers == All && known.len() > 1 && own.iter().any(|own| **own == name) {
                        // What a computer has of its own stays.
                        kept += 1;
                        assert_eq!(rule.include, old.include, "{show}");
                        continue;
                    }
                    let included = include.unwrap_or(old.include || encrypted == Some(true));
                    assert_eq!(rule.include, included, "{name} {other}, {show}");
                    if let Some(encrypted) = encrypted.filter(|_| included) {
                        assert_eq!(rule.encrypted, encrypted, "{name} {other}, {show}");
                    } else if included && old.include {
                        assert_eq!(rule.encrypted, old.encrypted, "{name} {other}, {show}");
                    }
                }
                assert!(!fixture.apply(change).changed, "twice, {show}");
            }
            fixture.click(file("~/none", None, None, All));
        }
        assert!(shared > 100 && kept > 100, "{shared} {kept}");
    }
    #[test]
    fn a_move_opens_nothing_without_a_word() {
        let mut reported = 0;
        for seed in 0..600 {
            let dice = &mut Dice(seed);
            let known = &NAMES[..1 + dice.roll(2)];
            let mut texts = vec![("doma.toml".to_owned(), format!("\n{}", switches(dice)))];
            for name in known {
                texts.push((format!("hosts/{name}/doma.toml"), switches(dice)));
            }
            let texts: Vec<(&str, &str)> = texts
                .iter()
                .map(|(p, t)| (p.as_str(), t.as_str()))
                .collect();
            let mut fixture = Fixture::new(&texts);
            let (from, to) = (
                *dice.pick(FILES),
                *dice.pick(&["~/a", "~/d", "~/new", "~/ab"]),
            );
            if from == to
                || to.starts_with(&format!("{from}/"))
                || from.starts_with(&format!("{to}/"))
            {
                continue;
            }
            let files =
                |fixture: &Fixture, name: &str| fixture.profile.setup(Some(name)).unwrap().files;
            let before: Vec<_> = known.iter().map(|name| files(&fixture, name)).collect();
            let edited = fixture.click(moved(from, to));
            reported += edited.now_readable.len();
            for (name, before) in known.iter().zip(before) {
                let after = files(&fixture, name);
                let show =
                    format!("seed {seed}: {from} to {to}\n{before:?}\n{after:?}\n{edited:?}");
                for rest in ["", "/a", "/b", "/b/c", "/b/c/d"] {
                    let (old, new) = (format!("{from}{rest}"), format!("{to}{rest}"));
                    let is_open = |rule: &FileRule| rule.include && !rule.encrypted;
                    let was = file_rule(&before, &old);
                    let Some((entry, _)) = file_rule(&after, &new).filter(|(_, now)| is_open(now))
                    else {
                        continue;
                    };
                    let known_folder = was.is_none() && !entry.starts_with(to);
                    assert!(
                        was.is_some_and(|(_, was)| is_open(&was))
                            || known_folder
                            || edited
                                .now_readable
                                .iter()
                                .any(|said| *said == new || new.starts_with(&format!("{said}/"))),
                        "{new} on {name}, {show}"
                    );
                }
                // Nothing with another name changes.
                for path in FILES {
                    let is_in =
                        |folder: &str| *path == folder || path.starts_with(&format!("{folder}/"));
                    if !is_in(from) && !is_in(to) {
                        assert_eq!(file_rule(&before, path), file_rule(&after, path), "{show}");
                    }
                }
            }
        }
        assert!(reported > 20, "{reported}");
    }
    /// What a change should do to the list of one computer.
    type Edit<'a> = Box<dyn Fn(&mut Vec<String>) + 'a>;

    #[test]
    fn every_computer_asks_its_servers_in_the_wanted_order() {
        let some = |dice: &mut Dice| -> Vec<String> {
            let mut servers: Vec<usize> = (0..6).filter(|_| dice.roll(2) == 0).collect();
            for i in (1..servers.len()).rev() {
                servers.swap(i, dice.roll(i + 1));
            }
            servers.iter().map(|i| format!("10.0.0.{i}")).collect()
        };
        for seed in 0..300 {
            let dice = &mut Dice(seed);
            let known = &NAMES[..1 + dice.roll(3)];
            let part = |dice: &mut Dice| {
                let servers = some(dice).into_iter();
                let lines: String = servers.map(|s| format!("  \"{s}\", # {s}\n")).collect();
                format!("\n[network]\ndns = [\n{lines}]\n")
            };
            let mut texts = vec![("doma.toml".to_owned(), part(dice))];
            for name in known {
                texts.push((format!("hosts/{name}/doma.toml"), part(dice)));
            }
            let texts: Vec<(&str, &str)> = texts
                .iter()
                .map(|(p, t)| (p.as_str(), t.as_str()))
                .collect();
            let mut fixture = Fixture::new(&texts);
            let asks = |fixture: &Fixture, name: &str| {
                fixture.profile.setup(Some(name)).unwrap().network.dns
            };
            for step in 0..4 {
                let before: Vec<_> = known.iter().map(|name| asks(&fixture, name)).collect();
                let computers = computers(dice, known);
                let server = format!("10.0.0.{}", dice.roll(6));
                let key = format!("network.dns.{server}");
                let (change, wanted): (_, Edit) = match dice.roll(3) {
                    0 => (
                        unset(&key, computers.clone()),
                        Box::new(|list| list.retain(|s| *s != server)),
                    ),
                    1 => {
                        let add = |list: &mut Vec<String>| {
                            if !list.contains(&server) {
                                list.push(server.clone());
                            }
                        };
                        (set(&key, json!(server), computers.clone()), Box::new(add))
                    }
                    _ => {
                        let servers = some(dice);
                        let change = set("network.dns", json!(servers), computers.clone());
                        (change, Box::new(move |list| *list = servers.clone()))
                    }
                };
                fixture.apply(change.clone());
                let show = format!("seed {seed}, step {step}: {change:?}, {before:?}");
                for (name, mut list) in known.iter().zip(before) {
                    // For all of them together, those of single computers stay behind the shared ones.
                    if computers == All && known.len() > 1 {
                        break;
                    }
                    if names(&computers, known).contains(&name.to_string()) {
                        wanted(&mut list);
                    }
                    assert_eq!(asks(&fixture, name), list, "{name}, {show}");
                }
                assert!(!fixture.apply(change).changed, "twice, {show}");
            }
            fixture.click(file("~/none", None, None, All));
            // Each comment is still behind the server that it is about.
            for text in fixture.all().values() {
                for line in text.lines().filter(|line| line.contains('#')) {
                    let (server, note) = line.trim().split_once(", # ").unwrap();
                    assert_eq!(server, format!("\"{note}\""), "seed {seed}: {text}");
                }
            }
        }
    }
}

mod the_start_menu {
    use super::*;

    fn place(app: &str, folder: &str) -> Change {
        set(&format!("start-menu.{app}"), json!(folder), Computers::All)
    }

    #[test]
    fn an_app_has_one_line_that_says_where_it_is() {
        let mut fixture = Fixture::new(&[("doma.toml", "")]);
        let before = fixture.profile.setup(None).unwrap();
        fixture.click(place("blender", "Work"));
        fixture.click(place("org.inkscape.Inkscape", "Work/Drawing"));
        fixture.click(place("Proton 9.0", ""));
        assert_eq!(
            fixture.shared(),
            "\n[start-menu]\nblender = \"Work\"\n\"org.inkscape.Inkscape\" = \"Work/Drawing\"\n\"Proton 9.0\" = \"\"\n"
        );
        let says: Vec<String> = differences(&before, &fixture.profile.setup(None).unwrap())
            .into_iter()
            .map(|difference| difference.text)
            .collect();
        assert_eq!(
            says,
            [
                "Proton 9.0 is in no folder of the Start menu",
                "Blender is in Work in the Start menu",
                "Inkscape is in Work › Drawing in the Start menu",
            ]
        );
        fixture.click(place("blender", "Pictures"));
        fixture.click(unset("start-menu.org.inkscape.Inkscape", Computers::All));
        let setup = fixture.profile.setup(None).unwrap();
        let folders: Vec<_> = setup.start_menu.into_iter().collect();
        let line = |app: &str, folder: &str| (app.to_owned(), folder.to_owned());
        assert_eq!(
            folders,
            [line("Proton 9.0", ""), line("blender", "Pictures")]
        );
    }

    #[test]
    fn a_name_that_no_menu_can_show_is_refused() {
        let mut fixture = Fixture::new(&[("doma.toml", "")]);
        let long = "a".repeat(41);
        for folder in ["/", "a//b", " a", "a/", "a/b/c/d", "a\nb", long.as_str()] {
            fixture.refused(place("blender", folder));
        }
    }
}

mod opening_files {
    use super::*;

    fn opens(kind: &str, app: &str) -> Change {
        set(&format!("open-with.{kind}"), json!(app), Computers::All)
    }

    #[test]
    fn a_kind_of_file_has_one_line_that_says_which_app_opens_it() {
        let mut fixture = Fixture::new(&[("doma.toml", "")]);
        let before = fixture.profile.setup(None).unwrap();
        fixture.click(opens("text/plain", "terminal"));
        fixture.click(opens("image/svg+xml", "org.inkscape.Inkscape"));
        fixture.click(opens("application/vnd.ms-excel", "gnumeric"));
        assert_eq!(
            fixture.shared(),
            "\n[open-with]\n\"text/plain\" = \"terminal\"\n\"image/svg+xml\" = \"org.inkscape.Inkscape\"\n\"application/vnd.ms-excel\" = \"gnumeric\"\n"
        );
        let after = fixture.profile.setup(None).unwrap();
        let says = |old, new| -> Vec<String> {
            let all = differences(old, new).into_iter();
            all.map(|difference| difference.text).collect()
        };
        assert_eq!(
            says(&before, &after),
            [
                "Excel tables open with Gnumeric",
                "SVG pictures open with Inkscape",
                "Text files open with Terminal",
            ]
        );
        fixture.click(unset("open-with.application/vnd.ms-excel", Computers::All));
        fixture.click(opens("text/plain", "kate"));
        assert_eq!(
            says(&after, &fixture.profile.setup(None).unwrap()),
            [
                "Excel tables open with the usual app again",
                "Text files open with Kate",
            ]
        );
    }

    /// A browser gets addresses with a sign-in in them, and an editor every text that somebody opens.
    #[test]
    fn another_app_for_any_link_or_file_is_sensitive() {
        let mut fixture = Fixture::new(&[("doma.toml", "")]);
        let before = fixture.profile.setup(None).unwrap();
        for kind in ["text/plain", "x-scheme-handler/claude", "text/html"] {
            fixture.click(opens(kind, "chatgpt"));
        }
        let after = fixture.profile.setup(None).unwrap();
        let sensitive = |old, new| -> Vec<String> {
            let all = differences(old, new).into_iter();
            all.filter(|one| one.sensitive)
                .map(|one| one.text)
                .collect()
        };
        assert_eq!(
            sensitive(&before, &after),
            [
                "Web pages open with Chatgpt",
                "Text files open with Chatgpt",
                "Claude links open with Chatgpt",
            ]
        );
        // Without the line, somebody else may get them, too.
        assert_eq!(
            sensitive(&after, &before),
            [
                "Web pages open with the usual app again",
                "Text files open with the usual app again",
                "Claude links open with the usual app again",
            ]
        );
    }

    #[test]
    fn what_could_say_more_in_the_list_of_other_programs_is_refused() {
        let mut fixture = Fixture::new(&[("doma.toml", "")]);
        for app in ["", "a;b", "a=b", "../a", "a/b", ".a", "[a", " a", "a\nb"] {
            fixture.refused(opens("text/plain", app));
        }
        for kind in [
            "text",
            "text/",
            "/plain",
            "Text/plain",
            "text/a b",
            "text/a;b",
            "a/b/c",
        ] {
            fixture.refused(opens(kind, "kate"));
        }
    }
}

mod what_people_try_out {
    use super::*;

    fn here() -> Computers {
        Computers::Only(vec!["thinkpad".into()])
    }

    fn mode(fixture: &Fixture, computer: &str) -> PowerMode {
        fixture.profile.setup(Some(computer)).unwrap().power.mode
    }

    #[test]
    fn a_power_mode_is_for_one_computer() {
        let mut fixture = Fixture::two("", "", "");
        fixture.click(set("power.mode", json!("performance"), here()));
        assert_eq!(mode(&fixture, "thinkpad"), PowerMode::Performance);
        assert_eq!(mode(&fixture, "desktop"), PowerMode::Balanced);
        assert!(!fixture.read("doma.toml").contains("performance"));
        // What is somebody else's computer to do with that?
        let problem = fixture.refused(set("power.lid", json!("nothing"), All));
        assert_eq!(problem.code, "choose-computer");
    }

    /// The profile of somebody with a single computer.
    fn alone(shared: &str) -> Fixture {
        Fixture::new(&[("doma.toml", shared)])
    }

    /// Whoever has only tried something has nothing to commit.
    #[test]
    fn going_back_to_the_first_values_leaves_nothing_behind() {
        for here in [here(), Computers::All] {
            let mut fixture = match here {
                Computers::All => alone("[night-light]\non = true\n"),
                _ => Fixture::two("", "", "[night-light]\non = true\n"),
            };
            let before = fixture.all();
            for (mode, sleep) in [("performance", json!(5)), ("power-saver", json!("never"))] {
                fixture.click(set("power-on-battery.mode", json!(mode), here.clone()));
                fixture.click(set("away-on-battery.sleep", sleep, here.clone()));
                assert_ne!(fixture.all(), before);
            }
            fixture.click(set("away-on-battery.sleep", json!(20), here.clone()));
            assert_eq!(fixture.all(), before);
        }
    }

    #[test]
    fn what_somebody_has_written_by_hand_stays() {
        let hand = "[away]\nsleep = \"never\"\ndisplays-off = 15 # For the plants\npicture = 5\n";
        let mut fixture = alone(hand);
        for (key, there, back) in [
            ("away.displays-off", json!(20), json!(15)),
            ("away.sleep", json!("never"), json!("never")),
        ] {
            fixture.click(set(key, there, All));
            fixture.click(set(key, back, All));
        }
        assert!(fixture.read("doma.toml").contains(hand));
        let hand = "[screen-saver] # For the evening\n\n[power]\n# Nothing yet\n";
        let mut fixture = alone(hand);
        for on in [false, true] {
            fixture.click(set("screen-saver.folders-below", json!(on), All));
            fixture.click(set("power.stop-charging-at-80", json!(!on), All));
        }
        assert!(
            fixture.read("doma.toml").contains(hand),
            "{}",
            fixture.shared()
        );
        // Only here, it stays also when the others change.
        let mut fixture = Fixture::two("", "", "");
        fixture.click(set("away.picture", json!(5), here()));
        fixture.click(set("away.picture", json!(8), All));
        let picture = |computer| fixture.profile.setup(Some(computer)).unwrap().away.picture;
        assert_eq!(picture("thinkpad"), Minutes::After(5));
        assert_eq!(picture("desktop"), Minutes::After(8));
    }
}

#[test]
fn kept_files_follow_moves_without_adding_contents_to_the_repository() {
    let mut f = Fixture::new(&[("doma.toml", "[keep]\ntemporary = [\"~/Draft/note\"]\n")]);
    let rule = |path: &str, keep| Change::KeepFile {
        path: path.into(),
        keep,
        computers: Computers::All,
    };
    f.refused(rule("~/", true));
    f.refused(rule("~/../other", true));
    f.click(rule("~/Draft/note", true));
    f.click(moved("~/Draft", "~/Work"));
    let setup = f.profile.setup(None).unwrap();
    assert!(setup.files.is_empty() && setup.keep.temporary.is_empty());
    assert_eq!(setup.keep.files, ["~/Work/note"]);
    let restart = Restart::of(&setup);
    assert!(restart.survives("~/Work/note") && restart.survives_below("~/Work"));
    assert!(!restart.survives("~/Work/note/other") && !restart.survives("~/Work/other"));
    f.click(rule("~/Work/note", false));
    assert!(f.profile.setup(None).unwrap().keep.files.is_empty());
}

#[test]
fn taskbar_pins_keep_their_order_and_an_empty_bar_is_different_from_the_default() {
    let mut fixture = Fixture::new(&[("doma.toml", "")]);
    let read = |fixture: &Fixture| {
        fixture
            .profile
            .setup(None)
            .unwrap()
            .taskbar
            .map(|bar| bar.pins)
    };
    assert_eq!(read(&fixture), None);
    for pins in [
        vec!["terminal", "org.example.Editor"],
        vec!["org.example.Editor", "terminal"],
        vec![],
    ] {
        fixture.click(set("taskbar", json!({"pins": pins}), Computers::All));
        assert_eq!(read(&fixture).unwrap(), pins);
    }
    fixture.click(unset("taskbar", Computers::All));
    assert_eq!(read(&fixture), None);
}

#[test]
fn tray_icon_choices_survive_reloading_and_leave_quick_launch_alone() {
    let mut f = Fixture::new(&[("doma.toml", "")]);
    let before = f.profile.setup(None).unwrap();
    assert!(before.tray_icons.is_empty());
    let app = r#"app.org.example.App "2" + Tools"#;
    f.click(set(
        &format!("tray-icons.{app}"),
        json!("hidden"),
        Computers::All,
    ));
    f.click(set("tray-icons.tray.awake", json!("arrow"), Computers::All));
    let after = f.profile.setup(None).unwrap();
    assert_eq!(after.taskbar, None);
    assert_eq!(after.tray_icons[app], TrayPlace::Hidden);
    assert_eq!(after.tray_icons["tray.awake"], TrayPlace::Arrow);
    let changes = differences(&before, &after);
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].activation, Activation::Live);
    assert_eq!(changes[0].key, "tray-icons");
    f.refused(set("tray-icons.tray.awake", json!("off"), Computers::All));
    f.click(unset("tray-icons.tray.awake", Computers::All));
    f.click(unset(&format!("tray-icons.{app}"), Computers::All));
    assert_eq!(f.profile.setup(None).unwrap(), before);
}
