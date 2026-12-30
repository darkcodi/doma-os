use super::temporary;
use crate::{Service, own, preferences, printers::Managed};
use doma_printing::{
    Cups,
    fake::{FakeCups, World},
};
use doma_profile::{Change, Computers};
use serde_json::{Value, json};
use std::sync::Arc;

fn set(service: &Service, key: &str, value: Value) {
    let change = Change::Set {
        key: key.into(),
        value,
        computers: Computers::All,
    };
    own::change(service, &[change], &own::Agreed::ToAll).unwrap();
}

fn studio(world: World) -> (tempfile::TempDir, Arc<Service>, FakeCups, Cups) {
    let dir = tempfile::tempdir().unwrap();
    let service = temporary(dir.path());
    own::create(&service, "Studio", "office").unwrap();
    set(&service, "services.printing", true.into());
    let cups = Cups::at(dir.path().join("cups.sock"));
    let server = FakeCups::serve(cups.socket(), world).unwrap();
    service.printers.cups.set(cups.clone()).unwrap();
    (dir, service, server, cups)
}

#[tokio::test]
async fn printer_profile_migration_is_once_and_omits_passwords_and_jobs() {
    let mut world = World::studio();
    world.printers[2].address = "ipp://alice:secret@printer/ipp/print".into();
    let (_dir, service, _server, _cups) = studio(world);
    service
        .apart(|service| preferences::start(service, &service.places.state))
        .await
        .unwrap();
    let json = service.setup().unwrap().preferences("printers");
    let id = "HP_LaserJet_Pro_M404";
    assert_eq!(json["default"], id);
    assert_eq!(json["queues"][id]["place"], "Study");
    assert!(json["queues"].get("Canon_TS5300").is_none());
    assert!(!json.to_string().contains("secret"));
    assert!(!json.to_string().contains(".pdf"));
    let change = Change::Unset {
        key: "preferences.printers".into(),
        computers: Computers::All,
    };
    own::change(&service, &[change], &own::Agreed::ToAll).unwrap();
    service
        .apart(|service| preferences::legacy::import(service, &service.places.state))
        .await
        .unwrap();
    assert_eq!(service.setup().unwrap().preferences("printers"), json!({}));
}

#[tokio::test]
async fn printer_profile_existing_default_wins_and_a_changed_host_is_never_configured() {
    let (_dir, service, server, cups) = studio(World::quiet());
    let wanted = json!({"default":"New","queues":{
        "New":{"name":"My printer","address":"ipps://new.local/ipp/print"}
    }});
    set(&service, "preferences.printers", wanted.clone());
    service
        .apart(|service| preferences::start(service, &service.places.state))
        .await
        .unwrap();
    assert_eq!(service.setup().unwrap().preferences("printers"), wanted);
    assert!(server.world().asked.is_empty());
    let folder = service.places.active();
    std::fs::write(folder.join("installation"), "a different installation").unwrap();
    Managed::default().restore(&service, &cups).await.unwrap();
    assert!(server.world().asked.is_empty());
}

#[tokio::test]
async fn printer_profile_restores_descriptions_and_protects_unrelated_or_busy_queues() {
    let (_dir, service, server, cups) = studio(World::quiet());
    let mut managed = Managed::default();
    let queue = |id: &str| json!({"address":format!("ipp://{id}.local/ipp/print"),"name":id});
    let mut settings = json!({"default":"New","queues":{
        "New":queue("New"),"Old":queue("Old"),"Busy":queue("Busy"),
        "Canon_TS5300":queue("WrongAddress")
    }});
    set(&service, "preferences.printers", settings.clone());
    managed.restore(&service, &cups).await.unwrap();
    assert_eq!(server.world().default, "New");
    assert_eq!(
        cups.look()
            .await
            .unwrap()
            .printer("Canon_TS5300")
            .unwrap()
            .name,
        "Canon TS5300"
    );
    settings["queues"]["New"]["place"] = "Attic".into();
    settings["queues"].as_object_mut().unwrap().remove("Old");
    settings["queues"].as_object_mut().unwrap().remove("Busy");
    let mut busy = World::studio().jobs.remove(0);
    busy.printer = "Busy".into();
    server.world().jobs.push(busy);
    set(&service, "preferences.printers", settings);
    managed.restore(&service, &cups).await.unwrap();
    let look = cups.look().await.unwrap();
    assert_eq!(look.printer("New").unwrap().place, "Attic");
    assert!(look.printer("Old").is_none());
    assert!(look.printer("Busy").is_some() && look.of("Busy").next().is_some());
    assert!(look.printer("HP_LaserJet_Pro_M404").is_some());
    set(&service, "services.printing", false.into());
    set(
        &service,
        "preferences.printers",
        json!({"queues":{"Off":queue("Off")}}),
    );
    let before = server.world().asked.len();
    managed.restore(&service, &cups).await.unwrap();
    assert_eq!(server.world().asked.len(), before);
}
