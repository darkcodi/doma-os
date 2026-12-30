use doma_printing::fake::{FakeCups, World};
use doma_printing::{Cups, Printer, Trouble};
use doma_profile::PrinterQueue;

#[tokio::test]
async fn saved_printer_keeps_its_id_and_only_uses_installed_catalog_drivers() {
    let folder = tempfile::tempdir().unwrap();
    let cups = Cups::at(folder.path().join("cups.sock"));
    let server = FakeCups::serve(cups.socket(), World::quiet()).unwrap();
    let queue = PrinterQueue {
        address: "dnssd://Xerox%20B230%20(USB)._ipp._tcp.local/?uuid=2".into(),
        name: "New name".into(),
        place: "Study".into(),
        model: None,
    };
    cups.restore_queue("original", &queue, &[]).await.unwrap();
    let look = cups.look().await.unwrap();
    assert_eq!(
        look.printer("original").unwrap().configuration(),
        Some(queue.clone())
    );
    assert_eq!(
        cups.restore_queue("ORIGINAL", &queue, &[]).await,
        Err(Trouble::Refused)
    );
    let mut old = PrinterQueue {
        address: "usb://Samsung/ML-1640%20Series?serial=3".into(),
        model: Some("../../driver.ppd".into()),
        ..queue
    };
    let drivers = ["splix".into()];
    server.world().drivers = drivers.to_vec();
    assert_eq!(
        cups.restore_queue("office", &old, &drivers).await,
        Err(Trouble::NeedsDriver)
    );
    old.model = Some("Samsung ML-1640".into());
    assert_eq!(
        cups.restore_queue("office", &old, &[]).await,
        Err(Trouble::NeedsDriver)
    );
    cups.restore_queue("office", &old, &drivers).await.unwrap();
    let look = cups.look().await.unwrap();
    assert_eq!(look.printer("office").unwrap().configuration(), Some(old));
}

#[test]
fn saved_printer_omits_temporary_queues_and_secrets() {
    let mut printer = Printer {
        name: "Printer".into(),
        id: "safe".into(),
        address: "ipp://user:secret@printer/ipp/print".into(),
        ..Printer::default()
    };
    assert!(printer.configuration().is_none());
    printer.address = "ipps://office.local/ipp/print".into();
    printer.temporary = true;
    assert!(printer.configuration().is_none());
}
