use super::*;

#[test]
fn a_name_in_the_store_has_the_version() {
    let version = |name: &str| version(&Path::new(STORE).join(name)).unwrap_or_default();
    let hash = "sdgxhc02473f2mjsjriq30mvb20g7md4";
    assert_eq!(version(&format!("{hash}-firefox-162.0.2")), "162.0.2");
    assert_eq!(version(&format!("{hash}-gtk+3-3.24.52")), "3.24.52");
    assert_eq!(version(&format!("{hash}-1password-8.12.46")), "8.12.46");
    assert_eq!(version(&format!("{hash}-doma-apps")), "");
}

#[test]
fn an_app_from_flathub_says_its_version_itself() {
    let folder = tempfile::tempdir().unwrap();
    let about = folder.path().join("files/share/metainfo");
    fs::create_dir_all(&about).unwrap();
    let version = |text: &str| {
        fs::write(about.join("org.x.Y.metainfo.xml"), text).unwrap();
        flathub_version(folder.path(), "org.x.Y")
    };
    let text = "<component><releases>\n<release date='2026-12-01' version=\"3.2\"/><release version=\"3.1\"/>";
    assert_eq!(version(text).as_deref(), Some("3.2"));
    for bad in [
        "",
        "<release ",
        "<release >",
        "<release version=>",
        "<release version=\"3",
    ] {
        assert_eq!(version(bad), None, "{bad}");
    }
    assert_eq!(flathub_version(folder.path(), "org.x.Z"), None);
}

#[test]
fn a_download_has_the_numbers_of_its_own_files() {
    let folder = tempfile::tempdir().unwrap();
    let place = folder.path();
    fs::create_dir_all(place.join("files/opt")).unwrap();
    fs::write(place.join("files/opt/a"), vec![0; 3000]).unwrap();
    fs::write(place.join("files/b"), vec![0; 500]).unwrap();
    std::os::unix::fs::symlink("..", place.join("files/opt/up")).unwrap();
    fs::write(
        place.join("download.json"),
        r#"{"version": "1.4", "added": 1797690000}"#,
    )
    .unwrap();
    let program = Program {
        path: Err(Unknown::Missing),
        is_apps: true,
        came: Came::Download(place.into()),
        about: String::new(),
        version: String::new(),
    };
    let numbers = Here::new(Places::default()).count(&program);
    assert_eq!(numbers.size, Some(3500));
    assert_eq!(numbers.since, Some(1_797_690_000));
    assert_eq!(about_download(place).0.as_deref(), Some("1.4"));
}

#[test]
fn nothing_in_a_path_hides() {
    let shown = |path: &str| shown(Path::new(path));
    assert_eq!(shown("/home/ana/ä b/x"), "/home/ana/ä b/x");
    let odd = "/home/ana/fire\u{200b}fox\n\u{202e}x";
    assert_eq!(shown(odd), "/home/ana/fire\u{fffd}fox\u{fffd}\u{fffd}x");
    let long = format!("/{}", "a/".repeat(2000));
    assert_eq!(shown(&long), long);
}
