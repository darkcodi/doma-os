//! The files around the rules, without a window and without a bus.

use super::*;
use std::fs;

const WEB: &str = doma_bus::handler::WEB;

struct Home {
    folder: tempfile::TempDir,
    wishes: Wishes,
}

impl Home {
    fn new() -> Home {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path().canonicalize().unwrap();
        for name in [".config", "own", "bin", "state"] {
            fs::create_dir_all(root.join(name)).unwrap();
        }
        let places = Places {
            data: vec![root.join("own"), root.join("sets/now/share")],
            programs: vec!["/bin".into(), "/run/current-system/sw/bin".into()],
            home: root.clone(),
            settings: vec![root.join(".config")],
            build: None,
            system: root.join("system"),
        };
        let home = Home {
            folder,
            wishes: Wishes {
                places,
                open_with: BTreeMap::new(),
                apps: Vec::new(),
                asks: true,
                environment: Environment::new(),
            },
        };
        home.install("firefox", WEB);
        home
    }

    fn at(&self, name: &str) -> PathBuf {
        self.folder.path().canonicalize().unwrap().join(name)
    }

    fn install(&self, app: &str, kind: &str) {
        let folder = self.at("own/applications");
        fs::create_dir_all(&folder).unwrap();
        let text =
            format!("[Desktop Entry]\nType=Application\nName={app}\nExec=sh\nMimeType={kind};\n");
        fs::write(folder.join(format!("{app}.desktop")), text).unwrap();
    }

    fn state(&self) -> PathBuf {
        self.at("state/openers.json")
    }

    /// As after a start: with the state from the disk.
    fn round(&self) -> Round {
        round(&self.wishes, read_state(&self.state()), &self.state(), None)
    }

    fn list(&self) -> String {
        fs::read_to_string(self.at(".config").join(LISTS[0])).unwrap_or_default()
    }
}

#[test]
fn a_stop_between_the_answer_and_the_write_changes_nothing() {
    let mut home = Home::new();
    assert_eq!(home.round().questions, []);
    home.install("chatgpt", WEB);
    let first = home.round();
    assert_eq!(first.questions.len(), 1);
    // It stops before the profile has it: the same again.
    let again = home.round();
    assert_eq!(again.questions, first.questions);
    assert!(
        home.list().contains("https=firefox.desktop\n"),
        "{}",
        home.list()
    );
    // Or right after that, before the state is written.
    home.wishes.open_with.insert(WEB.into(), "chatgpt".into());
    assert_eq!(home.round().questions, []);
    assert!(
        home.list().contains("https=chatgpt.desktop\n"),
        "{}",
        home.list()
    );
    // A damaged file asks nothing, and nothing changes.
    home.wishes.open_with.clear();
    fs::write(home.state(), "{\"opens\": 7").unwrap();
    assert_eq!(home.round().questions, []);
    assert!(
        home.list().contains("https=chatgpt.desktop\n"),
        "{}",
        home.list()
    );
    // Doma's list comes back, and nobody has to remember for whom.
    fs::write(
        home.at(".config").join(LISTS[0]),
        "[Default Applications]\n",
    )
    .unwrap();
    home.round();
    assert!(
        home.list().contains("https=chatgpt.desktop\n"),
        "{}",
        home.list()
    );
}

#[test]
fn turned_off_everything_is_as_it_was_before() {
    let mut home = Home::new();
    home.round();
    home.wishes.asks = false;
    home.wishes
        .open_with
        .insert("image/png".into(), "gone".into());
    home.install("chatgpt", WEB);
    assert_eq!(home.round().questions, []);
    assert!(!home.state().exists());
    assert!(
        home.list()
            .ends_with("\n[Default Applications]\nimage/png=gone.desktop\n")
    );
    fs::write(
        home.at(".config/mimeapps.list"),
        format!("[Default Applications]\n{WEB}=chatgpt.desktop\n"),
    )
    .unwrap();
    home.wishes.asks = true;
    assert_eq!(home.round().questions, []);
    assert!(
        home.list().contains("https=chatgpt.desktop\n"),
        "{}",
        home.list()
    );
}

#[test]
fn only_a_clear_yes_is_one() {
    let kinds = ["a/a", "b/b"].map(|kind| (kind.to_owned(), None));
    let question = Question {
        app: "x".into(),
        name: "X".into(),
        icon: String::new(),
        kinds: kinds.into(),
        more: 0,
    };
    for (said, kinds, quiet) in [
        ("", &[][..], false),
        ("nonsense", &[], false),
        (r#"{"answer":"keep","quiet":true}"#, &[], true),
        (r#"{"answer":"keep","kinds":[0]}"#, &[], false),
        (
            r#"{"answer":"use","kinds":[1,1,7,-1,"0"]}"#,
            &["b/b"],
            false,
        ),
        (
            r#"{"answer":"use","kinds":[0,1],"quiet":true}"#,
            &["a/a", "b/b"],
            true,
        ),
    ] {
        let answer = Answer::read(said.as_bytes());
        assert_eq!(
            (&*answer.kinds(&question), answer.quiet),
            (
                &*kinds
                    .iter()
                    .map(|kind| kind.to_string())
                    .collect::<Vec<_>>(),
                quiet
            ),
            "{said}"
        );
    }
}

#[tokio::test]
async fn it_hears_of_apps_and_lists_and_of_nothing_else() {
    let home = Home::new();
    let soon = Duration::from_secs(20);
    let config = home.at(".config");
    let heard = |what: &'static str, change: Box<dyn Fn() + '_>| {
        let watch = Watch::new(&home.wishes.places).unwrap();
        change();
        async move {
            let news = tokio::time::timeout(soon, watch.news()).await;
            assert!(news.is_ok(), "{what}");
        }
    };
    heard("an app", Box::new(|| home.install("zen", WEB))).await;
    heard(
        "a list",
        Box::new(|| fs::write(config.join("mimeapps.list"), "").unwrap()),
    )
    .await;
    // As with each set of apps: first there is none, and then a link leads to another one.
    let set = |name: &str| fs::create_dir_all(home.at(name).join("share/applications")).unwrap();
    heard("the folder of sets", Box::new(|| set("sets/one"))).await;
    let link = |to: &str| {
        std::os::unix::fs::symlink(to, home.at("sets/next")).unwrap();
        fs::rename(home.at("sets/next"), home.at("sets/now")).unwrap();
    };
    heard("the first set", Box::new(|| link("one"))).await;
    set("sets/two");
    heard("the next set", Box::new(|| link("two"))).await;
    heard(
        "a folder of apps",
        Box::new(|| fs::create_dir(home.at("own/applications/wine")).unwrap()),
    )
    .await;
    let inside = home.at("own/applications/wine/x.desktop");
    heard(
        "an app in there",
        Box::new(|| fs::write(&inside, "").unwrap()),
    )
    .await;
    heard(
        "no folder any more",
        Box::new(|| fs::remove_dir_all(home.at("own/applications")).unwrap()),
    )
    .await;

    fs::create_dir(home.at("own/applications")).unwrap();
    let watch = Watch::new(&home.wishes.places).unwrap();
    fs::write(config.join("other.conf"), "").unwrap();
    fs::write(home.at("own/applications/mimeinfo.cache"), "").unwrap();
    fs::write(home.at("sets/other"), "").unwrap();
    // The kernel says it at once, so nothing has to be waited for.
    assert!(!watch.drain());
}
