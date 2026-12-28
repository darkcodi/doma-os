//! What docs/PROFILES.md promises about reading, checking and putting together profiles.

use doma_profile::*;
use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use tempfile::TempDir;

/// The top of a profile that is fine.
const TOP: &str = "schema = 1\nname = \"Test\"\nbuild = \"1.0\"\n";

/// A profile in a folder of its own, which goes away with it.
struct Folder(TempDir);

impl Folder {
    fn new(files: &[(&str, &str)]) -> Folder {
        let folder = Folder(tempfile::tempdir().expect("a temporary folder"));
        for (path, text) in files {
            folder.write(path, text);
        }
        folder
    }

    fn path(&self) -> &Path {
        self.0.path()
    }

    fn write(&self, path: &str, text: impl AsRef<[u8]>) -> &Folder {
        let path = self.path().join(path);
        fs::create_dir_all(path.parent().expect("a parent")).expect("a folder");
        fs::write(path, text).expect("a file");
        self
    }

    fn link(&self, path: &str, to: impl AsRef<Path>) -> &Folder {
        let path = self.path().join(path);
        fs::create_dir_all(path.parent().expect("a parent")).expect("a folder");
        symlink(to, path).expect("a link");
        self
    }

    fn load(&self) -> Profile {
        self.load_entry(None)
    }

    fn load_entry(&self, entry: Option<&str>) -> Profile {
        Profile::load(self.path(), entry).unwrap_or_else(|p| panic!("{p}"))
    }

    fn setup(&self, computer: Option<&str>) -> Setup {
        self.load()
            .setup(computer)
            .unwrap_or_else(|p| panic!("{p}"))
    }

    /// Every problem on a line of its own, the way that the owner sees them.
    fn problems(&self) -> String {
        match Profile::load(self.path(), None) {
            Ok(_) => String::new(),
            Err(p) => self.without_root(&p.to_string()),
        }
    }

    fn codes(&self) -> Vec<String> {
        match Profile::load(self.path(), None) {
            Ok(_) => Vec::new(),
            Err(p) => p.0.into_iter().map(|p| p.code).collect(),
        }
    }

    fn without_root(&self, text: &str) -> String {
        text.replace(&*self.path().to_string_lossy(), "ROOT")
    }
}

/// The problems of a profile with a good top and this below.
fn problems_with(rest: &str) -> String {
    Folder::new(&[("doma.toml", &format!("{TOP}{rest}"))]).problems()
}

fn setup_with(rest: &str) -> Setup {
    Folder::new(&[("doma.toml", &format!("{TOP}{rest}"))]).setup(None)
}

fn docs_page() -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/PROFILES.md");
    fs::read_to_string(path).expect("docs/PROFILES.md")
}

/// The code blocks of a page, with their language.
fn blocks(page: &str) -> Vec<(String, String)> {
    let mut blocks = Vec::new();
    let mut open: Option<(String, String)> = None;
    for line in page.lines() {
        match (line.strip_prefix("```"), open.take()) {
            (Some(_), Some(block)) => blocks.push(block),
            (Some(language), None) => open = Some((language.into(), String::new())),
            (None, Some((language, text))) => open = Some((language, text + line + "\n")),
            (None, None) => {}
        }
    }
    blocks
}

fn block(page: &str, language: &str, contains: &str) -> String {
    blocks(page)
        .into_iter()
        .find(|(l, text)| l == language && text.contains(contains))
        .unwrap_or_else(|| panic!("no {language} block with {contains}"))
        .1
}

mod the_docs {
    use super::*;

    /// The first example, before or after the change that its diff shows.
    fn example(after: bool) -> String {
        let (gone, new) = if after { ('-', '+') } else { ('+', '-') };
        block(&docs_page(), "diff", "Animation studio")
            .lines()
            .filter(|line| !line.starts_with(gone))
            .map(|line| line.strip_prefix([new, ' ']).unwrap_or(line).to_owned() + "\n")
            .collect()
    }

    fn studio(after: bool) -> Folder {
        Folder::new(&[("doma.toml", &example(after))])
    }

    #[test]
    fn the_example_loads() {
        let before = studio(false).setup(None);
        assert_eq!(before.name, "Animation studio");
        assert_eq!(before.build, "1.0");
        assert_eq!(before.software.apps, ["firefox"]);
        assert!(before.services["printing"]);
        assert_eq!(before.keep.folders, ["~/Documents", "~/Projects"]);
        assert!(before.shortcuts.is_empty());

        let after = studio(true).setup(None);
        assert_eq!(after.software.apps, ["blender", "firefox"]);
        assert_eq!(
            after.appearance.wallpaper,
            Some(Wallpaper {
                file: "doma:harbor".into(),
                fit: Fit::Fill
            })
        );
        assert_eq!(after.shortcuts.len(), 1);
        assert_eq!(after.shortcuts[0].keys, "Super+B");
        assert_eq!(after.shortcuts[0].open.as_deref(), Some("blender"));
    }

    #[test]
    fn the_example_with_two_computers() {
        let page = docs_page();
        let folder = studio(true);
        folder
            .write(
                "hosts/desktop/doma.toml",
                block(&page, "toml", "# hosts/desktop"),
            )
            .write(
                "hosts/thinkpad/doma.toml",
                block(&page, "toml", "# hosts/thinkpad"),
            )
            .write("hosts/thinkpad/assets/harbor-small.jpg", "");
        // There, Blender isn't shared.
        let shared = example(true).replace("  \"blender\",\n", "");
        folder.write("doma.toml", shared);

        let profile = folder.load();
        assert_eq!(profile.computers(), ["desktop", "thinkpad"]);
        let desktop = folder.setup(Some("desktop"));
        let thinkpad = folder.setup(Some("thinkpad"));
        assert_eq!(desktop.software.apps, ["blender", "firefox"]);
        assert_eq!(thinkpad.software.apps, ["firefox"]);
        let wallpaper = |s: &Setup| s.appearance.wallpaper.clone().map(|w| w.file);
        assert_eq!(wallpaper(&desktop).as_deref(), Some("doma:harbor"));
        assert_eq!(
            wallpaper(&thinkpad).as_deref(),
            Some("hosts/thinkpad/assets/harbor-small.jpg")
        );
        assert_eq!(desktop.shortcuts, thinkpad.shortcuts);
        assert!(profile.assets(Some("desktop")).is_empty());
        assert_eq!(
            profile.assets(Some("thinkpad")),
            ["hosts/thinkpad/assets/harbor-small.jpg"]
        );
    }

    #[test]
    fn the_example_error_word_for_word() {
        let wanted = block(&docs_page(), "text", "wallpapper");
        let toml = "schema = 1\nname = \"Test\"\nbuild = \"1.0\"\n\n\
                    [appearance]\n# Harbor\nwallpapper = { file = \"assets/harbor.jpg\" }\n";
        let folder = Folder::new(&[("doma.toml", toml), ("assets/harbor.jpg", "")]);
        assert_eq!(folder.problems() + "\n", wanted);
        assert_eq!(folder.codes(), ["unknown-key"]);
    }

    #[test]
    fn the_example_with_included_files() {
        let files = block(&docs_page(), "toml", "[files]");
        let setup = setup_with(&files);
        assert_eq!(setup.files.len(), 4);
        assert!(!setup.files["~/test.txt"].encrypted);
        assert!(setup.files["~/.aws/credentials"].encrypted);
        assert!(!setup.files["~/Projects/film/contract.pdf"].include);
    }

    #[test]
    fn the_example_import() {
        let import = block(&docs_page(), "toml", "imports =");
        let folder = Folder::new(&[
            ("doma.toml", &format!("{TOP}{import}")),
            (
                "shortcuts.toml",
                "[[shortcut]]\nkeys = \"Super+B\"\nopen = \"blender\"\n",
            ),
        ]);
        assert_eq!(folder.setup(None).shortcuts.len(), 1);
    }
}

/// The profile in the repository that everybody tries things with.
/// Images are made from these folders, and each has the setup beside the profile, so that no Doma has to run for it. A new
/// setting belongs into both.
#[test]
fn the_setups_beside_profiles_are_what_they_lead_to() {
    for folder in ["nix/starter", "nix/tests/lib/drive"] {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join(folder);
        let profile = Profile::load(&root, None).unwrap_or_else(|p| panic!("{p}"));
        let mut leads_to = serde_json::to_value(profile.setup(None).unwrap()).unwrap();
        // The person who installs it isn't in an image.
        leads_to.as_object_mut().unwrap().remove("account");
        let beside = std::fs::read(root.join("setup.json")).unwrap();
        let mut beside: serde_json::Value = serde_json::from_slice(&beside).unwrap();
        beside.as_object_mut().unwrap().remove("account");
        assert_eq!(beside, leads_to, "{folder}/setup.json");
    }
}

#[test]
fn amber_is_fine() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../profiles/amber");
    let profile = Profile::load(&root, None).unwrap_or_else(|p| panic!("{p}"));
    for computer in profile.computers() {
        let setup = profile.setup(Some(&computer));
        assert!(setup.is_ok(), "{setup:?}");
        let hardware = profile.hardware(&computer);
        assert!(hardware.is_ok(), "{hardware:?}");
        // Blender is on one of the computers only, and its shortcut on both.
        let notices = profile.notices(Some(&computer));
        assert!(
            notices.iter().all(|n| n.code == "app-not-here"),
            "{notices:?}"
        );
        assert!(!profile.assets(Some(&computer)).is_empty());
    }
}

mod a_single_file {
    use super::*;

    #[test]
    fn a_schema_is_all_it_takes() {
        let setup = Folder::new(&[("doma.toml", "schema = 1\n")]).setup(None);
        assert_eq!(setup.name, "My desktop");
        assert_eq!(setup.build, env!("CARGO_PKG_VERSION"));
        assert_eq!(setup.night_light, NightLight::default());
        assert_eq!(setup.system, System::default());
        assert_eq!(setup.storage, Retention::default());
        assert_eq!(setup.account, None);
        assert_eq!(setup.appearance.wallpaper, None);
        let services: Vec<(&str, bool)> = setup
            .services
            .iter()
            .map(|(k, v)| (k.as_str(), *v))
            .collect();
        assert_eq!(
            services,
            [
                ("bluetooth", true),
                ("printing", false),
                ("tailscale", false),
                ("tailscale-incoming", true),
            ]
        );
    }

    /// Doma 0.1.0 to 0.2.2 had a switch for an SSH server.
    #[test]
    fn a_setting_that_is_gone_does_nothing() {
        let rest = format!("{TOP}[services]\nprinting = true\n");
        let without = Folder::new(&[("doma.toml", &rest)]).setup(None);
        for on in [true, false] {
            let line = format!("remote-sign-in = {on}\n");
            let folder = Folder::new(&[
                ("doma.toml", &format!("{rest}{line}")),
                ("hosts/desktop/doma.toml", &format!("[services]\n{line}")),
            ]);
            assert_eq!(folder.problems(), "");
            assert_eq!(folder.setup(Some("desktop")).services, without.services);
        }
        // Only there. Anywhere else it is a typo.
        let folder = Folder::new(&[(
            "doma.toml",
            &format!("{TOP}[system]\nremote-sign-in = true\n"),
        )]);
        assert_eq!(folder.codes(), ["unknown-key"]);
    }

    #[test]
    fn the_schema_is_required() {
        let folder = Folder::new(&[("doma.toml", "name = \"Test\"\n")]);
        assert_eq!(
            folder.problems(),
            "doma.toml: \"schema\" is missing. Add this line at the top: schema = 1"
        );
        assert_eq!(folder.codes(), ["missing-schema"]);
        // Once is enough, with several computers too.
        folder
            .write("hosts/a/doma.toml", "")
            .write("hosts/b/doma.toml", "");
        assert_eq!(folder.codes(), ["missing-schema"]);
    }

    #[test]
    fn a_newer_schema_is_refused_and_nothing_else_is_said() {
        let folder = Folder::new(&[
            (
                "doma.toml",
                "name = \"Test\"\nschema = 2\nimports = [\"../x.toml\"]\nsparkle = 7\n",
            ),
            ("hosts/a/doma.toml", "sparkle = 8\n"),
        ]);
        assert_eq!(
            folder.problems(),
            "doma.toml:2: made for a newer Doma. It has schema 2, and this version reads up to 1. Nothing was changed."
        );
        assert_eq!(folder.codes(), ["newer-schema"]);
        folder.write("doma.toml", "schema = 9223372036854775807\n");
        assert_eq!(folder.codes(), ["newer-schema"]);
    }

    #[test]
    fn a_schema_that_never_was() {
        for (schema, code) in [
            ("0", "out-of-range"),
            ("-1", "out-of-range"),
            ("\"1\"", "wrong-type"),
            ("1.0", "wrong-type"),
        ] {
            let folder = Folder::new(&[("doma.toml", &format!("schema = {schema}\n"))]);
            assert_eq!(folder.codes(), [code], "{schema}");
        }
    }

    /// Every setting of the schema, and every field of [`Setup`] with it.
    #[test]
    fn everything_at_once() {
        let folder = Folder::new(&[
            ("doma.toml", include_str!("data/everything/doma.toml")),
            ("assets/harbor.jpg", ""),
            ("certificates/company.pem", ""),
        ]);
        let setup = folder.setup(None);
        assert_eq!(setup.night_light.warmth, 2700);
        assert_eq!(setup.network.open_ports, [80, 443, 8080]);
        assert_eq!(setup.network.dns, ["9.9.9.9", "149.112.112.112"]);
        assert_eq!(setup.network.certificates, ["certificates/company.pem"]);
        assert_eq!(setup.shortcuts.len(), 3);
        assert_eq!(setup.wifi.len(), 2);
        assert_eq!(setup.system.kernel, Kernel::Latest);
        assert!(setup.changes.automatic);

        // Nothing in the model can't be written, and nothing in the schema is lost on the way to the model.
        let json = serde_json::to_value(&setup).expect("a setup is JSON");
        let mut from_model = Vec::new();
        leaves("", &json, &mut from_model);
        let mut from_schema: Vec<String> = Schema::current()
            .profile
            .iter()
            .map(|e| e.key.clone())
            .collect();
        from_model.sort();
        from_schema.sort();
        assert_eq!(from_model, from_schema);
        let merged = folder.load().merged(None, Schema::current());
        assert_same("", &json, &merged.unwrap_or_else(|p| panic!("{p}")));
    }

    /// Whether everything that the model says is in the data, with the same value.
    fn assert_same(place: &str, model: &serde_json::Value, data: &serde_json::Value) {
        match model {
            serde_json::Value::Object(map) => {
                for (key, value) in map {
                    assert_same(&format!("{place}.{key}"), value, &data[key]);
                }
            }
            serde_json::Value::Array(items) => {
                assert_eq!(Some(items.len()), data.as_array().map(Vec::len), "{place}");
                for (i, value) in items.iter().enumerate() {
                    assert_same(&format!("{place}.{i}"), value, &data[i]);
                }
            }
            _ => assert_eq!(model, data, "{place}"),
        }
    }

    /// The dotted keys of a setup, down to where the schema stops.
    fn leaves(key: &str, json: &serde_json::Value, out: &mut Vec<String>) {
        let known = Schema::current().profile.iter().any(|e| e.key == key);
        match json {
            serde_json::Value::Object(map) if !known => {
                for (name, value) in map {
                    let key = if key.is_empty() {
                        name.clone()
                    } else {
                        format!("{key}.{name}")
                    };
                    leaves(&key, value, out);
                }
            }
            _ => out.push(key.into()),
        }
    }

    #[test]
    fn hardware_at_once() {
        let folder = Folder::new(&[
            ("doma.toml", TOP),
            (
                "hosts/desktop/hardware.toml",
                include_str!("data/everything/hardware.toml"),
            ),
        ]);
        let hardware = folder
            .load()
            .hardware("desktop")
            .unwrap_or_else(|p| panic!("{p}"));
        assert_eq!(hardware.platform, "x86_64-linux");
        assert_eq!(hardware.disks.len(), 1);
        assert_eq!(hardware.displays.len(), 2);
        assert!(hardware.displays[0].on, "on unless it says otherwise");
        assert_eq!(hardware.displays[0].scale, 1.0);
        assert_eq!(hardware.displays[1].x, -5120);
        assert_eq!(hardware.displays[1].rotation, 90);
        assert_eq!(hardware.displays[1].scale, 1.25);
        let together = Projection::of(["Example EX40 4567", "Example EX27 0123"]);
        assert_eq!(hardware.projection[&together], Projection::Duplicate);

        let json = serde_json::to_value(&hardware).expect("hardware is JSON");
        let mut from_model: Vec<&String> = json.as_object().expect("a table").keys().collect();
        let mut from_schema: Vec<&String> =
            Schema::current().hardware.iter().map(|e| &e.key).collect();
        from_model.sort();
        from_schema.sort();
        assert_eq!(from_model, from_schema);
    }

    #[test]
    fn toml_can_be_written_in_many_ways() {
        let folder = Folder::new(&[
            ("a.jpg", ""),
            (
                "doma.toml",
                "\u{feff}schema = 1\r\nnight-light = { on = true, warmth = 3000 }\r\nservices.printing = true\r\n\
                 shortcut = [{ keys = \"super+b\", open = \"blender\" }, { keys = \"F5\", do = \"lock\" }]\r\n\
                 \"software\".'apps' = ['firefox']\r\n[appearance.wallpaper]\r\nfile = \"a.jpg\"\r\nfit = \"tile\"\r\n",
            ),
        ]);
        let setup = folder.setup(None);
        assert!(setup.night_light.on);
        assert_eq!(setup.night_light.warmth, 3000);
        assert_eq!(setup.night_light.from, "20:00");
        assert!(setup.services["printing"]);
        assert_eq!(setup.software.apps, ["firefox"]);
        assert_eq!(setup.shortcuts[1].keys, "Super+B");
        assert_eq!(setup.shortcuts[0].action.as_deref(), Some("lock"));
        assert_eq!(setup.appearance.wallpaper.map(|w| w.fit), Some(Fit::Tile));
    }

    #[test]
    fn an_inline_table_over_several_lines() {
        let setup = setup_with(
            "[nix]\ncaches = [\n  {\n    url = \"https://cache.example.org\",\n    key = \"cache.example.org-1:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=\",\n  },\n]\n",
        );
        assert_eq!(setup.nix.caches.len(), 1);
    }

    #[test]
    fn a_flake_or_any_other_file_is_ignored() {
        let folder = Folder::new(&[
            ("doma.toml", TOP),
            ("flake.nix", "throw \"never\""),
            ("notes.txt", "x"),
        ]);
        assert_eq!(folder.problems(), "");
        assert_eq!(folder.load().assets(None), [""; 0]);
    }
}

mod mistakes {
    use super::*;

    /// Each block is what somebody wrote below the good top, which has three lines, and what Doma says.
    #[test]
    fn word_for_word() {
        for (toml, says) in [
            // Keys.
            (
                "[appearance]\ntheme = \"dark\"\n",
                "doma.toml:5: unknown key \"theme\" in [appearance]. Known here: \"wallpaper\".",
            ),
            (
                "apps = [\"firefox\"]\n",
                "doma.toml:4: unknown key \"apps\" at the top. It belongs in [software].",
            ),
            (
                "[keep]\nfolders = []\nimports = [\"a.toml\"]\n",
                "doma.toml:6: unknown key \"imports\" in [keep]. It belongs at the top, before the first section.",
            ),
            (
                "[servces]\nprinting = true\n",
                "doma.toml:4: unknown section [servces]. Did you mean [services]?",
            ),
            (
                "[services]\nprining = true\n",
                "doma.toml:5: unknown key \"prining\" in [services]. Did you mean \"printing\"?",
            ),
            (
                "[[shortcuts]]\nkeys = \"Super+B\"\nopen = \"x\"\n",
                "doma.toml:4: unknown section [shortcuts]. Did you mean [[shortcut]]?",
            ),
            (
                "[wallpaper]\nfile = \"a.jpg\"\n",
                "doma.toml:4: unknown section [wallpaper]. It belongs in [appearance].",
            ),
            (
                "[night_light]\non = true\n",
                "doma.toml:4: unknown section [night_light]. Did you mean [night-light]?",
            ),
            (
                "\"services.printing\" = true\n",
                "doma.toml:4: unknown key \"services.printing\" at the top",
            ),
            (
                "[[display]]\nname = \"x\"\n",
                "doma.toml:4: [[display]] belongs to one computer. Put it in hosts/<name>/hardware.toml.",
            ),
            (
                "[[shortcut]]\nkeys = \"super+b\"\nopn = \"blender\"\n",
                "doma.toml:6: unknown key \"opn\" in the shortcut \"Super+B\". Did you mean \"open\"?",
            ),
            (
                "[files]\n\"~/a\" = { include = true, encrypt = true }\n",
                "doma.toml:5: unknown key \"encrypt\" in \"~/a\". Did you mean \"encrypted\"?",
            ),
            // Values of the wrong type.
            (
                "[services]\nprinting = \"yes\"\n",
                "doma.toml:5: \"printing\" in [services] has to be true or false, not \"yes\"",
            ),
            (
                "[services]\nprinting = \"true\"\n",
                "doma.toml:5: \"printing\" in [services] has to be true or false, not \"true\". Remove the quotes.",
            ),
            (
                "[software]\napps = \"firefox\"\n",
                "doma.toml:5: \"apps\" in [software] has to be a list of text, not \"firefox\"",
            ),
            (
                "[software]\napps = [\n  \"firefox\",\n  7,\n]\n",
                "doma.toml:7: \"apps\" in [software] has to be the name of an app such as \"blender\", not 7",
            ),
            (
                "software = 1\n",
                "doma.toml:4: \"software\" has to be a section, not 1",
            ),
            (
                "[[software]]\napps = []\n",
                "doma.toml:4: there is only one [software]. Write it with single brackets.",
            ),
            (
                "[shortcut]\nkeys = \"Super+B\"\nopen = \"x\"\n",
                "doma.toml:4: there can be several of these. Write [[shortcut]] with double brackets.",
            ),
            (
                "[night-light]\nfrom = 20:00:00\n",
                "doma.toml:5: \"from\" in [night-light] has to be a time such as \"20:00\", not 20:00:00 without quotes",
            ),
            (
                "[night-light]\nfrom = \"25:00\"\n",
                "doma.toml:5: \"from\" in [night-light] has to be a time such as \"20:00\", not \"25:00\"",
            ),
            (
                "[away]\npicture = 0\n",
                "doma.toml:5: \"picture\" in [away] has to be between 1 and 1440 minutes, or \"never\", not 0",
            ),
            (
                "[mouse]\nspeed = 11\n",
                "doma.toml:5: \"speed\" in [mouse] has to be between -10 and 10, not 11",
            ),
            (
                "[power]\nlow-battery = 51\n",
                "doma.toml:5: \"low-battery\" in [power] has to be between 1 and 50 percent, or \"never\", not 51",
            ),
            (
                "[power]\nnearly-empty = \"soon\"\n",
                "doma.toml:5: \"nearly-empty\" in [power] has to be a number of percent, or \"never\", not \"soon\"",
            ),
            (
                "[away-on-battery]\nsleep = \"soon\"\n",
                "doma.toml:5: \"sleep\" in [away-on-battery] has to be a number of minutes, or \"never\", not \"soon\"",
            ),
            (
                "[night-light]\nwarmth = 3400.5\n",
                "doma.toml:5: \"warmth\" in [night-light] has to be a whole number, not 3400.5",
            ),
            (
                "[appearance]\nwallpaper = \"a.jpg\"\n",
                "doma.toml:5: \"wallpaper\" in [appearance] has to be a table such as { file = … }, not \"a.jpg\"",
            ),
            (
                "[files]\n\"~/a\" = true\n",
                "doma.toml:5: \"~/a\" in [files] has to be a table such as { include = … }, not true",
            ),
            // Values that can't be.
            (
                "[system]\nkernel = \"latst\"\n",
                "doma.toml:5: \"kernel\" in [system] can't be \"latst\". Did you mean \"latest\"?",
            ),
            (
                "[system]\nkernel = \"zen\"\n",
                "doma.toml:5: \"kernel\" in [system] can't be \"zen\". Use \"default\" or \"latest\".",
            ),
            (
                "[storage]\nversions-days = -1\n",
                "doma.toml:5: \"versions-days\" in [storage] has to be between 0 and 3650, not -1",
            ),
            (
                "[network]\nopen-ports = [22, 70000]\n",
                "doma.toml:5: \"open-ports\" in [network] has to be between 1 and 65535, not 70000",
            ),
            (
                "[software]\napps = [\"Blender 4\"]\n",
                "doma.toml:5: \"Blender 4\" can't be the name of a package",
            ),
            (
                "[git]\nprivate = \"ext::sh -c x\"\n",
                "doma.toml:5: \"ext::sh -c x\" isn't an address. It has to start with https:// or ssh://, or look like git@example.org:me/doma.git.",
            ),
            (
                "[[shortcut]]\nkeys = \"Super+\"\nopen = \"x\"\n",
                "doma.toml:5: \"Super+\" isn't a shortcut. Write it like \"Super+B\".",
            ),
            (
                "[[shortcut]]\nkeys = \"Supr+B\"\nopen = \"x\"\n",
                "doma.toml:5: unknown key \"Supr\" in \"Supr+B\". Did you mean \"Super\"?",
            ),
            (
                "[files]\n\"/etc/passwd\" = { include = true }\n",
                "doma.toml:5: \"/etc/passwd\" can't be in [files]. Write a path that starts with \"~/\" and has no \"..\", such as \"~/test.txt\".",
            ),
            (
                "[files]\n\"~/x\" = { include = false, encrypted = true }\n",
                "doma.toml:5: \"~/x\" is encrypted but not included. Set include = true, or remove \"encrypted\".",
            ),
            // Something is missing or too much.
            (
                "[appearance]\nwallpaper = { fit = \"fill\" }\n",
                "doma.toml:5: \"wallpaper\" needs \"file\"",
            ),
            (
                "[files]\n\"~/test.txt\" = {}\n",
                "doma.toml:5: \"~/test.txt\" needs \"include\"",
            ),
            (
                "[[shortcut]]\nkeys = \"Super+B\"\n",
                "doma.toml:4: the shortcut \"Super+B\" needs \"open\", \"run\" or \"do\"",
            ),
            (
                "[[shortcut]]\nkeys = \"Super+B\"\nopen = \"x\"\nrun = \"y\"\n",
                "doma.toml:4: the shortcut \"Super+B\" can only have one of \"open\", \"run\" and \"do\"",
            ),
            (
                "[[shortcut]]\nopen = \"x\"\n",
                "doma.toml:4: [[shortcut]] needs \"keys\"",
            ),
            (
                "[[startup]]\n",
                "doma.toml:4: [[startup]] needs \"open\" or \"run\"",
            ),
            (
                "[account]\nfull-name = \"Amber\"\n",
                "doma.toml:5: [account] needs \"name\"",
            ),
            // The same thing twice.
            (
                "[[shortcut]]\nkeys = \"Super+B\"\nopen = \"x\"\n[[shortcut]]\nkeys = \"super + b\"\nopen = \"x\"\n",
                "doma.toml:7: the shortcut \"Super+B\" is already in doma.toml:4. Keep one of them.",
            ),
            (
                "[files]\n\"~/a\" = { include = true }\n\"~/a/\" = { include = false }\n",
                "doma.toml:6: \"~/a\" in [files] is already in doma.toml:5. Keep one of them.",
            ),
            (
                "[[wifi]]\nname = \"Home\"\n[[wifi]]\nname = \"Home\"\n",
                "doma.toml:6: the network \"Home\" is already in doma.toml:4. Keep one of them.",
            ),
            // Imports that aren't.
            (
                "imports = \"a.toml\"\n",
                "doma.toml:4: \"imports\" has to be a list of files such as [\"shortcuts.toml\"], not \"a.toml\"",
            ),
            (
                "imports = [7]\n",
                "doma.toml:4: a file to import has to be text in quotes, not 7",
            ),
            (
                "imports = [\"\"]\n",
                "doma.toml:4: \"\" can't be the name of a file",
            ),
            (
                "imports = [\"https://example.org/a.toml\"]\n",
                "doma.toml:4: \"https://example.org/a.toml\" is an address. Download the file into the profile instead.",
            ),
        ] {
            assert_eq!(problems_with(toml), says, "for:\n{toml}");
        }
    }

    #[test]
    fn a_folder_to_keep_says_what_is_wrong_with_it() {
        let folder = Folder::new(&[(
            "doma.toml",
            &format!("{TOP}[keep]\nfolders = [\n  \"~/Good\",\n  \"~/a/../b\",\n  \"/etc\",\n]\n"),
        )]);
        let says = folder.problems();
        let lines: Vec<&str> = says.lines().collect();
        assert_eq!(lines.len(), 2, "{says}");
        assert!(lines[0].starts_with("doma.toml:7: \"~/a/../b\""), "{says}");
        assert!(lines[1].starts_with("doma.toml:8: \"/etc\""), "{says}");
    }

    #[test]
    fn everything_is_reported_at_once_and_in_order() {
        let folder = Folder::new(&[
            (
                "doma.toml",
                "imports = [\"broken.toml\", \"more.toml\", \"gone.toml\"]\nschema = 1\nnmae = \"x\"\n\n[services]\nprinting = 1\nprinter = true\n",
            ),
            ("broken.toml", "[software\n"),
            ("more.toml", "[storage]\ncleared-days = 9999\n"),
            ("hosts/a/doma.toml", "[software]\napp = [\"foot\"]\n"),
            ("hosts/a/hardware.toml", "platform = \"riscv\"\n"),
            ("hosts/b/doma.toml", "build = \"1.1\"\n"),
        ]);
        let says = folder.problems();
        let places: Vec<&str> = says
            .lines()
            .map(|l| l.split_once(": ").map_or(l, |(place, _)| place))
            .collect();
        assert_eq!(
            places,
            [
                "doma.toml:1",
                "doma.toml:3",
                "doma.toml:6",
                "doma.toml:7",
                "broken.toml:1",
                "more.toml:2",
                "hosts/a/doma.toml:2",
                "hosts/a/hardware.toml:1",
                "hosts/b/doma.toml:1",
            ],
            "{says}"
        );
        assert_eq!(
            folder.codes(),
            [
                "missing-input",
                "unknown-key",
                "wrong-type",
                "unknown-key",
                "syntax",
                "out-of-range",
                "unknown-key",
                "not-a-choice",
                "wrong-place",
            ]
        );
    }

    #[test]
    fn a_typo_is_one_problem_and_not_two() {
        for toml in [
            "shema = 1\n",
            "schema = 1\n[account]\nnmae = \"amber\"\nfull-name = \"Amber\"\n",
            "schema = 1\n[account]\nname = \"Amber Ito\"\nfull-name = \"Amber\"\n",
            "schema = 1\n[[shortcut]]\nkey = \"Super+B\"\nopen = \"x\"\n",
            "schema = 1\n[[shortcut]]\nkeys = \"Super+B\"\nrnu = \"x\"\n",
            "schema = 1\n[files]\n\"~/a\" = { inclde = true }\n",
        ] {
            let folder = Folder::new(&[("doma.toml", toml)]);
            assert_eq!(
                folder.codes().len(),
                1,
                "{}\nfor:\n{toml}",
                folder.problems()
            );
        }
    }

    #[test]
    fn a_problem_that_all_computers_share_is_said_once() {
        let folder = Folder::new(&[
            ("doma.toml", &format!("{TOP}[account]\nfull-name = \"A\"\n")),
            ("hosts/a/doma.toml", ""),
            ("hosts/b/doma.toml", ""),
        ]);
        assert_eq!(folder.codes(), ["missing-key"]);
    }

    #[test]
    fn toml_that_is_none() {
        let folder = Folder::new(&[("doma.toml", "schema = 1\nname = \"open\nbuild = \"1.0\"\n")]);
        assert_eq!(folder.codes(), ["syntax"]);
        assert!(
            folder
                .problems()
                .starts_with("doma.toml:2: not valid TOML: "),
            "{}",
            folder.problems()
        );

        folder.write("doma.toml", "schema = 1\nname = \"a\"\nname = \"b\"\n");
        assert_eq!(
            folder.problems(),
            "doma.toml:3: not valid TOML: duplicate key"
        );

        folder.write("doma.toml", b"schema = 1\nname = \"\xff\"\n");
        assert_eq!(folder.problems(), "doma.toml:2: this isn't text in UTF-8");
    }

    #[test]
    fn two_mistakes_in_the_syntax_are_two_problems() {
        let folder = Folder::new(&[(
            "doma.toml",
            "schema = 1\nname = \nbuild = \"1.0\"\n[services]\nprinting = yes\n",
        )]);
        let says = folder.problems();
        assert!(says.contains("doma.toml:2: "), "{says}");
        assert!(says.contains("doma.toml:5: "), "{says}");
        assert_eq!(folder.codes(), ["syntax", "syntax"]);
    }

    #[test]
    fn lines_count_with_windows_line_ends_too() {
        let toml = "schema = 1\r\n\r\n[services]\r\nprinting = 1\r\n";
        let folder = Folder::new(&[("doma.toml", toml)]);
        assert!(folder.problems().starts_with("doma.toml:4: "));
    }

    #[test]
    fn what_a_file_says_cannot_reach_the_terminal() {
        let says = problems_with(
            "\"\\u001b[31mred\" = 1\n[software]\napps = [\"\\u001b]0;x\\u0007\"]\n[[shortcut]]\nkeys = \"Super+B\"\nrun = \"ls # \\u202e txt.exe\"\n",
        );
        assert_eq!(says.lines().count(), 3, "{says}");
        assert!(
            !says.contains(|c: char| c.is_control() && c != '\n' || c == '\u{202e}'),
            "{says:?}"
        );
    }

    /// Names of files come from strangers as well.
    #[test]
    fn what_a_file_is_called_cannot_reach_the_terminal() {
        let evil = "ev\u{1b}[31mil";
        let folder = Folder::new(&[
            (
                "doma.toml",
                &format!(
                    "imports = [\"a.toml\"]\n{TOP}[appearance]\nwallpaper = {{ file = \"b.jpg\" }}\n"
                ),
            ),
            (&format!("{evil}.toml"), "x = 1\n"),
            (&format!("{evil}/b.jpg"), ""),
            (&format!("hosts/{evil}/doma.toml"), "x = 1\n"),
            ("hosts/a/doma.toml", "x = 1\n"),
        ]);
        folder
            .link("a.toml", format!("{evil}.toml"))
            .link("b.jpg", format!("{evil}/b.jpg"));
        assert_eq!(
            folder.problems(),
            "doma.toml:1: \"a.toml\" is a link to a name with characters that can't be shown. Give the file another name.\n\
             doma.toml:6: \"b.jpg\" is a link to a name with characters that can't be shown. Give the file another name.\n\
             hosts/a/doma.toml:1: unknown key \"x\" at the top\n\
             hosts/ev\\u{1b}[31mil: this can't be the name of a computer. Use small letters, digits and \"-\"."
        );
        // Somebody else's link can name the entry point.
        for entry in [format!("{evil}.toml"), format!("{evil}/gone.toml")] {
            let says = Profile::load(folder.path(), Some(&entry)).expect_err("an odd name");
            assert!(!says.to_string().contains('\u{1b}'), "{says:?}");
            assert_eq!(says.0[0].code, "missing-entry");
        }
    }

    #[test]
    fn every_way_of_writing_has_its_line() {
        for (toml, line) in [
            ("services.printing = 1", 4),
            ("\n\nservices . printing = 1", 6),
            ("services = {\n  printing = 1,\n}", 5),
            ("[services]\n\n# x\n\"printing\" = 1", 7),
            ("[appearance.wallpaper]\nfit = \"x\"\nfile = \"\"", 5),
            (
                "shortcut = [\n  { keys = \"F5\", open = \"x\" },\n  {\n    keys = \"F6\",\n    open = 1,\n  },\n]",
                8,
            ),
            ("nothing.at.all = 1", 4),
            ("\n[nothing.at.all]", 5),
        ] {
            let says = problems_with(toml);
            assert!(
                says.starts_with(&format!("doma.toml:{line}: ")),
                "{says}\nfor\n{toml}"
            );
        }
    }

    #[test]
    fn a_profile_made_to_annoy_has_an_end() {
        let gone: String = (0..20_000)
            .map(|i| format!("\"assets/{i}.pem\",\n"))
            .collect();
        let unknown: String = (0..20_000).map(|i| format!("printin{i} = 1\n")).collect();
        let folder = Folder::new(&[(
            "doma.toml",
            &format!("{TOP}[network]\ncertificates = [\n{gone}]\n[services]\n{unknown}"),
        )]);
        for i in 0..2000 {
            folder.write(&format!("assets/{i}.txt"), "");
        }
        let codes = folder.codes();
        assert_eq!(codes.len(), 1001);
        assert_eq!(codes[1000], "more-problems");
        assert!(
            folder
                .problems()
                .ends_with("\nThere may be more problems. Fix these first.")
        );
    }

    #[test]
    fn long_values_are_cut() {
        let says = problems_with(&format!(
            "[software]\napps = [\"{}\"]\n",
            "x y".repeat(5000)
        ));
        assert!(says.len() < 200, "{says}");
    }
}

mod imports {
    use super::*;

    #[test]
    fn parts_are_found_next_to_the_file_that_names_them() {
        let folder = Folder::new(&[
            (
                "doma.toml",
                &format!("imports = [\"look/look.toml\", \"apps.toml\"]\n{TOP}"),
            ),
            (
                "look/look.toml",
                "imports = [\"night/night.toml\"]\n[appearance]\nwallpaper = { file = \"harbor.jpg\" }\n",
            ),
            ("look/harbor.jpg", ""),
            (
                "look/night/night.toml",
                "imports = [\"../../certificates.toml\"]\n[night-light]\non = true\n",
            ),
            (
                "certificates.toml",
                "[network]\ncertificates = [\"look/../a.pem\"]\n",
            ),
            ("a.pem", ""),
            ("apps.toml", "[software]\napps = [\"firefox\"]\n"),
        ]);
        let setup = folder.setup(None);
        assert_eq!(
            setup.appearance.wallpaper.map(|w| w.file).as_deref(),
            Some("look/harbor.jpg")
        );
        assert!(setup.night_light.on);
        assert_eq!(setup.network.certificates, ["a.pem"]);
        assert_eq!(folder.load().assets(None), ["a.pem", "look/harbor.jpg"]);
    }

    #[test]
    fn lists_are_joined() {
        let folder = Folder::new(&[
            (
                "doma.toml",
                &format!(
                    "imports = [\"b.toml\", \"a.toml\"]\n{TOP}[software]\napps = [\"krita\", \"foot\"]\n[network]\ndns = [\"9.9.9.9\"]\nopen-ports = [443]\n[keep]\nfolders = [\"~/Documents\"]\n"
                ),
            ),
            (
                "a.toml",
                "[software]\napps = [\"blender\", \"foot\"]\n[network]\ndns = [\"8.8.8.8\", \"9.9.9.9\"]\nopen-ports = [80, 8080]\n[keep]\nfolders = [\"~/Documents/\"]\n",
            ),
            ("b.toml", "[network]\ndns = [\"1.1.1.1\"]\n"),
        ]);
        let setup = folder.setup(None);
        // It doesn't matter which file something is in, unless the order means something.
        assert_eq!(setup.software.apps, ["blender", "foot", "krita"]);
        assert_eq!(setup.network.open_ports, [80, 443, 8080]);
        assert_eq!(setup.network.dns, ["9.9.9.9", "1.1.1.1", "8.8.8.8"]);
        assert_eq!(setup.keep.folders, ["~/Documents"]);
    }

    #[test]
    fn any_other_setting_is_in_one_file_only() {
        let folder = Folder::new(&[
            (
                "doma.toml",
                &format!("imports = [\"a.toml\"]\n{TOP}[night-light]\non = true\n"),
            ),
            // The same section is fine, and so is another key in it.
            ("a.toml", "[night-light]\nwarmth = 3000\non = true\n"),
        ]);
        assert_eq!(
            folder.problems(),
            "a.toml:3: \"on\" in [night-light] is already set in doma.toml:6. Keep one of them."
        );
        assert_eq!(folder.codes(), ["set-twice"]);
        folder.write("a.toml", "[night-light]\nwarmth = 3000\n");
        assert_eq!(folder.setup(None).night_light.warmth, 3000);

        folder.write(
            "doma.toml",
            format!(
                "imports = [\"a.toml\"]\n{TOP}[[shortcut]]\nkeys = \"Super+B\"\nopen = \"x\"\n"
            ),
        );
        folder.write(
            "a.toml",
            "[[shortcut]]\nkeys = \"b + super\"\nopen = \"y\"\n",
        );
        assert_eq!(
            folder.problems(),
            "a.toml:1: the shortcut \"Super+B\" is already in doma.toml:5. Keep one of them."
        );
    }

    #[test]
    fn what_the_whole_profile_is_about_stays_in_the_entry() {
        let folder = Folder::new(&[
            ("doma.toml", "imports = [\"a.toml\"]\nschema = 1\n"),
            ("a.toml", "schema = 1\nname = \"x\"\nbuild = \"1.0\"\n"),
        ]);
        assert_eq!(
            folder.problems(),
            "a.toml:2: \"name\" can only be in doma.toml\n\
             a.toml:3: \"build\" can only be in doma.toml, because all your computers use the same versions"
        );
        folder.write("a.toml", "schema = 2\n");
        assert_eq!(
            folder.problems(),
            "a.toml:1: \"schema\" is 2 here and 1 in doma.toml. They have to match."
        );
        folder.write("a.toml", "schema = 1\n");
        assert_eq!(folder.problems(), "");
        // It doesn't stand in for the one that is required.
        folder.write("doma.toml", "imports = [\"a.toml\"]\n");
        assert_eq!(folder.codes(), ["missing-schema"]);
    }

    #[test]
    fn a_missing_one_with_a_guess() {
        let folder = Folder::new(&[
            (
                "doma.toml",
                &format!(
                    "imports = [\n  \"shortcut.toml\",\n  \"nothing.toml\",\n  \"parts\",\n]\n{TOP}[appearance]\nwallpaper = {{ file = \"assets/harbour.jpg\" }}\n"
                ),
            ),
            ("shortcuts.toml", ""),
            ("parts/x.toml", ""),
            ("assets/harbor.jpg", ""),
        ]);
        assert_eq!(
            folder.problems(),
            "doma.toml:2: \"shortcut.toml\" doesn't exist. Did you mean \"shortcuts.toml\"?\n\
             doma.toml:3: \"nothing.toml\" doesn't exist\n\
             doma.toml:4: \"parts\" is a folder, not a file\n\
             doma.toml:10: \"assets/harbour.jpg\" doesn't exist. Did you mean \"assets/harbor.jpg\"?"
        );
        assert_eq!(
            folder.codes(),
            [
                "missing-input",
                "missing-input",
                "not-a-file",
                "missing-input"
            ]
        );
    }

    #[test]
    fn circles() {
        let folder = Folder::new(&[("doma.toml", &format!("imports = [\"doma.toml\"]\n{TOP}"))]);
        assert_eq!(
            folder.problems(),
            "doma.toml:1: these files import each other: doma.toml, doma.toml"
        );
        assert_eq!(folder.codes(), ["import-cycle"]);

        folder
            .write("doma.toml", format!("imports = [\"a.toml\"]\n{TOP}"))
            .write("a.toml", "imports = [\"parts/b.toml\"]\n")
            .write("parts/b.toml", "\nimports = [\"../a.toml\"]\n");
        assert_eq!(
            folder.problems(),
            "parts/b.toml:2: these files import each other: a.toml, parts/b.toml, a.toml"
        );

        // Under another name, it is still the same file.
        folder
            .write("parts/b.toml", "imports = [\"./x/../again.toml\"]\n")
            .write("parts/x/y", "")
            .link("parts/again.toml", "../a.toml");
        assert_eq!(folder.codes(), ["import-cycle"]);
    }

    #[test]
    fn the_same_part_twice_counts_once() {
        let folder = Folder::new(&[
            (
                "doma.toml",
                &format!("imports = [\"a.toml\", \"b.toml\", \"a.toml\"]\n{TOP}"),
            ),
            ("a.toml", "imports = [\"c.toml\"]\n"),
            ("b.toml", "imports = [\"c.toml\"]\n"),
            ("c.toml", "[night-light]\non = true\n"),
        ]);
        assert!(folder.setup(None).night_light.on);
    }

    #[test]
    fn a_long_chain_and_too_many_files() {
        let chain = |length: usize| {
            let folder = Folder::new(&[("doma.toml", &format!("imports = [\"1.toml\"]\n{TOP}"))]);
            for i in 1..length {
                let next = i + 1;
                let text = if next == length {
                    String::new()
                } else {
                    format!("imports = [\"{next}.toml\"]\n")
                };
                folder.write(&format!("{i}.toml"), text);
            }
            folder
        };
        assert_eq!(chain(256).problems(), "");
        assert_eq!(
            chain(257).problems(),
            "255.toml:1: a profile can have up to 256 TOML files"
        );
    }

    #[test]
    fn a_file_that_is_too_large() {
        let folder = Folder::new(&[("doma.toml", &format!("imports = [\"a.toml\"]\n{TOP}"))]);
        folder.write("a.toml", "#".repeat(1024 * 1024));
        assert_eq!(folder.problems(), "");
        folder.write("a.toml", "#".repeat(1024 * 1024 + 1));
        assert_eq!(folder.problems(), "a.toml: larger than 1 MiB");
        assert_eq!(folder.codes(), ["too-large"]);
    }
}

mod entry_points {
    use super::*;

    #[test]
    fn another_one() {
        let folder = Folder::new(&[
            (
                "amber.toml",
                &format!("imports = [\"parts/a.toml\"]\n{TOP}"),
            ),
            ("parts/a.toml", "[software]\napps = [\"foot\"]\n"),
            (
                "deep/er.toml",
                &format!("imports = [\"../parts/a.toml\"]\n{TOP}"),
            ),
        ]);
        for entry in [
            "amber.toml",
            "./amber.toml",
            "deep/../amber.toml",
            "deep/er.toml",
        ] {
            let profile = folder.load_entry(Some(entry));
            let setup = profile.setup(None).unwrap_or_else(|p| panic!("{p}"));
            assert_eq!(setup.software.apps, ["foot"], "{entry}");
        }
        let says = Profile::load(folder.path(), None).expect_err("there is no doma.toml");
        assert_eq!(
            folder.without_root(&says.to_string()),
            "doma.toml: not found in ROOT. Name another file if the profile starts elsewhere."
        );
        assert_eq!(says.0[0].code, "missing-entry");
        let says = Profile::load(folder.path(), Some("ambr.toml")).expect_err("a typo");
        assert_eq!(
            folder.without_root(&says.to_string()),
            "ambr.toml: not found in ROOT. Did you mean \"amber.toml\"?"
        );
    }

    #[test]
    fn those_that_are_none() {
        let outside = Folder::new(&[("doma.toml", TOP)]);
        let folder = Folder::new(&[
            ("doma.toml", TOP),
            ("parts/a.toml", TOP),
            ("hosts/a/doma.toml", ""),
        ]);
        folder.link("link.toml", outside.path().join("doma.toml"));
        let name = outside.path().file_name().expect("a name").to_owned();
        let up = format!("../{}/doma.toml", name.to_string_lossy());
        let absolute = outside.path().join("doma.toml");
        for (entry, code) in [
            (up.as_str(), "escapes-root"),
            (absolute.to_str().expect("text"), "escapes-root"),
            ("link.toml", "escapes-root"),
            ("parts", "not-a-file"),
            ("", "not-a-file"),
            ("a\0b", "missing-entry"),
            ("hosts/a/doma.toml", "wrong-place"),
        ] {
            let says = Profile::load(folder.path(), Some(entry)).expect_err(entry);
            assert_eq!(says.0.len(), 1, "{entry}: {says}");
            assert_eq!(says.0[0].code, code, "{entry}: {says}");
        }
    }

    #[test]
    fn no_folder_at_all() {
        let folder = Folder::new(&[("file", "")]);
        for path in ["gone", "file"] {
            let says = Profile::load(&folder.path().join(path), None).expect_err(path);
            assert_eq!(says.0[0].code, "missing-entry", "{says}");
        }
    }
}

mod staying_inside {
    use super::*;

    /// A secret next to the profile, where no profile may look.
    fn neighbours() -> (Folder, PathBuf, String) {
        let both = Folder::new(&[
            ("secret.toml", "[software]\napps = [\"stolen\"]\n"),
            ("profile/doma.toml", TOP),
            ("profile/assets/real.jpg", ""),
        ]);
        let profile = both.path().join("profile");
        let secret = both.path().join("secret.toml");
        let secret = secret.to_str().expect("text").to_owned();
        (both, profile, secret)
    }

    fn says(profile: &Path) -> Vec<(String, String)> {
        match Profile::load(profile, None) {
            Ok(_) => Vec::new(),
            Err(p) => p.0.into_iter().map(|p| (p.code, p.message)).collect(),
        }
    }

    #[test]
    fn by_path() {
        let (both, profile, secret) = neighbours();
        let home =
            "\"~/secret.toml\" has to be a path inside the profile, such as \"assets/harbor.jpg\"";
        let up = "leads outside the profile. Copy the file into the profile instead.";
        for (path, message) in [
            ("../secret.toml", format!("\"../secret.toml\" {up}")),
            (
                "assets/../../secret.toml",
                format!("\"assets/../../secret.toml\" {up}"),
            ),
            // On paper, whether the folder exists or not.
            (
                "nothing/../../secret.toml",
                format!("\"nothing/../../secret.toml\" {up}"),
            ),
            // Out and in again. Where that leads depends on the name of a folder that isn't in the profile.
            (
                "../profile/assets/real.jpg",
                format!("\"../profile/assets/real.jpg\" {up}"),
            ),
            ("~/secret.toml", home.to_owned()),
        ] {
            for toml in [
                format!("imports = [\"{path}\"]\n{TOP}"),
                format!("{TOP}[appearance]\nwallpaper = {{ file = \"{path}\" }}\n"),
                format!("{TOP}[network]\ncertificates = [\"{path}\"]\n"),
            ] {
                both.write("profile/doma.toml", toml);
                assert_eq!(
                    says(&profile),
                    [("escapes-root".to_owned(), message.clone())],
                    "{path}"
                );
            }
        }
        both.write(
            "profile/doma.toml",
            format!("imports = [\"{secret}\"]\n{TOP}"),
        );
        assert_eq!(says(&profile)[0].0, "escapes-root");
    }

    #[test]
    fn by_link_at_any_level() {
        let (both, profile, secret) = neighbours();
        both.link("profile/file.toml", "../secret.toml")
            .link("profile/absolute.toml", &secret)
            .link("profile/folder", "..")
            .link("profile/deep/er/folder", "../../..")
            .link("profile/first.toml", "second.toml")
            .link("profile/second.toml", "file.toml")
            .link("profile/self", &profile)
            .link("profile/proc.toml", "/proc/self/environ");
        for (path, link) in [
            ("file.toml", "file.toml"),
            ("absolute.toml", "absolute.toml"),
            ("folder/secret.toml", "folder"),
            ("deep/er/folder/secret.toml", "deep/er/folder"),
            ("deep/../folder/secret.toml", "folder"),
            ("first.toml", "first.toml"),
            // An absolute link leads elsewhere on another computer.
            ("self/assets/real.jpg", "self"),
            ("proc.toml", "proc.toml"),
        ] {
            both.write(
                "profile/doma.toml",
                format!("imports = [\"{path}\"]\n{TOP}"),
            );
            assert_eq!(
                says(&profile),
                [(
                    "escapes-root".to_owned(),
                    format!("\"{link}\" is a link that leads outside the profile")
                )],
                "{path}"
            );
        }
    }

    #[test]
    fn links_that_stay_inside_are_fine() {
        let folder = Folder::new(&[
            (
                "doma.toml",
                &format!(
                    "imports = [\"link.toml\"]\n{TOP}[appearance]\nwallpaper = {{ file = \"current/wallpaper.jpg\" }}\n"
                ),
            ),
            (
                "parts/night.toml",
                "imports = [\"more.toml\"]\n[night-light]\non = true\n",
            ),
            ("parts/more.toml", "[services]\nprinting = true\n"),
            ("sets/harbor/wallpaper.jpg", ""),
        ]);
        folder
            .link("link.toml", "parts/night.toml")
            .link("current", "sets/harbor");
        let setup = folder.setup(None);
        assert!(setup.night_light.on);
        // Next to the file itself, not next to the link.
        assert!(setup.services["printing"]);
        assert_eq!(folder.load().assets(None), ["sets/harbor/wallpaper.jpg"]);
    }

    #[test]
    fn computers_behind_links_that_stay_inside() {
        let folder = Folder::new(&[
            ("doma.toml", TOP),
            (
                "machines/old/doma.toml",
                "imports = [\"more.toml\"]\n[appearance]\nwallpaper = { file = \"../../harbor.jpg\" }\n",
            ),
            ("machines/old/more.toml", "[services]\nprinting = true\n"),
            ("shared.toml", "[software]\napps = [\"foot\"]\n"),
            ("harbor.jpg", ""),
        ]);
        folder
            .link("hosts/desktop", "../machines/old")
            .link("hosts/thinkpad/doma.toml", "../../shared.toml");
        let desktop = folder.setup(Some("desktop"));
        assert!(desktop.services["printing"]);
        assert_eq!(
            desktop.appearance.wallpaper.map(|w| w.file).as_deref(),
            Some("harbor.jpg")
        );
        assert_eq!(folder.setup(Some("thinkpad")).software.apps, ["foot"]);
        assert_eq!(folder.load().computers(), ["desktop", "thinkpad"]);
    }

    #[test]
    fn links_to_nowhere() {
        let folder = Folder::new(&[(
            "doma.toml",
            &format!("imports = [\"round.toml\", \"gone.toml\"]\n{TOP}"),
        )]);
        folder
            .link("round.toml", "about.toml")
            .link("about.toml", "round.toml")
            .link("gone.toml", "nothing.toml");
        assert_eq!(
            folder.problems(),
            "doma.toml:1: \"round.toml\" is a link that leads nowhere\n\
             doma.toml:1: \"gone.toml\" is a link that leads nowhere"
        );
    }

    #[test]
    fn the_folders_of_computers() {
        let (both, profile, _) = neighbours();
        both.write("elsewhere/doma.toml", "[software]\napps = [\"stolen\"]\n")
            .link("profile/hosts/a", "../../elsewhere")
            .link("profile/hosts/b/doma.toml", "../../../secret.toml")
            .link("profile/hosts/c/hardware.toml", "/etc/passwd");
        let codes: Vec<String> = says(&profile).into_iter().map(|(code, _)| code).collect();
        assert_eq!(codes, ["escapes-root"; 3]);

        let (both, profile, _) = neighbours();
        both.write("elsewhere/a/doma.toml", "")
            .link("profile/hosts", "../elsewhere");
        assert_eq!(
            says(&profile),
            [(
                "escapes-root".to_owned(),
                "\"hosts\" is a link that leads outside the profile".to_owned()
            )]
        );
    }

    #[test]
    fn a_computers_files_stay_inside_too() {
        let (both, profile, _) = neighbours();
        both.write(
            "profile/hosts/a/doma.toml",
            "imports = [\"../../../secret.toml\"]\n[appearance]\nwallpaper = { file = \"../../assets/real.jpg\" }\n",
        );
        assert_eq!(says(&profile).len(), 1);
        assert_eq!(says(&profile)[0].0, "escapes-root");
        // Up to the root is fine.
        both.write(
            "profile/hosts/a/doma.toml",
            "[appearance]\nwallpaper = { file = \"../../assets/real.jpg\" }\n",
        );
        let loaded = Profile::load(&profile, None).unwrap_or_else(|p| panic!("{p}"));
        assert_eq!(loaded.assets(Some("a")), ["assets/real.jpg"]);
        assert_eq!(loaded.assets(None), [""; 0]);
    }

    /// Opening a pipe would wait for somebody to write into it.
    #[test]
    fn pipes_and_sockets_are_no_files() {
        let folder = Folder::new(&[(
            "doma.toml",
            &format!(
                "imports = [\"socket.toml\"]\n{TOP}[appearance]\nwallpaper = {{ file = \"socket.toml\" }}\n"
            ),
        )]);
        let _socket = std::os::unix::net::UnixListener::bind(folder.path().join("socket.toml"))
            .expect("a socket");
        assert_eq!(folder.codes(), ["not-a-file"; 2]);
    }

    #[test]
    fn the_profile_itself_can_be_behind_a_link() {
        let (both, _, _) = neighbours();
        both.link("current", "profile");
        assert!(Profile::load(&both.path().join("current"), None).is_ok());
    }
}

mod several_computers {
    use super::*;

    fn two(shared: &str, desktop: &str, thinkpad: &str) -> Folder {
        Folder::new(&[
            ("doma.toml", &format!("{TOP}{shared}")),
            ("hosts/desktop/doma.toml", desktop),
            ("hosts/thinkpad/doma.toml", thinkpad),
        ])
    }

    #[test]
    fn lists_add_up_and_everything_else_is_replaced() {
        let folder = two(
            "[software]\napps = [\"firefox\"]\n[night-light]\non = true\nwarmth = 3000\n[services]\nprinting = true\n[keep]\nfolders = [\"~/Documents\"]\n[files]\n\"~/a\" = { include = true }\n\"~/b\" = { include = true }\n",
            "[software]\napps = [\"blender\", \"firefox\"]\n[night-light]\nwarmth = 5000\n[services]\ntailscale = true\nprinting = false\n[keep]\nfolders = [\"~/Renders\"]\n[files]\n\"~/b/\" = { include = true, encrypted = true }\n\"~/c\" = { include = true }\n",
            "",
        );
        let desktop = folder.setup(Some("desktop"));
        assert_eq!(desktop.software.apps, ["blender", "firefox"]);
        assert_eq!(desktop.night_light.warmth, 5000);
        assert!(desktop.night_light.on, "only what it says itself");
        assert!(!desktop.services["printing"]);
        assert!(desktop.services["tailscale"]);
        assert_eq!(desktop.keep.folders, ["~/Documents", "~/Renders"]);
        assert_eq!(desktop.files.len(), 3);
        assert!(desktop.files["~/b"].encrypted);

        // Another computer has none of it, and neither has the common part.
        for other in [Some("thinkpad"), None] {
            let setup = folder.setup(other);
            assert_eq!(setup.software.apps, ["firefox"]);
            assert_eq!(setup.night_light.warmth, 3000);
            assert!(setup.services["printing"]);
            assert_eq!(setup.keep.folders, ["~/Documents"]);
            assert_eq!(setup.files.len(), 2);
            assert!(!setup.files["~/b"].encrypted);
        }
    }

    #[test]
    fn names_of_earlier_versions_are_read_as_the_present_ones() {
        let does = [
            ("open = \"files\"", Some("explorer"), None),
            ("open = \"tray\"", Some("changes"), None),
            ("do = \"hide-window\"", None, Some("minimize-window")),
            ("do = \"zoom-window\"", None, Some("maximize-window")),
            ("do = \"workspace-1\"", None, Some("nothing")),
            ("do = \"workspace-9\"", None, Some("nothing")),
        ];
        let mut text = "[[startup]]\nopen = \"files\"\n".to_owned();
        for (at, (says, ..)) in does.iter().enumerate() {
            text += &format!("[[shortcut]]\nkeys = \"Super+F{}\"\n{says}\n", at + 1);
        }
        let setup = setup_with(&text);
        assert_eq!(setup.startup[0].open.as_deref(), Some("explorer"));
        for (at, (says, open, action)) in does.iter().enumerate() {
            let shortcut = &setup.shortcuts[at];
            assert_eq!(shortcut.open.as_deref(), *open, "{says}");
            assert_eq!(shortcut.action.as_deref(), *action, "{says}");
        }
        // Nobody is told to use an old one, and what never was a name still isn't one.
        let problems = problems_with("[[shortcut]]\nkeys = \"Super+B\"\ndo = \"workspace-10\"\n");
        assert!(!problems.contains("workspace-1\""), "{problems}");
        assert!(problems.contains("maximize-window"), "{problems}");
    }

    #[test]
    fn a_shortcut_on_the_same_keys_is_the_same_setting() {
        let folder = two(
            "[[shortcut]]\nkeys = \"Super+B\"\nopen = \"blender\"\n[[shortcut]]\nkeys = \"Super+F\"\nopen = \"firefox\"\n",
            "[[shortcut]]\nkeys = \"win + b\"\nrun = \"foot\"\n",
            "[[shortcut]]\nkeys = \"Super+T\"\nopen = \"foot\"\n",
        );
        let keys = |computer| -> Vec<(String, Option<String>)> {
            let setup = folder.setup(computer);
            setup
                .shortcuts
                .into_iter()
                .map(|s| (s.keys, s.open))
                .collect()
        };
        let b = ("Super+B".to_owned(), Some("blender".to_owned()));
        let f = ("Super+F".to_owned(), Some("firefox".to_owned()));
        let t = ("Super+T".to_owned(), Some("foot".to_owned()));
        assert_eq!(
            keys(Some("desktop")),
            [("Super+B".to_owned(), None), f.clone()],
            "nothing of the shared one is left"
        );
        assert_eq!(keys(Some("thinkpad")), [b.clone(), f.clone(), t]);
        assert_eq!(keys(None), [b, f]);
    }

    #[test]
    fn a_section_can_be_split_between_all_and_one() {
        let folder = two(
            "[account]\nfull-name = \"Amber\"\n[software]\napps = [\"foot\"]\n",
            "[account]\nname = \"amber\"\n",
            "[account]\nname = \"ada\"\nfull-name = \"Ada\"\n",
        );
        let account = |computer| {
            let account = folder.setup(computer).account.expect("an account");
            (account.name, account.full_name.unwrap_or_default())
        };
        assert_eq!(account(Some("desktop")), ("amber".into(), "Amber".into()));
        assert_eq!(account(Some("thinkpad")), ("ada".into(), "Ada".into()));

        // Nobody signs in as nobody, so the common part has no account. Everything else is there.
        let common = folder.setup(None);
        assert_eq!(common.account, None);
        assert_eq!(common.software.apps, ["foot"]);
        let profile = folder.load();
        assert!(profile.file_entries(None).is_ok());
        assert!(profile.to_single_file(None).is_ok());
        let merged = profile.merged(None, Schema::current());
        let merged = merged.unwrap_or_else(|p| panic!("{p}"));
        assert_eq!(merged["account"]["full-name"], "Amber");
    }

    #[test]
    fn the_full_name_can_be_set_for_all_at_once() {
        let folder = two(
            "",
            "[account]\nname = \"amber\"\n",
            "[account]\nname = \"ada\"\n",
        );
        let mut profile = folder.load();
        let change = Change::Set {
            key: "account.full-name".into(),
            value: "Amber Li".into(),
            computers: Computers::All,
        };
        profile.apply(&change).unwrap_or_else(|p| panic!("{p}"));
        for computer in ["desktop", "thinkpad"] {
            let setup = profile.setup(Some(computer));
            let setup = setup.unwrap_or_else(|p| panic!("{p}"));
            let account = setup.account.expect("an account");
            assert_eq!(account.full_name.as_deref(), Some("Amber Li"));
        }
    }

    #[test]
    fn what_only_one_of_them_lacks_names_it() {
        let folder = two(
            "[account]\nfull-name = \"Amber\"\n",
            "[account]\nname = \"amber\"\n",
            "",
        );
        folder.write("hosts/nas/hardware.toml", "");
        assert_eq!(
            folder.problems(),
            "doma.toml:5: [account] needs \"name\". It is missing on \"nas\" and \"thinkpad\"."
        );
        assert_eq!(folder.codes(), ["missing-key"]);

        // A typo on one computer doesn't hide what is missing on another.
        folder
            .write("hosts/nas/doma.toml", "[account]\nnmae = \"amber\"\n")
            .write("hosts/desktop/doma.toml", "");
        assert_eq!(
            folder.problems(),
            "doma.toml:5: [account] needs \"name\". It is missing on \"desktop\" and \"thinkpad\".\n\
             hosts/nas/doma.toml:2: unknown key \"nmae\" in [account]. Did you mean \"name\"?"
        );
    }

    /// Nothing may disappear without a word.
    #[test]
    fn a_folder_that_cannot_be_opened_is_a_problem() {
        let folder = two("", "", "[software]\napps = [\"foot\"]\n");
        for (closed, mode, says) in [
            (
                "hosts/thinkpad",
                0o000,
                "hosts/thinkpad: this folder can't be read: you aren't allowed to read it",
            ),
            (
                "hosts/thinkpad",
                0o600,
                "hosts/thinkpad: this folder can't be read: you aren't allowed to read it",
            ),
            (
                "hosts",
                0o000,
                "hosts: this folder can't be read: you aren't allowed to read it",
            ),
            (
                "hosts",
                0o600,
                "hosts/desktop: \"hosts/desktop\" can't be read: you aren't allowed to read it\n\
                 hosts/thinkpad: \"hosts/thinkpad\" can't be read: you aren't allowed to read it",
            ),
        ] {
            let path = folder.path().join(closed);
            let set = |mode| {
                fs::set_permissions(&path, fs::Permissions::from_mode(mode)).expect("my own folder")
            };
            set(mode);
            // Nothing is closed to root.
            let is_root = fs::metadata(path.join(".")).is_ok();
            let (problems, codes) = (folder.problems(), folder.codes());
            set(0o755);
            if !is_root {
                assert_eq!(problems, says, "{closed} with {mode:o}");
                assert!(codes.iter().all(|c| c == "unreadable"), "{codes:?}");
            }
        }
        assert_eq!(folder.load().computers(), ["desktop", "thinkpad"]);
    }

    #[test]
    fn an_own_wallpaper_replaces_the_whole_record() {
        let folder = two(
            "[appearance]\nwallpaper = { file = \"a.jpg\", fit = \"tile\" }\n",
            "[appearance]\nwallpaper = { file = \"b.jpg\" }\n",
            "",
        );
        folder.write("a.jpg", "").write("hosts/desktop/b.jpg", "");
        let wallpaper = |computer| folder.setup(computer).appearance.wallpaper;
        assert_eq!(
            wallpaper(Some("desktop")),
            Some(Wallpaper {
                file: "hosts/desktop/b.jpg".into(),
                fit: Fit::Fill
            })
        );
        assert_eq!(wallpaper(Some("thinkpad")).map(|w| w.fit), Some(Fit::Tile));
    }

    #[test]
    fn the_same_rules_hold_inside_a_computers_own_files() {
        let folder = two(
            "[night-light]\non = true\n",
            "imports = [\"night.toml\"]\n[night-light]\non = false\n",
            "",
        );
        folder.write("hosts/desktop/night.toml", "[night-light]\non = false\n");
        assert_eq!(
            folder.problems(),
            "hosts/desktop/night.toml:2: \"on\" in [night-light] is already set in hosts/desktop/doma.toml:3. Keep one of them."
        );
        folder.write("hosts/desktop/night.toml", "[night-light]\nwarmth = 2000\n");
        assert_eq!(folder.setup(Some("desktop")).night_light.warmth, 2000);
        assert_eq!(folder.setup(None).night_light.warmth, 3400);
    }

    #[test]
    fn a_file_is_for_all_or_for_one() {
        let folder = two(
            "",
            "imports = [\"../../laptops.toml\"]\n",
            "imports = [\"../../laptops.toml\"]\n",
        );
        folder.write("laptops.toml", "");
        assert_eq!(
            folder.problems(),
            "hosts/thinkpad/doma.toml:1: \"laptops.toml\" is already imported by hosts/desktop/doma.toml. A file is for all computers or for one of them."
        );
        assert_eq!(folder.codes(), ["import-in-two-layers"]);

        let folder = two("", "imports = [\"../../doma.toml\"]\n", "");
        assert_eq!(folder.codes(), ["import-in-two-layers"]);

        // One of them alone may have a part anywhere.
        let folder = two("", "imports = [\"../../render.toml\"]\n", "");
        folder.write("render.toml", "[software]\napps = [\"blender\"]\n");
        assert_eq!(folder.setup(Some("desktop")).software.apps, ["blender"]);
        assert_eq!(folder.setup(Some("thinkpad")).software.apps, [""; 0]);
    }

    #[test]
    fn nobody_else_reads_the_files_of_a_computer() {
        let folder = Folder::new(&[
            (
                "doma.toml",
                &format!(
                    "imports = [\n\"hosts/a/more.toml\",\n\"hosts/a/doma.toml\",\n\"hosts/a/hardware.toml\"]\n{TOP}"
                ),
            ),
            ("hosts/a/doma.toml", ""),
            ("hosts/a/more.toml", ""),
            ("hosts/a/hardware.toml", ""),
            ("hosts/b/doma.toml", "imports = [\"../a/more.toml\"]\n"),
        ]);
        assert_eq!(
            folder.problems(),
            "doma.toml:2: \"hosts/a/more.toml\" belongs to a. Only the files of that computer can import it.\n\
             doma.toml:3: \"hosts/a/doma.toml\" belongs to a. Only the files of that computer can import it.\n\
             doma.toml:4: \"hosts/a/hardware.toml\" is read without an import. Remove it from this list.\n\
             hosts/b/doma.toml:1: \"../a/more.toml\" belongs to a. Only the files of that computer can import it."
        );
    }

    #[test]
    fn a_link_cannot_make_two_computers_one() {
        let folder = two("", "[night-light]\non = true\n", "");
        folder.link("hosts/twin", "desktop");
        assert_eq!(folder.codes(), ["import-in-two-layers"]);
        assert!(folder.problems().starts_with("hosts/twin/doma.toml: "));
    }

    #[test]
    fn who_is_a_computer() {
        let folder = Folder::new(&[
            ("doma.toml", TOP),
            ("hosts/thinkpad/hardware.toml", ""),
            ("hosts/desktop/doma.toml", ""),
            ("hosts/README.md", ""),
            ("hosts/empty/notes.txt", ""),
            ("hosts/My Photos/a.jpg", ""),
            ("hosts/.git/doma.toml", "nonsense"),
        ]);
        let profile = folder.load();
        assert_eq!(profile.computers(), ["desktop", "thinkpad"]);
        let says = profile.setup(Some("thinkpda")).expect_err("a typo");
        assert_eq!(
            says.to_string(),
            "There is no computer \"thinkpda\" in this profile. Did you mean \"thinkpad\"?"
        );
        let says = profile.setup(Some("amiga")).expect_err("another one");
        assert_eq!(
            says.to_string(),
            "There is no computer \"amiga\" in this profile. It has \"desktop\" and \"thinkpad\"."
        );
        assert_eq!(says.0[0].code, "unknown-computer");
        assert!(profile.hardware("amiga").is_err());
        let says = profile.hardware("desktop").expect_err("there is no file");
        assert_eq!(says.0[0].code, "missing-input");
        assert_eq!(
            says.0[0].file.as_deref(),
            Some("hosts/desktop/hardware.toml")
        );
    }

    #[test]
    fn names_that_no_computer_can_have() {
        for name in [
            "My Laptop",
            "Desktop",
            "a_b",
            "-a",
            "a-",
            "localhost",
            "ä",
            &"x".repeat(64),
        ] {
            let folder = Folder::new(&[
                ("doma.toml", TOP),
                (&format!("hosts/{name}/doma.toml"), "nonsense"),
            ]);
            assert_eq!(folder.codes(), ["bad-computer-name"], "{name}");
            assert!(check_computer_name(name).is_err(), "{name}");
        }
        for name in ["desktop", "t460s", "0", "a-b", &"x".repeat(63)] {
            assert!(check_computer_name(name).is_ok(), "{name}");
        }
        assert!(check_computer_name("").is_err());
        assert!(check_computer_name("../a").is_err());
    }

    #[test]
    fn hardware_has_a_schema_of_its_own() {
        let folder = Folder::new(&[
            ("doma.toml", TOP),
            (
                "hosts/a/hardware.toml",
                "imports = [\"x.toml\"]\nplatfrom = \"x86_64-linux\"\n[software]\napps = []\n\
                 [[display]]\nname = \"One\"\nx = 0\ny = 0\nwidth = 0\nheight = 1080\nrefresh = 60000\nrotation = 45\nscale = nan\n\
                 [[disk]]\ndevice = \"/dev/../etc\"\n[[display]]\nname = \"Two\"\nx = 0\n",
            ),
            ("hosts/a/doma.toml", "[[display]]\nname = \"x\"\n"),
        ]);
        let place = "hosts/a/hardware.toml";
        let expected = [
            "hosts/a/doma.toml:1: [[display]] belongs to one computer. Put it in hosts/a/hardware.toml.".to_owned(),
            format!("{place}:1: hardware.toml can't import other files"),
            format!("{place}:2: unknown key \"platfrom\" at the top. Did you mean \"platform\"?"),
            format!("{place}:3: [software] isn't about hardware. Put it in doma.toml."),
            format!("{place}:9: \"width\" in the display \"One\" has to be between 1 and 65535, not 0"),
            format!("{place}:12: \"rotation\" in the display \"One\" has to be a multiple of 90 between 0 and 270, not 45"),
            format!("{place}:13: \"scale\" in the display \"One\" has to be between 0.25 and 10, not NaN"),
            format!("{place}:15: \"device\" in the disk \"/dev/../etc\" has to be a path such as \"/dev/disk/by-id/…\", not \"/dev/../etc\""),
            format!("{place}:16: the display \"Two\" needs \"y\""),
            format!("{place}:16: the display \"Two\" needs \"width\""),
            format!("{place}:16: the display \"Two\" needs \"height\""),
            format!("{place}:16: the display \"Two\" needs \"refresh\""),
        ];
        assert_eq!(folder.problems(), expected.join("\n"));
    }

    #[test]
    fn whose_entry_an_included_file_has() {
        let folder = two(
            "[files]\n\"~/a\" = { include = true }\n\"~/b\" = { include = true }\n",
            "[files]\n\"~/b\" = { include = false }\n\"~/c\" = { include = true }\n",
            "",
        );
        let entries = |computer| -> Vec<(String, bool, Option<String>)> {
            let entries = folder.load().file_entries(computer);
            entries
                .unwrap_or_else(|p| panic!("{p}"))
                .into_iter()
                .map(|e| (e.path, e.rule.include, e.computer))
                .collect()
        };
        let desktop = Some("desktop".to_owned());
        assert_eq!(
            entries(Some("desktop")),
            [
                ("~/a".to_owned(), true, None),
                ("~/b".to_owned(), false, desktop.clone()),
                ("~/c".to_owned(), true, desktop),
            ]
        );
        assert_eq!(
            entries(None),
            [
                ("~/a".to_owned(), true, None),
                ("~/b".to_owned(), true, None)
            ]
        );
        assert!(folder.load().file_entries(Some("x")).is_err());
    }
}

mod sharing {
    use super::*;

    fn personal() -> Folder {
        Folder::new(&[
            (
                "doma.toml",
                "# Until the job at Contoso ends\nimports = [\"more.toml\"]\nschema = 1\nname = \"Amber's \\\"studio\\\"\"\nbuild = \"1.0\"\n\
                 [appearance]\nwallpaper = { file = \"family.jpg\" }\n\
                 [account]\nname = \"amber\"\n[git]\nprivate = \"git@example.org:amber/doma.git\"\n\
                 [system]\ntime-zone = \"Europe/Berlin\"\nkernel = \"latest\"\n\
                 [keep]\nfolders = [\"~/Documents\", \"~/secret-client\", \"~/.mozilla\", \"~/Projects/.config\", \"~/open\"]\n\
                 [files]\n\"~/diary.txt\" = { include = true }\n\"~/open\" = { include = true }\n\
                 [storage]\nversions-days = 30\n[[wifi]]\nname = \"Amber's home\"\npassword = \"home\"\n\
                 [network]\ncertificates = [\"company.pem\"]\nopen-ports = [22]\n[changes]\nautomatic = true\n",
            ),
            (
                "more.toml",
                "[software]\napps = [\"firefox\"]\n[services]\nprinting = false\ntailscale = true\n[[shortcut]]\nkeys = \"super+b\"\nrun = \"notify-send \\\"hi\\\"\"\n",
            ),
            (
                "hosts/thinkpad/doma.toml",
                "# hosts/thinkpad\n[software]\napps = [\"foot\"]\n[nix]\ncaches = [{ url = \"https://cache.example.org\", key = \"cache.example.org-1:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=\" }]\n[[startup]]\nopen = \"foot\"\n",
            ),
            (
                "hosts/desktop/doma.toml",
                "[software]\napps = [\"blender\"]\n",
            ),
            ("family.jpg", ""),
            ("company.pem", ""),
        ])
    }

    #[test]
    fn a_single_file_is_what_somebody_would_write() {
        let folder = personal();
        let profile = folder.load();
        let file = profile
            .to_single_file(Some("thinkpad"))
            .unwrap_or_else(|p| panic!("{p}"));
        assert_eq!(file, include_str!("data/single-file.toml"));
    }

    #[test]
    fn nothing_personal_is_in_it() {
        let folder = personal();
        let profile = folder.load();
        for computer in [None, Some("thinkpad"), Some("desktop")] {
            let file = profile
                .to_single_file(computer)
                .unwrap_or_else(|p| panic!("{p}"));
            for personal in [
                "Contoso",
                "amber\"",
                "example.org:amber",
                "Berlin",
                "secret-client",
                "Projects",
                "diary",
                "open\"",
                "versions",
                "wifi",
                "home",
                "company",
                "family",
                "automatic",
                "thinkpad",
                "desktop",
                "#",
                "imports",
            ] {
                assert!(!file.contains(personal), "{personal} is in\n{file}");
            }
        }
    }

    #[test]
    fn it_is_a_profile_with_the_same_setup() {
        let folder = personal();
        let profile = folder.load();
        for computer in [None, Some("thinkpad"), Some("desktop")] {
            let file = profile
                .to_single_file(computer)
                .unwrap_or_else(|p| panic!("{p}"));
            let copy = Folder::new(&[("doma.toml", &file)]).setup(None);
            let mut original = folder.setup(computer);
            original.appearance.wallpaper = None;
            original.network.certificates.clear();
            original.files.clear();
            original.wifi.clear();
            original.keep.folders = vec!["~/.mozilla".into(), "~/Documents".into()];
            original.account = None;
            original.git = Git::default();
            original.storage = Retention::default();
            original.changes = Changes::default();
            original.system = System {
                kernel: Kernel::Latest,
                ..System::default()
            };
            assert_eq!(copy, original);
        }
    }

    #[test]
    fn a_password_in_an_address_stays_behind() {
        let key = "cache.example.org-1:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=";
        let folder = Folder::new(&[(
            "doma.toml",
            &format!(
                "{TOP}[network]\nproxy = \"http://amber:hunter2@proxy.example.org\"\n[[nix.caches]]\nurl = \"https://amber:hunter2@a.example\"\nkey = \"{key}\"\n[[nix.caches]]\nurl = \"https://b.example/@x\"\nkey = \"{key}\"\n"
            ),
        )]);
        let file = folder
            .load()
            .to_single_file(None)
            .unwrap_or_else(|p| panic!("{p}"));
        assert!(!file.contains("hunter2"), "{file}");
        assert!(file.contains("https://b.example/@x"), "{file}");
    }

    /// What a profile with this at the top looks like in a single file.
    fn single_file(toml: &str) -> String {
        Folder::new(&[("doma.toml", toml)])
            .load()
            .to_single_file(None)
            .unwrap_or_else(|p| panic!("{p}"))
    }

    #[test]
    fn a_token_in_the_address_of_the_build_stays_behind() {
        for (build, shared) in [
            (
                "https://amber:ghp_token@github.com/amber/doma#main",
                "https://github.com/amber/doma#main",
            ),
            // The token alone is a usual way to write it, too.
            (
                "https://ghp_token@github.com/amber/doma",
                "https://github.com/amber/doma",
            ),
            (
                "https://amber:ghp/token@github.com/amber/doma",
                "https://github.com/amber/doma",
            ),
            (
                "ssh://git:ghp_token@example.org/amber/doma",
                "ssh://git@example.org/amber/doma",
            ),
            // Nothing in these opens a door.
            (
                "ssh://git@example.org/amber/doma#main",
                "ssh://git@example.org/amber/doma#main",
            ),
            (
                "https://example.org:8443/@amber/doma#a@b",
                "https://example.org:8443/@amber/doma#a@b",
            ),
            (
                "https://[2001:db8::1]/@amber/doma",
                "https://[2001:db8::1]/@amber/doma",
            ),
            ("1.0", "1.0"),
        ] {
            let file = single_file(&format!("schema = 1\nbuild = \"{build}\"\n"));
            assert!(!file.contains("token"), "{file}");
            assert!(
                file.contains(&format!("build = \"{shared}\"\n")),
                "{shared} isn't in\n{file}"
            );
        }
    }

    #[test]
    fn a_password_with_a_slash_stays_behind_too() {
        let key = "cache.example.org-1:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=";
        for password in ["pa/ss", "pa?ss", "pa#ss", "12/ss"] {
            let file = single_file(&format!(
                "{TOP}[network]\nproxy = \"http://amber:{password}@proxy.example:8080\"\n"
            ));
            assert!(!file.contains("proxy"), "{file}");
        }
        let file = single_file(&format!(
            "{TOP}[[nix.caches]]\nurl = \"https://amber:pa/ss@a.example\"\nkey = \"{key}\"\n"
        ));
        assert!(!file.contains("amber"), "{file}");
    }

    /// Whoever hands over a setup in another form starts from the same data.
    #[test]
    fn passwords_can_be_left_out_of_any_setup() {
        let key = "cache.example.org-1:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=";
        let folder = Folder::new(&[(
            "doma.toml",
            &format!(
                "schema = 1\nbuild = \"https://amber:hunter2@example.org/doma\"\n[network]\nproxy = \"http://amber:hunter2@proxy.example\"\n\
                 [[nix.caches]]\nurl = \"https://amber:hunter2@a.example\"\nkey = \"{key}\"\n[[nix.caches]]\nurl = \"https://b.example\"\nkey = \"{key}\"\n"
            ),
        )]);
        let merged = folder.load().merged(None, Schema::current());
        let mut merged = merged.unwrap_or_else(|p| panic!("{p}"));
        leave_out_passwords(&mut merged);
        assert!(!merged.to_string().contains("hunter2"), "{merged}");
        assert_eq!(merged["build"], "https://example.org/doma");
        assert_eq!(merged["nix"]["caches"][0]["url"], "https://b.example");
        let setup: Setup = serde_json::from_value(merged).expect("still a setup");
        assert_eq!(setup.network.proxy, None);
    }

    #[test]
    fn odd_texts_survive() {
        let toml = "schema = 1\nname = 'a \"b\" \\ c'\n[[shortcut]]\nkeys = \"F5\"\nrun = \"\"\"\necho 'a' \"b\" \\\\\n\techo c\"\"\"\n";
        let folder = Folder::new(&[("doma.toml", toml)]);
        let file = folder
            .load()
            .to_single_file(None)
            .unwrap_or_else(|p| panic!("{p}"));
        let copy = Folder::new(&[("doma.toml", &file)]).setup(None);
        assert_eq!(copy, folder.setup(None));
    }
}

mod another_build {
    use super::*;

    /// The schema of a fork with a setting, a service and a kind of value that nobody else has.
    fn fork() -> Schema {
        let mut json = schema_json();
        json["schema"] = 3.into();
        let settings = json["settings"].as_array_mut().expect("a list");
        for (key, value) in [
            (
                "appearance.sparkle",
                serde_json::json!({ "is": "integer", "min": 0, "max": 9 }),
            ),
            (
                "services.kitchen-timer",
                serde_json::json!({ "is": "switch" }),
            ),
            (
                "appearance.gradient",
                serde_json::json!({ "is": "gradient" }),
            ),
        ] {
            settings.push(serde_json::json!({
                "key": key,
                "scope": "system",
                "storage": "profile",
                "activation": "live",
                "value": value,
            }));
        }
        Schema::from_json(&json).unwrap_or_else(|p| panic!("{p}"))
    }

    #[test]
    fn its_schema_checks_its_profile() {
        let folder = Folder::new(&[(
            "doma.toml",
            "schema = 3\n[appearance]\nsparkle = 7\ngradient = [{ at = 0.5 }]\n[services]\nkitchen-timer = true\n",
        )]);
        assert_eq!(folder.codes(), ["newer-schema"]);
        let profile =
            Profile::load_with(folder.path(), None, &fork()).unwrap_or_else(|p| panic!("{p}"));
        let merged = profile
            .merged(None, &fork())
            .unwrap_or_else(|p| panic!("{p}"));
        assert_eq!(merged["appearance"]["sparkle"], 7);
        assert_eq!(merged["appearance"]["gradient"][0]["at"], 0.5);
        assert_eq!(merged["services"]["kitchen-timer"], true);
        assert_eq!(merged["night-light"]["warmth"], 3400, "defaults are there");

        folder.write("doma.toml", "schema = 3\n[appearance]\nsparkel = 7\n");
        let says = Profile::load_with(folder.path(), None, &fork()).expect_err("a typo");
        assert_eq!(
            says.to_string(),
            "doma.toml:3: unknown key \"sparkel\" in [appearance]. Did you mean \"sparkle\"?"
        );
        folder.write("doma.toml", "schema = 1\n");
        let says = Profile::load_with(folder.path(), None, &fork()).expect_err("an older one");
        assert_eq!(says.0[0].code, "older-schema");
    }

    #[test]
    fn a_hostile_schema_does_no_harm() {
        let integer = |min: i64, max: i64, step: i64| serde_json::json!({ "is": "integer", "min": min, "max": max, "step": step });
        let text = serde_json::json!({ "is": "text" });
        for value in [
            integer(i64::MIN, i64::MAX, 7),
            integer(5, 1, 0),
            integer(0, 9, -3),
            serde_json::json!({ "is": "number", "min": 1.0, "max": -1.0 }),
            serde_json::json!({ "is": "choice", "of": [] }),
            serde_json::json!({ "is": "table", "fields": [], "exactly_one_of": ["x"] }),
            serde_json::json!({ "is": "list", "of": { "is": "list", "of": text }, "identity": "x" }),
            serde_json::json!({ "is": "map", "keys": "keys", "of": { "is": "map", "keys": "line", "of": text } }),
        ] {
            let json = serde_json::json!({
                "schema": 1,
                "settings": [
                    { "key": "a", "scope": "system", "storage": "profile", "activation": "live", "value": value, "required": true },
                    { "key": "a.b", "scope": "system", "storage": "profile", "activation": "live", "value": value, "required": true },
                    { "key": "", "scope": "system", "storage": "profile", "activation": "live", "value": value, "required": true },
                ],
                "hardware": [],
            });
            let schema = Schema::from_json(&json).unwrap_or_else(|p| panic!("{p}"));
            for toml in [
                "",
                "a = 1\n",
                "a = -9223372036854775808\n",
                "a = 1.5\n",
                "a = \"x\"\n",
                "a = []\n",
                "a = [[\"x\"], [1]]\n",
                "a = {}\n",
                "[a.F5]\nx = \"y\"\n",
                "[[a]]\nb = 1\n",
            ] {
                let folder = Folder::new(&[("doma.toml", toml)]);
                // Fine or not, it ends.
                if let Ok(profile) = Profile::load_with(folder.path(), None, &schema) {
                    let _ = profile.merged(None, &schema);
                }
            }
        }
    }
}

mod notices {
    use super::*;

    fn notices(folder: &Folder, computer: Option<&str>) -> Vec<String> {
        let notices = folder.load().notices(computer);
        notices.into_iter().map(|p| p.to_string()).collect()
    }

    #[test]
    fn worth_knowing_and_never_in_the_way() {
        let folder = Folder::new(&[
            (
                "doma.toml",
                &format!(
                    "{TOP}[[shortcut]]\nkeys = \"Super+B\"\nopen = \"blender\"\n[[shortcut]]\nkeys = \"b\"\nopen = \"explorer\"\n"
                ),
            ),
            ("shortcuts.toml", "nonsense"),
            ("secrets/keys.toml", ""),
            ("origin.toml", ""),
        ]);
        let unused = "shortcuts.toml isn't imported by any file.";
        let bare = "\"B\" works without Ctrl, Alt or Super, so you can't type it any more.";
        let not_here = "Super + B opens blender, which isn't on this computer.";
        assert_eq!(notices(&folder, None), [unused, bare, not_here]);

        // With several computers, Blender may be on the desktop only.
        folder
            .write(
                "hosts/desktop/doma.toml",
                "[software]\napps = [\"blender\"]\n",
            )
            .write("hosts/thinkpad/doma.toml", "");
        assert_eq!(notices(&folder, None), [unused, bare]);
        assert_eq!(notices(&folder, Some("desktop")), [unused, bare]);
        assert_eq!(notices(&folder, Some("thinkpad")), [unused, bare, not_here]);
    }

    /// Whoever follows the notice deletes the file.
    #[test]
    fn a_link_that_is_imported_is_in_use() {
        let folder = Folder::new(&[
            ("doma.toml", &format!("imports = [\"s.toml\"]\n{TOP}")),
            ("parts/real.toml", "[services]\nprinting = true\n"),
            ("parts/other.toml", ""),
        ]);
        folder.link("s.toml", "parts/real.toml");
        assert!(folder.setup(None).services["printing"]);
        assert_eq!(
            notices(&folder, None),
            ["parts/other.toml isn't imported by any file."]
        );
    }

    #[test]
    fn a_time_zone_that_nobody_knows() {
        let folder = Folder::new(&[(
            "doma.toml",
            &format!("{TOP}[system]\ntime-zone = \"Europe/Berln\"\n"),
        )]);
        assert_eq!(
            notices(&folder, None),
            ["Doma doesn't know the time zone \"Europe/Berln\". Did you mean \"Europe/Berlin\"?"]
        );
        // It may be newer than this Doma, so it counts.
        assert_eq!(folder.setup(None).system.time_zone, "Europe/Berln");
        folder.write(
            "doma.toml",
            format!("{TOP}[system]\ntime-zone = \"Asia/Tokyo\"\n"),
        );
        assert_eq!(notices(&folder, None), [""; 0]);
    }

    #[test]
    fn a_password_that_did_not_come_along() {
        let folder = Folder::new(&[
            (
                "doma.toml",
                &format!(
                    "{TOP}[[wifi]]\nname = \"Studio\"\npassword = \"wifi-studio\"\n[[wifi]]\nname = \"Café\"\n"
                ),
            ),
            ("hosts/desktop/doma.toml", ""),
            ("hosts/thinkpad/secrets/wifi-studio.age", ""),
            ("hosts/thinkpad/doma.toml", ""),
        ]);
        let missing = "The password for the network \"Studio\" isn't in this profile. There is no secrets/wifi-studio.age.";
        assert_eq!(notices(&folder, Some("desktop")), [missing]);
        assert_eq!(notices(&folder, Some("thinkpad")), [""; 0]);
        // Each computer may have it for itself.
        assert_eq!(notices(&folder, None), [""; 0]);
        folder.write("secrets/wifi-studio.age", "");
        assert_eq!(notices(&folder, Some("desktop")), [""; 0]);
    }
}

mod anything_at_all {
    use super::*;

    /// A small generator, so that a failure is the same every time.
    struct Dice(u64);

    impl Dice {
        fn roll(&mut self, sides: usize) -> usize {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 % sides as u64) as usize
        }
    }

    /// Damages a good profile in thousands of ways. Doma may say what it likes, but it has to say it, and a profile
    /// that it accepts has a setup.
    #[test]
    fn never_panics() {
        let good = include_str!("data/everything/doma.toml");
        let pieces = [
            "[",
            "]",
            "[[",
            "]]",
            "{",
            "}",
            "=",
            "\"",
            "'",
            "\n",
            ",",
            ".",
            "#",
            "\\",
            "\0",
            "\u{202e}",
            "ß",
            "true",
            "nan",
            "-1",
            "99999999999999999999",
            "20:00",
            "[files]",
            "[[shortcut]]",
            "imports = [\"doma.toml\"]",
            "schema = 1",
            "~/",
            "..",
            "+",
        ];
        let folder = Folder::new(&[
            ("doma.toml", good),
            ("assets/harbor.jpg", ""),
            ("certificates/company.pem", ""),
        ]);
        let mut dice = Dice(0x5eed);
        let mut accepted = 0;
        for _ in 0..3000 {
            let mut text = good.to_owned();
            for _ in 0..=dice.roll(3) {
                let mut from = dice.roll(text.len() + 1);
                while !text.is_char_boundary(from) {
                    from -= 1;
                }
                let mut to = (from + dice.roll(12)).min(text.len());
                while !text.is_char_boundary(to) {
                    to += 1;
                }
                text.replace_range(from..to, pieces[dice.roll(pieces.len())]);
            }
            folder.write("doma.toml", &text);
            match Profile::load(folder.path(), None) {
                Ok(profile) => {
                    accepted += 1;
                    let setup = profile.setup(None);
                    assert!(setup.is_ok(), "{setup:?} for\n{text}");
                    let file = profile
                        .to_single_file(None)
                        .unwrap_or_else(|p| panic!("{p}"));
                    let copy = Folder::new(&[("doma.toml", &file)]);
                    assert_eq!(copy.problems(), "", "for\n{file}");
                    profile.assets(None);
                    profile.notices(None);
                }
                Err(problems) => {
                    assert!(!problems.0.is_empty());
                    for p in &problems.0 {
                        assert_ne!(p.code, "internal", "{p} for\n{text}");
                        assert!(!p.to_string().contains(char::is_control), "{p:?}");
                    }
                }
            }
        }
        assert!(
            accepted > 40,
            "only {accepted} were fine, so little was tested"
        );
    }

    #[test]
    fn deep_nesting_ends() {
        let folder = Folder::new(&[("doma.toml", TOP)]);
        for text in [
            format!("a = {}", "[".repeat(100_000)),
            format!("a = {}{}", "[".repeat(5000), "]".repeat(5000)),
            format!("a = {}", "{a=".repeat(50_000)),
            format!("{} = 1", vec!["a"; 50_000].join(".")),
            format!("[{}]", vec!["a"; 50_000].join(".")),
        ] {
            folder.write("doma.toml", format!("{TOP}{text}\n"));
            assert_ne!(folder.problems(), "");
        }
    }
}
