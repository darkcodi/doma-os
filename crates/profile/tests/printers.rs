use doma_profile::{Activation, Computers, Profile, check_preferences, preference_changes};
use serde_json::json;

#[test]
fn printer_choices_are_live_and_each_queue_is_one_change() {
    let dir = tempfile::tempdir().unwrap();
    let mut profile = Profile::create(dir.path(), "Office", "1.0").unwrap();
    let queues = json!({
        "default":"Office.1",
        "queues":{
            "Office.1":{"name":"Office","place":"Hall","address":"ipps://office.local/ipp/print"},
            "Home":{"name":"Home","address":"usb://Brother/HL-2030?serial=abc","model":"Brother HL-2030"},
            "USB":{"name":"USB","address":"dnssd://XP%20(USB)._ipps._tcp.local/?uuid=1"}
        },
        "status-bars":{"Office.1":false}
    });
    check_preferences("printers", &queues).unwrap();
    let changes = preference_changes("printers", &json!({}), &queues, Computers::All);
    assert_eq!(changes.len(), 5);
    for change in changes {
        assert_eq!(profile.apply(&change).unwrap().activation, Activation::Live);
    }
    profile.save().unwrap();
    let read = Profile::load(dir.path(), None)
        .unwrap()
        .setup(None)
        .unwrap();
    assert_eq!(read.preferences("printers"), queues);
}

#[test]
fn printer_choices_refuse_credentials_other_backends_and_jobs() {
    for address in [
        "ipp://user:password@printer/ipp/print",
        "ipp://user%3Apass%40printer/ipp/print",
        "ipps://printer/ipp/print?token=secret",
        "usb://Printer/x?serial=12&password=secret",
        "file:///etc/passwd",
        "dnssd://printer._ipp._tcp.local/?uuid=abc#secret",
        "socket://",
    ] {
        assert!(
            check_preferences(
                "printers",
                &json!({"queues":{
                    "safe":{"name":"Printer","address":address}
                }})
            )
            .is_err(),
            "{address}"
        );
    }
    let queue = json!({"name":"Office","address":"ipp://office.local/ipp/print"});
    for bad in [
        json!({"queues":{"a":queue,"A":queue}}),
        json!({"queues":{"../queue":queue}}),
        json!({"default":".."}),
        json!({"queues":{"a":{"name":"Office","address":"ipp://office.local","jobs":[]}}}),
    ] {
        assert!(check_preferences("printers", &bad).is_err(), "{bad}");
    }
}
