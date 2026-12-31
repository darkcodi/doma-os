//! docs/ARCHITECTURE.md, "Getting changes from your repository": both sides are put together setting by setting and
//! not line by line, and where both changed the same setting, somebody has to ask.

use doma_profile::*;
use serde_json::{Value as Json, json};

const BASE: &str = r#"schema = 1
name = "Animation studio"
build = "1.0"

[appearance]
wallpaper = { file = "assets/default.jpg", fit = "fill" }

[software]
apps = [
  "firefox",
  "gimp",
]

[keep]
folders = [
  "~/Documents",
]

[[shortcut]]
keys = "Super+F"
open = "firefox"
"#;

#[track_caller]
fn merge(base: &str, ours: &str, theirs: &str) -> (String, Vec<Conflict>) {
    merge_toml("doma.toml", base, ours, theirs).unwrap_or_else(|e| panic!("{e}"))
}

/// A merge without any question.
#[track_caller]
fn clean(base: &str, ours: &str, theirs: &str) -> String {
    let (text, conflicts) = merge(base, ours, theirs);
    assert_eq!(conflicts, [], "{text}");
    text
}

/// `BASE` with some of its text replaced.
#[track_caller]
fn with(changes: &[(&str, &str)]) -> String {
    let mut text = BASE.to_owned();
    for (old, new) in changes {
        assert!(text.contains(old), "{old}");
        text = text.replace(old, new);
    }
    text
}

fn value(text: &str) -> Json {
    toml::from_str(text).unwrap_or_else(|e| panic!("{e}\n{text}"))
}

const GIMP: &str = "  \"gimp\",\n";

mod only_one_side {
    use super::*;

    #[test]
    fn is_taken_byte_for_byte() {
        let changed = with(&[
            ("\"firefox\",", "'firefox', # work"),
            ("build", "\n# why\nbuild"),
        ]);
        assert_eq!(clean(BASE, BASE, &changed), changed);
        assert_eq!(clean(BASE, &changed, BASE), changed);
        assert_eq!(clean(BASE, &changed, &changed), changed);
        assert_eq!(clean(BASE, BASE, BASE), BASE);
    }

    #[test]
    fn a_file_that_only_one_side_has() {
        assert_eq!(clean("", "", BASE), BASE);
        assert_eq!(clean("", BASE, ""), BASE);
        assert_eq!(clean(BASE, BASE, ""), "");
    }
}

mod both_sides {
    use super::*;

    #[test]
    fn different_settings_go_together() {
        let ours = with(&[("default.jpg", "harbor.jpg")]);
        let theirs = with(&[(
            "  \"~/Documents\",\n",
            "  \"~/Documents\",\n  \"~/Projects\",\n",
        )]);
        let both = with(&[
            ("default.jpg", "harbor.jpg"),
            (
                "  \"~/Documents\",\n",
                "  \"~/Documents\",\n  \"~/Projects\",\n",
            ),
        ]);
        assert_eq!(clean(BASE, &ours, &theirs), both);
        assert_eq!(clean(BASE, &theirs, &ours), both);
    }

    #[test]
    fn two_apps_in_the_same_place_are_no_question() {
        let ours = with(&[(GIMP, "  \"gimp\",\n  \"blender\", # mine\n")]);
        let theirs = with(&[(GIMP, "  \"gimp\",\n  \"krita\", # theirs\n")]);
        assert_eq!(
            clean(BASE, &ours, &theirs),
            with(&[(
                GIMP,
                "  \"gimp\",\n  \"blender\", # mine\n  \"krita\", # theirs\n"
            )])
        );
    }

    #[test]
    fn the_same_app_on_both_sides_is_one() {
        let ours = with(&[(GIMP, "  \"gimp\",\n  \"blender\",\n")]);
        let theirs = with(&[(GIMP, "  \"gimp\",\n  \"krita\",\n  \"blender\",\n")]);
        let apps = value(&clean(BASE, &ours, &theirs))["software"]["apps"].clone();
        let mut apps: Vec<&str> = apps
            .as_array()
            .unwrap()
            .iter()
            .filter_map(Json::as_str)
            .collect();
        apps.sort_unstable();
        assert_eq!(apps, ["blender", "firefox", "gimp", "krita"]);
    }

    #[test]
    fn one_adds_and_the_other_removes() {
        let ours = with(&[(GIMP, "  \"blender\",\n")]);
        let theirs = with(&[("  \"firefox\",\n", "")]);
        let merged = clean(BASE, &ours, &theirs);
        assert_eq!(value(&merged)["software"]["apps"], json!(["blender"]));
    }

    #[test]
    fn lists_written_in_another_way() {
        let ours = with(&[(
            "apps = [\n  \"firefox\",\n  \"gimp\",\n]",
            "apps = [\"firefox\", \"gimp\", \"blender\"]",
        )]);
        let theirs = with(&[(GIMP, "  \"gimp\",\n  \"krita\",\n")]);
        let merged = clean(BASE, &ours, &theirs);
        assert_eq!(
            value(&merged)["software"]["apps"],
            json!(["firefox", "gimp", "blender", "krita"])
        );
    }

    #[test]
    fn two_shortcuts_at_the_end() {
        let end = "\n[[shortcut]]\nkeys = \"Super+F\"\nopen = \"firefox\"\n";
        let ours = with(&[(
            end,
            &format!("{end}\n[[shortcut]]\nkeys = \"Super+B\"\nopen = \"blender\"\n"),
        )]);
        let theirs = with(&[(
            end,
            &format!("{end}\n# paint\n[[shortcut]]\nkeys = \"Super+K\"\nopen = \"krita\"\n"),
        )]);
        assert_eq!(
            clean(BASE, &ours, &theirs),
            with(&[(
                end,
                &format!(
                    "{end}\n[[shortcut]]\nkeys = \"Super+B\"\nopen = \"blender\"\n\n# paint\n[[shortcut]]\nkeys = \"Super+K\"\nopen = \"krita\"\n"
                )
            )])
        );
    }

    #[test]
    fn comments_of_both_sides_survive() {
        let ours = with(&[
            ("schema = 1", "# ours\nschema = 1"),
            ("default.jpg", "harbor.jpg"),
        ]);
        let theirs = with(&[
            ("\"~/Documents\",", "\"~/Documents\", # theirs"),
            ("\"Super+F\"", "\"Super+G\""),
        ]);
        let merged = clean(BASE, &ours, &theirs);
        assert_eq!(
            merged,
            with(&[
                ("schema = 1", "# ours\nschema = 1"),
                ("default.jpg", "harbor.jpg"),
                ("\"~/Documents\",", "\"~/Documents\", # theirs"),
                ("\"Super+F\"", "\"Super+G\""),
            ])
        );
    }

    #[test]
    fn our_comments_survive_where_lines_cannot_be_merged() {
        // The other side put everything into another order.
        let ours = with(&[(GIMP, "  # paint\n  \"gimp\", # the best\n  \"blender\",\n")]);
        let theirs = "build = \"1.0\"\nname = \"Animation studio\"\nschema = 1\nsoftware.apps = [\"gimp\", \"firefox\", \"krita\"]\nkeep.folders = [\"~/Documents\"]\nshortcut = [{ open = \"firefox\", keys = \"super+f\" }]\n[appearance]\nwallpaper.file = \"assets/harbor.jpg\"\nwallpaper.fit = \"fill\"\n";
        let merged = clean(BASE, &ours, theirs);
        for comment in ["  # paint\n", "\"gimp\", # the best\n"] {
            assert!(merged.contains(comment), "{merged}");
        }
        let merged = value(&merged);
        assert_eq!(
            merged["appearance"]["wallpaper"]["file"],
            "assets/harbor.jpg"
        );
        assert_eq!(
            merged["software"]["apps"],
            json!(["firefox", "gimp", "blender", "krita"])
        );
        assert_eq!(merged["shortcut"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn our_comment_stays_with_its_item_in_the_others_order() {
        let base = "[network]\ndns = [\n  \"1.1.1.1\",\n  \"9.9.9.9\",\n]\n";
        for noted in ["1.1.1.1", "9.9.9.9"] {
            let line = format!("  \"{noted}\",");
            let ours = base.replace(&line, &format!("{line} # fast"));
            let theirs = "[network]\ndns = [\n  \"9.9.9.9\",\n  \"1.1.1.1\",\n]\n";
            assert_eq!(
                clean(base, &ours, theirs),
                theirs.replace(&line, &format!("{line} # fast"))
            );
        }
    }

    #[test]
    fn our_line_ends_stay() {
        let crlf = |text: &str| text.replace('\n', "\r\n");
        let ours = with(&[(GIMP, "  \"gimp\",\n  \"blender\",\n")]);
        let theirs = with(&[("default.jpg", "harbor.jpg")]);
        let both = with(&[
            (GIMP, "  \"gimp\",\n  \"blender\",\n"),
            ("default.jpg", "harbor.jpg"),
        ]);
        assert_eq!(clean(&crlf(BASE), &crlf(&ours), &theirs), crlf(&both));
        assert_eq!(clean(BASE, &ours, &crlf(&theirs)), both);
    }

    #[test]
    fn a_section_that_the_other_side_removed_goes_with_its_header() {
        let ours = with(&[(GIMP, "  \"gimp\",\n  \"blender\",\n")]);
        let theirs = with(&[(
            "[appearance]\nwallpaper = { file = \"assets/default.jpg\", fit = \"fill\" }\n\n",
            "",
        )]);
        let merged = clean(BASE, &ours, &theirs);
        assert!(!merged.contains("appearance"), "{merged}");
    }

    #[test]
    fn switches_of_files_and_hardware() {
        let base = "[files]\n\"~/a\" = { include = true }\n\"~/b\" = { include = true }\n";
        let ours = base.replace(
            "\"~/a\" = { include = true }",
            "\"~/a\" = { include = true, encrypted = true }",
        );
        let theirs = base.replace(
            "\"~/b\" = { include = true }",
            "\"~/b\" = { include = false }\n\"~/c d\" = { include = true }",
        );
        assert_eq!(
            clean(base, &ours, &theirs),
            "[files]\n\"~/a\" = { include = true, encrypted = true }\n\"~/b\" = { include = false }\n\"~/c d\" = { include = true }\n"
        );
        let base = "platform = \"x86_64-linux\"\n\n[[display]]\nname = \"A\"\nx = 0\n\n[[display]]\nname = \"B\"\nx = 0\n";
        let ours = base.replace("name = \"A\"\nx = 0", "name = \"A\"\nx = 1");
        let theirs = base.replace("name = \"B\"\nx = 0", "name = \"B\"\nx = 2");
        let path = "hosts/desktop/hardware.toml";
        let (text, conflicts) = merge_toml(path, base, &ours, &theirs).unwrap();
        assert_eq!(conflicts, []);
        assert_eq!(value(&text)["display"][0]["x"], 1);
        assert_eq!(value(&text)["display"][1]["x"], 2);
    }

    #[test]
    fn files_that_are_no_settings() {
        // Such as secrets/keys.toml, which no schema describes.
        let base = "recovery = \"age1r\"\n\n[computers]\ndesktop = \"age1d\"\n";
        let ours = format!("{base}thinkpad = \"age1t\"\n");
        let theirs = format!("{base}tablet = \"age1b\"\n");
        let merged = clean(base, &ours, &theirs);
        assert_eq!(
            merged,
            format!("{base}thinkpad = \"age1t\"\ntablet = \"age1b\"\n")
        );
        let theirs = format!("{base}thinkpad = \"age1x\"\n");
        let (_, conflicts) = merge(base, &ours, &theirs);
        assert_eq!(conflicts[0].key, "computers.thinkpad");
    }
}

mod questions {
    use super::*;

    #[test]
    fn the_same_setting_asks_and_ours_stays() {
        let ours = with(&[("default.jpg", "harbor.jpg"), (GIMP, "")]);
        let theirs = with(&[
            ("default.jpg", "beach.jpg"),
            (GIMP, "  \"gimp\",\n  \"krita\",\n"),
        ]);
        let (text, conflicts) = merge(BASE, &ours, &theirs);
        assert_eq!(
            conflicts,
            [Conflict {
                file: "doma.toml".into(),
                key: "appearance.wallpaper".into(),
                base: json!({"file": "assets/default.jpg", "fit": "fill"}),
                ours: json!({"file": "assets/harbor.jpg", "fit": "fill"}),
                theirs: json!({"file": "assets/beach.jpg", "fit": "fill"}),
            }]
        );
        let merged = value(&text);
        assert_eq!(
            merged["appearance"]["wallpaper"]["file"],
            "assets/harbor.jpg"
        );
        assert_eq!(merged["software"]["apps"], json!(["firefox", "krita"]));

        let answered = take_theirs(&text, &conflicts[0]).unwrap();
        assert_eq!(answered, text.replace("harbor.jpg", "beach.jpg"));
    }

    #[test]
    fn a_wallpaper_is_one_setting() {
        // Its two fields belong together, so nobody gets a picture of one side with the fit of the other.
        let ours = with(&[("default.jpg", "harbor.jpg")]);
        let theirs = with(&[("\"fill\"", "\"tile\"")]);
        let (_, conflicts) = merge(BASE, &ours, &theirs);
        assert_eq!(conflicts.len(), 1);
    }

    #[test]
    fn the_same_shortcut_in_two_spellings() {
        let ours = with(&[("open = \"firefox\"", "open = \"gimp\"")]);
        let theirs = with(&[(
            "\"Super+F\"\nopen = \"firefox\"",
            "\"super + f\"\nrun = \"foot\"",
        )]);
        let (text, conflicts) = merge(BASE, &ours, &theirs);
        assert_eq!(conflicts.len(), 1);
        assert_eq!(conflicts[0].key, "shortcut.Super+F");
        assert_eq!(
            conflicts[0].theirs,
            json!({"keys": "Super+F", "run": "foot"})
        );
        assert_eq!(text, ours);
        let answered = value(&take_theirs(&text, &conflicts[0]).unwrap());
        assert_eq!(
            answered["shortcut"],
            json!([{"keys": "Super+F", "run": "foot"}])
        );
    }

    #[test]
    fn removed_on_one_side_and_changed_on_the_other() {
        let shortcut = "\n[[shortcut]]\nkeys = \"Super+F\"\nopen = \"firefox\"\n";
        let gone = with(&[(shortcut, "")]);
        let changed = with(&[("open = \"firefox\"", "open = \"gimp\"")]);

        let (text, conflicts) = merge(BASE, &gone, &changed);
        assert_eq!(text, gone);
        assert_eq!(conflicts[0].ours, Json::Null);
        assert_eq!(take_theirs(&text, &conflicts[0]).unwrap(), changed);

        let (text, conflicts) = merge(BASE, &changed, &gone);
        assert_eq!(text, changed);
        assert_eq!(conflicts[0].theirs, Json::Null);
        assert_eq!(take_theirs(&text, &conflicts[0]).unwrap(), gone);
    }

    #[test]
    fn single_settings_and_files() {
        let base = "[night-light]\non = true\n\n[files]\n\"~/a.b\" = { include = true }\n";
        let ours = "[night-light]\n\n[files]\n\"~/a.b\" = { include = false }\n";
        let theirs = "[night-light]\non = false\n\n[files]\n\"~/a.b\" = { include = true, encrypted = true }\n";
        let (text, conflicts) = merge(base, ours, theirs);
        assert_eq!(text, ours);
        let keys: Vec<&str> = conflicts.iter().map(|c| c.key.as_str()).collect();
        assert_eq!(keys, ["night-light.on", "files.~/a.b"]);
        let mut answered = text;
        for conflict in &conflicts {
            answered = take_theirs(&answered, conflict).unwrap();
        }
        assert_eq!(answered, theirs);
    }

    #[test]
    fn a_new_file_on_both_sides() {
        let ours = "[software]\napps = [\"a\"]\n\n[night-light]\non = true\n";
        let theirs = "[software]\napps = [\"b\"]\n\n[night-light]\non = false\n";
        let (text, conflicts) = merge("", ours, theirs);
        assert_eq!(conflicts.len(), 1);
        assert_eq!(conflicts[0].base, Json::Null);
        assert_eq!(value(&text)["software"]["apps"], json!(["a", "b"]));
    }
}

/// `firefox.toml`: a file of its own, and not in the schema.
mod what_is_chosen_in_firefox {
    use super::*;

    const FILE: &str = "hosts/desktop/firefox.toml";
    const FIREFOX: &str = r#"# Mine
[firefox-settings]
"browser.startup.page" = 3  # Open previous windows and tabs

[firefox-window.toolbar]
version = 28
nav-bar = ["back-button", "home-button", "urlbar-container"]
tabs = ["tabbrowser-tabs"]

[extension."a@b"]
name = "Blocker"
"#;

    fn merge(ours: &str, theirs: &str) -> (String, Vec<Conflict>) {
        merge_firefox(FILE, FIREFOX, ours, theirs).unwrap_or_else(|e| panic!("{e}"))
    }

    /// The question about this place, and the text with each of the two answers.
    fn asked(base: &str, ours: &str, theirs: &str, key: &str) -> [Json; 2] {
        let (text, conflicts) = merge_firefox(FILE, base, ours, theirs).unwrap();
        let keys: Vec<&str> = conflicts.iter().map(|one| one.key.as_str()).collect();
        assert_eq!(keys, [key], "{text}");
        let answered = take_theirs_in_firefox(&text, &conflicts[0]).unwrap();
        [value(&text), value(&answered)]
    }

    /// Otherwise the answer would leave a color without a container.
    #[test]
    fn what_one_side_has_taken_out_comes_back_as_a_whole_or_not_at_all() {
        for (key, entry, from, to) in [
            (
                "extension.\"a@a.example\"",
                "name = \"A\"\nshortcuts = { go = \"Ctrl+Alt+U\" }\n",
                "Ctrl+Alt+U",
                "Ctrl+Alt+X",
            ),
            (
                "search-engine.ac5a02f3-7d0e-4a3b-9a58-0d4b9b1c2d3e",
                "name = \"Docs\"\nurl = \"https://docs.example/?q={searchTerms}\"\n",
                "docs.example",
                "find.example",
            ),
            (
                "container.6",
                "name = \"Shop\"\ncolor = \"blue\"\nicon = \"cart\"\n",
                "blue",
                "red",
            ),
            (
                "open-file.\"application/pdf\"",
                "do = \"app\"\napp = \"one.desktop\"\n",
                "one.desktop",
                "two.desktop",
            ),
            (
                "open-link.mailto",
                "do = \"app\"\napp = \"one.desktop\"\n",
                "one.desktop",
                "two.desktop",
            ),
        ] {
            let base = format!("{FIREFOX}\n[{key}]\n{entry}");
            let changed = base.replace(from, to);
            assert_eq!(
                asked(&base, FIREFOX, &changed, key),
                [value(FIREFOX), value(&changed)]
            );
            assert_eq!(
                asked(&base, &changed, FIREFOX, key),
                [value(&changed), value(FIREFOX)]
            );
            // If the other side has left it alone, it goes, and nobody has to say anything.
            let other = base.replace("= 3", "= 1");
            for (ours, theirs) in [(FIREFOX, other.as_str()), (&other, FIREFOX)] {
                let (text, conflicts) = merge_firefox(FILE, &base, ours, theirs).unwrap();
                assert_eq!(conflicts, []);
                assert_eq!(value(&text), value(&FIREFOX.replace("= 3", "= 1")));
            }
        }
    }

    #[test]
    fn two_choices_about_one_file_are_no_third_one() {
        let pdf = |does: &str| format!("{FIREFOX}\n[open-file.\"application/pdf\"]\n{does}\n");
        let base = pdf("do = \"app\"\napp = \"one.desktop\"");
        let (ours, theirs) = (
            pdf("do = \"ask\""),
            pdf("do = \"app\"\napp = \"two.desktop\""),
        );
        assert_eq!(
            asked(&base, &ours, &theirs, "open-file.\"application/pdf\""),
            [value(&ours), value(&theirs)]
        );
        // One of the four that Firefox comes with has no line until somebody touches it.
        let shop = |what: &str| format!("{FIREFOX}\n[container.4]\n{what}\n");
        let gone = shop("gone = true");
        let named = shop("name = \"Shops\"\ncolor = \"red\"\nicon = \"cart\"");
        assert_eq!(
            asked(FIREFOX, &gone, &named, "container.4"),
            [value(&gone), value(&named)]
        );
    }

    /// A file of the owner's own with the same name, which another one imports, is a list of settings like all others.
    #[test]
    fn a_name_alone_makes_no_file_of_firefox() {
        let apps = |more: &str| format!("[software]\napps = [\"firefox\"{more}]\n");
        for file in ["firefox.toml", "modules/firefox.toml"] {
            let (ours, theirs) = (apps(", \"blender\""), apps(", \"krita\""));
            let (text, conflicts) = merge_toml(file, &apps(""), &ours, &theirs).unwrap();
            assert_eq!(conflicts, []);
            assert_eq!(
                value(&text)["software"]["apps"],
                json!(["firefox", "blender", "krita"])
            );
        }
    }

    #[test]
    fn each_thing_comes_from_the_side_that_changed_it() {
        let ours = FIREFOX.replace("= 3", "= 1") + "private-windows = true\n";
        let theirs = FIREFOX.to_owned()
            + "enabled = false\n\n[site.\"https://a.example\"]\ncamera = \"block\"\n";
        let (text, conflicts) = merge(&ours, &theirs);
        assert_eq!(conflicts, [], "{text}");
        let merged = value(&text);
        assert_eq!(merged["firefox-settings"]["browser.startup.page"], 1);
        assert_eq!(
            merged["extension"]["a@b"],
            json!({"name": "Blocker", "private-windows": true, "enabled": false})
        );
        assert_eq!(merged["site"]["https://a.example"]["camera"], "block");
        assert!(text.starts_with("# Mine\n"), "{text}");
    }

    /// Put together button by button, `home-button` would be in two rows.
    #[test]
    fn the_toolbar_is_one_value() {
        let without = FIREFOX.replace("\"home-button\", ", "");
        let ours = without.replace(
            "[\"tabbrowser-tabs\"]",
            "[\"home-button\", \"tabbrowser-tabs\"]",
        );
        let theirs = without.replace("tabs = ", "overflow = [\"home-button\"]\ntabs = ");
        let (text, conflicts) = merge(&ours, &theirs);
        assert_eq!(text, ours);
        assert_eq!(conflicts.len(), 1);
        assert_eq!(conflicts[0].key, "firefox-window.toolbar");
        let answered = value(&take_theirs_in_firefox(&text, &conflicts[0]).unwrap());
        assert_eq!(answered, value(&theirs));
        // The order alone counts, too.
        let turned = FIREFOX.replace(
            "\"back-button\", \"home-button\"",
            "\"home-button\", \"back-button\"",
        );
        let other = FIREFOX.replace("= 3", "= 1");
        for (ours, theirs) in [(&turned, &other), (&other, &turned)] {
            let (text, conflicts) = merge(ours, theirs);
            assert_eq!(conflicts, [], "{text}");
            assert_eq!(text, turned.replace("= 3", "= 1"));
        }
    }

    #[test]
    fn a_name_of_domas_own_means_nothing_there() {
        let ours = "[files]\na = [\"x\", \"y\"]\n";
        let theirs = "[files]\na = [\"y\", \"x\"]\n";
        let (text, conflicts) = merge_firefox(FILE, "", ours, theirs).unwrap();
        assert_eq!((text.as_str(), conflicts.len()), (ours, 1));
    }
}

mod what_cannot_be_merged {
    use super::*;

    #[test]
    fn a_newer_profile() {
        let newer = with(&[("schema = 1", "schema = 2")]);
        for (ours, theirs) in [(BASE, newer.as_str()), (&newer, BASE)] {
            let problem = merge_toml("doma.toml", BASE, ours, theirs).unwrap_err();
            assert_eq!(problem.code, "newer-schema");
            assert_eq!(
                (problem.file.as_deref(), problem.line),
                (Some("doma.toml"), Some(1))
            );
        }
    }

    #[test]
    fn broken_text_names_the_side_and_the_line() {
        let broken = with(&[("[keep]", "[keep")]);
        let problem = merge_toml("doma.toml", BASE, BASE, &broken).unwrap_err();
        assert_eq!(problem.code, "syntax");
        assert!(
            problem.message.contains("the version in the repository"),
            "{problem}"
        );
        assert_eq!(problem.line, Some(14));
    }
}

/// Which server is asked first, and what starts first, is a setting of its own.
mod an_order_that_counts {
    use super::*;

    fn dns(servers: &[&str]) -> String {
        let lines: String = servers.iter().map(|s| format!("  \"{s}\",\n")).collect();
        format!("[network]\nproxy = \"http://a:1\"\ndns = [\n{lines}]\n")
    }

    #[track_caller]
    fn servers(text: &str) -> Vec<String> {
        let list = value(text)["network"]["dns"].clone();
        serde_json::from_value(list).unwrap()
    }

    const HOME: &str = "192.168.1.2";

    #[test]
    fn arrives_from_the_other_side() {
        let base = dns(&["1.1.1.1", "9.9.9.9"]);
        // Right next to it, so that lines alone would be a conflict.
        let ours = base.replace("a:1", "b:1");
        let theirs = dns(&["9.9.9.9", "1.1.1.1"]);
        assert_eq!(clean(&base, &ours, &theirs), theirs.replace("a:1", "b:1"));
        assert_eq!(clean(&base, &theirs, &ours), theirs.replace("a:1", "b:1"));

        // Lines can't put these together at all.
        let base = "[network]\nproxy = \"http://a:1\"\ndns = [\"1.1.1.1\", \"9.9.9.9\"]\n";
        let ours = base.replace("a:1", "b:1");
        let theirs = base.replace("\"1.1.1.1\", \"9.9.9.9\"", "\"9.9.9.9\", \"1.1.1.1\"");
        for text in [clean(base, &ours, &theirs), clean(base, &theirs, &ours)] {
            assert_eq!(servers(&text), ["9.9.9.9", "1.1.1.1"]);
            assert!(text.contains("b:1"), "{text}");
        }

        let base = "x = 1\n\n[[startup]]\nopen = \"a\"\n\n[[startup]]\nopen = \"b\" # late\n";
        let ours = base.replace("x = 1", "x = 2");
        let theirs = "x = 1\n\n[[startup]]\nopen = \"b\" # late\n\n[[startup]]\nopen = \"a\"\n";
        assert_eq!(clean(base, &ours, theirs), theirs.replace("x = 1", "x = 2"));
    }

    #[test]
    fn a_new_server_stands_where_it_was_put() {
        let base = dns(&["1.1.1.1", "9.9.9.9"]);
        let ours = dns(&["1.1.1.1", "9.9.9.9", "8.8.8.8"]);
        let theirs = dns(&[HOME, "1.1.1.1", "9.9.9.9"]);
        for (ours, theirs) in [(&ours, &theirs), (&theirs, &ours)] {
            assert_eq!(
                servers(&clean(&base, ours, theirs)),
                [HOME, "1.1.1.1", "9.9.9.9", "8.8.8.8"]
            );
        }
        // One turns the list around, and the other adds to it.
        let theirs = dns(&["9.9.9.9", "1.1.1.1"]);
        for (ours, theirs) in [(&ours, &theirs), (&theirs, &ours)] {
            assert_eq!(
                servers(&clean(&base, ours, theirs)),
                ["9.9.9.9", "8.8.8.8", "1.1.1.1"]
            );
        }
    }

    #[test]
    fn two_different_orders_are_a_question() {
        let base = dns(&["1.1.1.1", "8.8.8.8", "9.9.9.9"]);
        let ours = dns(&["9.9.9.9", "1.1.1.1", "8.8.8.8"]);
        let theirs = dns(&["8.8.8.8", "1.1.1.1", "9.9.9.9"]);
        let (text, conflicts) = merge(&base, &ours, &theirs);
        assert_eq!(text, ours);
        let [conflict] = &conflicts[..] else {
            panic!("{conflicts:?}")
        };
        assert_eq!(conflict.key, "network.dns");
        assert_eq!(conflict.ours, json!(["9.9.9.9", "1.1.1.1", "8.8.8.8"]));
        assert_eq!(take_theirs(&text, conflict).unwrap(), theirs);
        // The same order on both sides is none.
        assert_eq!(
            clean(&base, &ours, &ours.replace("a:1", "b:1")),
            ours.replace("a:1", "b:1")
        );
    }

    #[test]
    fn of_apps_says_nothing() {
        let base = "[software]\napps = [\"a\", \"b\", \"c\"]\n";
        let ours = "[software]\napps = [\"c\", \"a\", \"b\"]\n";
        let theirs = "[software]\napps = [\"b\", \"a\", \"c\"]\n";
        assert_eq!(clean(base, ours, theirs), ours);
    }
}

/// Random edits on both sides of a random file.
mod generated {
    use super::*;
    use std::collections::{BTreeMap, BTreeSet};

    struct Dice(u64);

    impl Dice {
        fn roll(&mut self, sides: usize) -> usize {
            self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
            let mut z = self.0;
            z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
            ((z ^ (z >> 31)) % sides as u64) as usize
        }
    }

    /// What a file says, by address. An item of a list says that it is there, or what it is about.
    #[derive(Debug, Clone, PartialEq, Default)]
    struct Facts {
        apps: BTreeSet<usize>,
        values: BTreeMap<&'static str, usize>,
    }

    const VALUES: &[&str] = &[
        "night-light.on",
        "wallpaper",
        "shortcut 1",
        "shortcut 2",
        "shortcut 3",
        "file 1",
        "file 2",
    ];

    impl Facts {
        fn random(dice: &mut Dice) -> Facts {
            let apps = (0..7).filter(|_| dice.roll(2) == 0).collect();
            let values = VALUES
                .iter()
                .filter(|_| dice.roll(2) == 0)
                .copied()
                .collect::<Vec<_>>();
            Facts {
                apps,
                values: values.into_iter().map(|v| (v, dice.roll(2))).collect(),
            }
        }

        fn edited(&self, dice: &mut Dice) -> Facts {
            let mut facts = self.clone();
            for _ in 0..dice.roll(4) {
                let app = dice.roll(9);
                if !facts.apps.remove(&app) {
                    facts.apps.insert(app);
                }
            }
            for _ in 0..dice.roll(4) {
                let value = VALUES[dice.roll(VALUES.len())];
                if dice.roll(3) == 0 {
                    facts.values.remove(value);
                } else {
                    // `on` has only two values.
                    facts.values.insert(
                        value,
                        dice.roll(if value == "night-light.on" { 2 } else { 4 }),
                    );
                }
            }
            facts
        }

        /// Writes the facts, with a layout and comments of its own.
        fn write(&self, dice: &mut Dice, who: &str) -> String {
            let mut parts: Vec<String> = Vec::new();
            let mut items: Vec<String> = self.apps.iter().map(|a| format!("\"app{a}\"")).collect();
            if dice.roll(3) == 0 {
                items.reverse();
            }
            parts.push(if dice.roll(3) == 0 {
                format!("[software]\napps = [{}]\n", items.join(", "))
            } else {
                let lines: String = items.iter().map(|i| format!("  {i}, # {who}\n")).collect();
                format!("[software] # {who}\napps = [\n{lines}]\n")
            });
            for (key, value) in &self.values {
                parts.push(match key.split_once(' ') {
                    Some(("shortcut", n)) => {
                        format!("# {who} {n}\n[[shortcut]]\nkeys = \"Super+{n}\"\nopen = \"app{value}\"\n")
                    }
                    Some((_, n)) => {
                        format!("[files.\"~/{n}\"]\ninclude = {}\nencrypted = {}\n", value % 2 == 0, *value == 2)
                    }
                    None if *key == "wallpaper" => {
                        format!("[appearance]\nwallpaper = {{ file = \"{value}.jpg\" }}\n")
                    }
                    None => format!("[night-light]\non = {}\n", value % 2 == 0),
                });
            }
            if dice.roll(3) == 0 {
                parts.reverse();
            }
            let text = format!("schema = 1\n# {who}\n\n{}", parts.join("\n"));
            if dice.roll(5) == 0 {
                text.replace('\n', "\r\n")
            } else {
                text
            }
        }
    }

    /// The same facts, read from a file.
    fn read(text: &str) -> Facts {
        let file = value(text);
        let mut facts = Facts::default();
        let number = |v: &Json| {
            v.as_str()
                .unwrap()
                .trim_matches(|c: char| !c.is_ascii_digit())
                .parse()
                .unwrap()
        };
        for app in file["software"]["apps"].as_array().into_iter().flatten() {
            assert!(facts.apps.insert(number(app)), "twice: {text}");
        }
        let mut add = |name: String, value: usize| {
            let name = VALUES.iter().find(|v| **v == name).unwrap();
            assert!(facts.values.insert(name, value).is_none(), "twice: {text}");
        };
        for shortcut in file["shortcut"].as_array().into_iter().flatten() {
            add(
                format!("shortcut {}", number(&shortcut["keys"])),
                number(&shortcut["open"]),
            );
        }
        for (path, rule) in file["files"].as_object().into_iter().flatten() {
            let value = match (rule["include"].as_bool(), rule["encrypted"].as_bool()) {
                (Some(true), Some(true)) => 2,
                (Some(true), _) => 0,
                _ => 1,
            };
            add(format!("file {}", path.trim_start_matches("~/")), value);
        }
        if let Some(file) = file["appearance"]["wallpaper"].get("file") {
            add("wallpaper".into(), number(file));
        }
        if let Some(on) = file["night-light"].get("on") {
            add("night-light.on".into(), usize::from(on == false));
        }
        facts
    }

    /// Three left out and one left out are the same switches.
    fn same(key: &str, a: Option<&usize>, b: Option<&usize>) -> bool {
        let value = |v: Option<&usize>| {
            v.map(|v| {
                if key.starts_with("file") && *v == 3 {
                    1
                } else {
                    *v
                }
            })
        };
        value(a) == value(b)
    }

    #[test]
    fn every_change_arrives_or_asks() {
        let mut questions = 0;
        for seed in 0..3000 {
            let dice = &mut Dice(seed);
            let base = Facts::random(dice);
            let (ours, theirs) = (base.edited(dice), base.edited(dice));
            let text = base.write(dice, "base");
            // Sometimes the sides edit the same text, and sometimes they write everything anew.
            let mut layout = Dice(seed ^ 0xabc);
            let who = ["base", "base"].map(|same| if dice.roll(2) == 0 { same } else { "other" });
            let our_text = ours.write(&mut layout, who[0]);
            let their_text = theirs.write(dice, who[1]);
            let (merged, conflicts) = merge(&text, &our_text, &their_text);
            let facts = read(&merged);
            let show = || {
                format!(
                    "seed {seed}\n--- base\n{text}\n--- ours\n{our_text}\n--- theirs\n{their_text}\n--- merged\n{merged}"
                )
            };

            for app in 0..9 {
                let [then, here, there] = [&base, &ours, &theirs].map(|f| f.apps.contains(&app));
                let wanted = if here == then { there } else { here };
                assert_eq!(facts.apps.contains(&app), wanted, "app{app}, {}", show());
            }
            let mut asked = 0;
            for key in VALUES {
                let [then, here, there] = [&base, &ours, &theirs].map(|f| f.values.get(key));
                let ask =
                    !same(key, here, there) && !same(key, there, then) && !same(key, here, then);
                asked += usize::from(ask);
                let wanted = if same(key, here, then) { there } else { here };
                assert!(
                    same(key, facts.values.get(key), wanted),
                    "{key}, {}",
                    show()
                );
            }
            assert_eq!(conflicts.len(), asked, "{conflicts:#?} {}", show());
            questions += asked;

            // Each answer the other way gives what the other side has.
            let mut answered = merged.clone();
            for conflict in &conflicts {
                answered =
                    take_theirs(&answered, conflict).unwrap_or_else(|e| panic!("{e} {}", show()));
            }
            let answered = read(&answered);
            for key in VALUES {
                let [then, here, there] = [&base, &ours, &theirs].map(|f| f.values.get(key));
                let wanted = if same(key, there, then) { here } else { there };
                assert!(
                    same(key, answered.values.get(key), wanted),
                    "{key} answered, {}",
                    show()
                );
            }

            // Once more with the result: nothing is left to do.
            let (again, none) = merge(&their_text, &merged, &their_text);
            assert_eq!((again.as_str(), none.len()), (merged.as_str(), 0));
        }
        assert!(questions > 200, "only {questions} questions");
    }
    #[test]
    fn an_order_arrives_or_asks() {
        let list = |items: &[usize], proxy: usize, layout: usize| {
            let items = items.iter().map(|i| format!("\"10.0.0.{i}\""));
            let dns = if layout == 0 {
                format!("[{}]", items.collect::<Vec<_>>().join(", "))
            } else {
                let lines: String = items.map(|i| format!("  {i}, # {i}\n")).collect();
                format!("[\n{lines}]")
            };
            format!("[network]\nproxy = \"http://p{proxy}:1\"\ndns = {dns}\nopen-ports = [1]\n")
        };
        let only = |list: &[usize], other: &[usize]| -> Vec<usize> {
            let both = list.iter().filter(|i| other.contains(i));
            both.copied().collect()
        };
        let mut questions = 0;
        for seed in 0..3000 {
            let dice = &mut Dice(seed);
            let base: Vec<usize> = (0..dice.roll(6)).collect();
            let edited = |dice: &mut Dice| {
                let mut list = base.clone();
                for _ in 0..dice.roll(5) {
                    let (from, to) = (dice.roll(8), dice.roll(list.len() + 1));
                    match list.iter().position(|i| *i == from) {
                        Some(at) if dice.roll(4) == 0 => {
                            list.remove(at);
                        }
                        Some(at) => {
                            list.remove(at);
                            list.insert(to.min(list.len()), from);
                        }
                        None => list.insert(to, from),
                    }
                }
                list
            };
            let (ours, theirs) = (edited(dice), edited(dice));
            let layout = dice.roll(2);
            let (our_text, their_text) = (
                list(&ours, dice.roll(2), layout),
                list(&theirs, 0, if dice.roll(3) == 0 { 0 } else { layout }),
            );
            let (text, conflicts) = merge(&list(&base, 0, layout), &our_text, &their_text);
            let merged: Vec<usize> = value(&text)["network"]["dns"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|s| s.as_str().unwrap()[7..].parse().unwrap())
                .collect();
            let show = format!("seed {seed}: {base:?} {ours:?} {theirs:?} -> {merged:?}\n{text}");
            for i in 0..8 {
                let [then, here, there] = [&base, &ours, &theirs].map(|list| list.contains(&i));
                let wanted = if here == then { there } else { here };
                assert_eq!(merged.contains(&i), wanted, "{i}, {show}");
            }
            // Those that all three have, before and after.
            let all = only(&only(&only(&base, &ours), &theirs), &merged);
            let [then, here, there] = [&base, &ours, &theirs].map(|list| only(list, &all));
            let asks = here != then && there != then && here != there;
            assert_eq!(conflicts.len(), usize::from(asks), "{conflicts:?}, {show}");
            questions += conflicts.len();
            let moved = if here == then { there } else { here };
            assert_eq!(only(&merged, &all), moved, "{show}");
            if ours == base {
                assert_eq!(merged, theirs, "{show}");
            }
        }
        assert!(questions > 50, "only {questions} questions");
    }
}
