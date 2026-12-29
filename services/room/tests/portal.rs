//! **File › Open** of an app in a room, with the real xdg-desktop-portal. The window with the files is a stand-in here: what Doma's own
//! does is in the tests of `services/portal`.

mod common;

use common::{Computer, WITHIN};
use doma_permissions::{App, FileRule, Kind, Level, May};
use std::collections::HashMap;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use zbus::{ObjectPath, OwnedVariant};

/// The owner, who always chooses the same file.
struct Dialog {
    file: PathBuf,
    asked: Arc<Mutex<Vec<String>>>,
}

#[zbus::interface(name = "org.freedesktop.impl.portal.FileChooser")]
impl Dialog {
    async fn open_file(
        &self,
        _handle: ObjectPath<'_>,
        app: &str,
        _parent: &str,
        title: &str,
        _options: HashMap<String, OwnedVariant>,
    ) -> (u32, HashMap<String, zbus::Variant<'static>>) {
        self.asked.lock().unwrap().push(format!("{app}: {title}"));
        let uris = vec![format!("file://{}", self.file.display())];
        (0, HashMap::from([("uris".to_owned(), uris.into())]))
    }
}

/// The one of this computer. The bus knows where it is.
fn portal() -> Option<PathBuf> {
    let service =
        "/run/current-system/sw/share/dbus-1/services/org.freedesktop.portal.Desktop.service";
    let text = std::fs::read_to_string(service).ok()?;
    let exec = text.lines().find_map(|line| line.strip_prefix("Exec="))?;
    Some(exec.into()).filter(|path: &PathBuf| path.is_file())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_from_a_dialog_can_be_read_and_the_one_beside_it_not() {
    let (Some(computer), Some(portal)) = (Computer::new().await, portal()) else {
        eprintln!("skipped: there is no xdg-desktop-portal here");
        return;
    };
    let pictures = computer.home().join("Pictures");
    std::fs::create_dir_all(&pictures).unwrap();
    let file = pictures.join("letter.txt");
    std::fs::write(&file, "dear Ana").unwrap();
    // Doma's portal tells the service what was chosen, before the app hears of it.
    computer.said.lock().unwrap().app = App {
        levels: [(Kind::Folders, Level::No)].into(),
        files: vec![FileRule {
            path: "~/Pictures/letter.txt".into(),
            may: May::Read,
            is_folder: false,
            last_used: None,
            until_closed: false,
        }],
        ..App::default()
    };

    let asked = Arc::new(Mutex::new(Vec::new()));
    let _dialog = zbus::connection::Builder::address(computer.bus.address.as_str())
        .serve_at(
            "/org/freedesktop/portal/desktop",
            Dialog {
                file: file.clone(),
                asked: asked.clone(),
            },
        )
        .name("org.freedesktop.impl.portal.desktop.test")
        .build()
        .await
        .unwrap();
    let portals = computer.runtime().join("portals");
    std::fs::create_dir_all(&portals).unwrap();
    let about = "[portal]\nDBusName=org.freedesktop.impl.portal.desktop.test\n\
                 Interfaces=org.freedesktop.impl.portal.FileChooser;\nUseIn=doma\n";
    std::fs::write(portals.join("test.portal"), about).unwrap();
    std::fs::write(
        portals.join("doma-portals.conf"),
        "[preferred]\ndefault=test\n",
    )
    .unwrap();
    let watching = zbus::connection::Builder::address(computer.bus.address.as_str())
        .build()
        .await
        .unwrap();
    let names = zbus::fdo::DBusProxy::new(&watching).await.unwrap();
    let _portal = tokio::process::Command::new(portal)
        .env_clear()
        .env("HOME", computer.home())
        .env("XDG_RUNTIME_DIR", computer.runtime())
        .env("DBUS_SESSION_BUS_ADDRESS", &computer.bus.address)
        .env("XDG_CURRENT_DESKTOP", "Doma")
        .env("XDG_DESKTOP_PORTAL_DIR", &portals)
        .stdin(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let there = async {
        let mut changes = names.receive_name_owner_changed().await.unwrap();
        let name = zbus::names::BusName::try_from("org.freedesktop.portal.Desktop").unwrap();
        while !names.name_has_owner(name.clone()).await.unwrap() {
            futures_util::StreamExt::next(&mut changes).await;
        }
    };
    tokio::time::timeout(WITHIN, there)
        .await
        .expect("the portal starts");

    let (said, code) = computer.probe("probe", &[], &["choose"]).end().await;
    assert_eq!(code, 0, "{said:?}");
    assert_eq!(
        said.get("answer").map(String::as_str),
        Some("0"),
        "{said:?}"
    );
    // The same path as outside, and not one of the portal's own.
    assert_eq!(said["chosen"], file.to_str().unwrap());
    assert_eq!(said["text"], "dear Ana");
    assert_eq!(asked.lock().unwrap().len(), 1);

    let other = pictures.join("other.txt");
    std::fs::write(&other, "not chosen").unwrap();
    let (said, _) = computer
        .probe("probe", &[], &["read", other.to_str().unwrap()])
        .end()
        .await;
    assert!(!said["read"].contains("chosen"), "{said:?}");

    // The portal isn't in the room. A name that it looks up goes out without a question, and can carry something.
    let (said, _) = computer
        .probe("probe", &[], &["reach", "carried-out.invalid"])
        .end()
        .await;
    assert!(said["reach"].contains("AccessDenied"), "{said:?}");
    assert_eq!(said["available"], "answered", "{said:?}");
}
