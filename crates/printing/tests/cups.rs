//! The client against a made-up print service: good answers, slow ones, wrong ones and none.

use doma_printing::fake::{Device, FakeCups, Manners, PAPER, World};
use doma_printing::ipp::op;
use doma_printing::{
    Act, Cups, Found, Order, Paper, Sides, Stage, State, Trouble, address_of, words,
};
use std::time::Duration;

fn studio(world: World) -> (tempfile::TempDir, FakeCups, Cups) {
    let folder = tempfile::tempdir().unwrap();
    let socket = folder.path().join("cups.sock");
    let service = FakeCups::serve(&socket, world).unwrap();
    (folder, service, Cups::at(socket))
}

const HP: &str = "HP_LaserJet_Pro_M404";

#[tokio::test]
async fn a_look_has_everything_that_the_windows_show() {
    let (_folder, _service, cups) = studio(World::studio());
    let look = cups.look().await.unwrap();
    let names: Vec<&str> = look.printers.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(
        names,
        ["HP LaserJet Pro M404", "Brother HL-2030", "Canon TS5300"]
    );
    let hp = look.printer(HP).unwrap();
    assert!(hp.default && hp.both_sides == Some(true) && hp.color == Some(false));
    assert_eq!((hp.state, &hp.paper[..]), (State::Printing, &PAPER[..]));
    assert_eq!(words::does(&look, hp), "Printing page 2 of 5");
    assert_eq!(words::waiting(&look, hp).unwrap(), "1 document waits");
    assert_eq!(words::left(hp).unwrap(), "58% toner left");
    assert_eq!(words::paper(hp), "A4, A5, letter");
    let canon = look.printer("Canon_TS5300").unwrap();
    assert!(words::needs_somebody(&look, canon));
    assert_eq!(words::does(&look, canon), "Has no paper");
    let brother = look.printer("Brother_HL-2030").unwrap();
    assert!(words::is_on_usb(brother) && !words::is_on_usb(hp));
}

#[tokio::test]
async fn nothing_is_an_answer_too() {
    let (_folder, _service, cups) = studio(World::default());
    assert_eq!(cups.look().await.unwrap(), Default::default());
}

#[tokio::test]
async fn whatever_can_be_done_is_done() {
    let (_folder, service, cups) = studio(World::studio());
    let hp = || HP.to_owned();
    let stage = |number: i32| {
        let cups = cups.clone();
        async move { cups.document(number).await.unwrap().stage }
    };
    cups.act(&Act::Hold(1)).await.unwrap();
    assert_eq!(
        (stage(1).await, stage(2).await),
        (Stage::Held, Stage::Prints)
    );
    cups.act(&Act::Release(1)).await.unwrap();
    assert_eq!(stage(1).await, Stage::Waits);
    cups.act(&Act::StartAgain(2)).await.unwrap();
    cups.act(&Act::Cancel(2)).await.unwrap();
    assert_eq!(stage(2).await, Stage::Cancelled);
    assert_eq!(cups.act(&Act::Cancel(2)).await, Err(Trouble::Refused));
    cups.act(&Act::Pause(hp())).await.unwrap();
    let look = cups.look().await.unwrap();
    assert_eq!(look.printer(HP).unwrap().state, State::Paused);
    cups.act(&Act::GoOn(hp())).await.unwrap();
    cups.act(&Act::TestPage(hp())).await.unwrap();
    assert!(service.world().files[0].starts_with(b"%PDF-1.4"));
    cups.act(&Act::CancelAll(hp())).await.unwrap();
    let look = cups.look().await.unwrap();
    assert_eq!(look.of(HP).count(), 0);
    cups.act(&Act::MakeDefault("Canon_TS5300".into()))
        .await
        .unwrap();
    let (id, name, place) = (hp(), "Laser".into(), "Attic".into());
    cups.act(&Act::Describe { id, name, place }).await.unwrap();
    let look = cups.look().await.unwrap();
    let now = look.printer(HP).unwrap();
    assert_eq!((now.name.as_str(), now.place.as_str()), ("Laser", "Attic"));
    assert!(!now.default && !now.address.is_empty());
    cups.act(&Act::Remove(hp())).await.unwrap();
    assert!(cups.look().await.unwrap().printer(HP).is_none());
    assert_eq!(cups.act(&Act::Pause(hp())).await, Err(Trouble::NotFound));
}

#[tokio::test]
async fn printers_come_one_after_the_other_and_each_only_once() {
    let mut world = World::studio();
    world.devices.push(Device {
        address: "socket",
        id: "",
        name: "AppSocket",
        model: "Unknown",
        place: "",
    });
    let (_folder, _service, cups) = studio(world);
    let mut steps = Vec::new();
    let found = cups.find(1, |found| steps.push(found.len())).await.unwrap();
    assert!(steps.len() > 1 && steps.is_sorted(), "{steps:?}");
    let line = |found: &Found| (found.name.clone(), found.usb, found.needs_driver);
    let lines: Vec<_> = found.iter().map(line).collect();
    let is = |name: &str, usb, driver| (name.to_owned(), usb, driver);
    assert_eq!(
        lines,
        [
            is("Epson ET-2850", false, false),
            is("Xerox B230", true, false),
            is("Samsung ML-1640", true, true),
        ]
    );
}

#[tokio::test]
async fn a_printer_is_added_only_if_it_answers() {
    let (_folder, service, cups) = studio(World::studio());
    let address = address_of("printer.local").unwrap();
    assert_eq!(address, "ipp://printer.local/ipp/print");
    let id = cups.add(&address, "HP LaserJet/Pro #M404", "").await;
    assert_eq!(id.unwrap(), "HP_LaserJet_Pro_M404_2");
    let away = address_of("10.0.0.9").unwrap();
    service.world().away.push(away.clone());
    let answer = cups.add(&away, "Nobody", "").await;
    assert_eq!(answer, Err(Trouble::Unreachable));
    let answer = cups.add("socket://10.0.0.9", "Old", "").await;
    assert_eq!(answer, Err(Trouble::NeedsDriver));
    for wrong in ["", "a b", "ipp://", "x\"y", "ipp://a@b/", "\u{202E}x"] {
        assert_eq!(address_of(wrong), None, "{wrong}");
    }
}

#[tokio::test]
async fn a_printer_that_was_found_by_its_name_is_remembered_by_it() {
    let (_folder, _service, cups) = studio(World::studio());
    let address = "dnssd://Xerox%20B230%20%28USB%29._ipp._tcp.local/";
    let id = cups.add(address, "Xerox B230", "Attic").await.unwrap();
    let look = cups.look().await.unwrap();
    let added = look.printer(&id).unwrap();
    assert_eq!(added.address, address);
    assert_eq!(
        (added.name.as_str(), added.place.as_str()),
        ("Xerox B230", "Attic")
    );
    assert!(doma_printing::words::is_on_usb(added));
}

#[tokio::test]
async fn names_and_titles_of_strangers_are_harmless() {
    let mut world = World::studio();
    world.printers[0].name = format!("\u{202E}Evil\n{}", "x".repeat(5000));
    world.jobs[0].title = "\n\u{0}\t".into();
    world.printers[1].id = "../../x\ny".into();
    let (_folder, _service, cups) = studio(world);
    let look = cups.look().await.unwrap();
    assert_eq!(look.printers.len(), 2);
    let name = &look.printer(HP).unwrap().name;
    assert!(name.starts_with("Evil xxx") && name.chars().count() < 130);
    assert_eq!(look.documents[0].title, "Document without a name");
}

#[tokio::test]
async fn a_service_that_is_late_wrong_or_gone_is_told_apart() {
    let (folder, service, cups) = studio(World::studio());
    let cups = cups.patience(Duration::from_millis(400));
    for (manners, trouble) in [
        (Manners::Silent, Trouble::Late),
        (Manners::Babbles, Trouble::Unreadable),
        (Manners::BreaksOff, Trouble::Unreadable),
        (Manners::Refuses(0x0402), Trouble::NotAllowed),
        (Manners::Refuses(0x0507), Trouble::Refused),
    ] {
        service.world().manners = manners;
        assert_eq!(cups.look().await, Err(trouble), "{manners:?}");
        assert_eq!(cups.act(&Act::Cancel(1)).await, Err(trouble));
    }
    service.world().manners = Manners::Good;
    service.world().thinks = Duration::from_millis(50);
    assert!(cups.look().await.is_ok());
    std::fs::remove_file(folder.path().join("cups.sock")).unwrap();
    assert!(!cups.is_there());
    assert_eq!(cups.look().await, Err(Trouble::Gone));
}

/// However many programs of Doma ask for it, and however often, CUPS has one subscription of Doma.
#[tokio::test]
async fn changes_are_asked_for_once() {
    let (_folder, service, cups) = studio(World::studio());
    cups.subscribe().await.unwrap();
    cups.clone().subscribe().await.unwrap();
    assert_eq!(service.world().subscribed, 1);
    let asked = service.world().asked.clone();
    assert!(!asked.contains(&op::GET_PRINTERS));
}

#[tokio::test]
async fn a_printer_that_is_switched_off_has_no_keyword_for_it() {
    let (_folder, service, cups) = studio(World::quiet());
    service.wish("away brother");
    let does = async || {
        let look = cups.look().await.unwrap();
        words::does(&look, look.printer("Brother_HL-2030").unwrap())
    };
    // Nobody has noticed, as long as nothing is printed.
    assert_eq!(does().await, "Ready");
    service.wish("print brother 2 Notes");
    assert_eq!(does().await, "Doesn't answer");
    service.wish("well brother");
    service.wish("page brother");
    assert_eq!(does().await, "Printing page 2 of 2");
}

/// Whoever waits behind a long document isn't at fault, and neither is the printer.
#[tokio::test]
async fn only_a_printer_that_takes_long_to_connect_does_not_answer() {
    let (_folder, service, cups) = studio(World::quiet());
    service.wish("print hp 2 Notes");
    service.change(|world| world.printers[0].reasons = vec!["connecting-to-device".into()]);
    let does = async || {
        let look = cups.look().await.unwrap();
        words::does(&look, look.printer("HP_LaserJet_Pro_M404").unwrap())
    };
    let now = i32::try_from(jiff::Timestamp::now().as_second()).unwrap();
    // It came long ago, and it is its turn only now.
    service.change(|world| (world.jobs[0].since, world.jobs[0].begun) = (now - 3600, now));
    assert_eq!(does().await, "Printing");
    service.change(|world| world.jobs[0].begun = now - 120);
    assert_eq!(does().await, "Doesn't answer");
}

#[tokio::test]
async fn an_order_says_everything_that_somebody_chose() {
    let (_folder, service, cups) = studio(World::quiet());
    let look = cups.look().await.unwrap();
    let hp = look.printer(HP).unwrap();
    assert_eq!(hp.usual_paper, Some(Paper::A4));
    assert_eq!(hp.sheets[0], (Paper::A4, "iso_a4_210x297mm".to_owned()));
    // The smallest one that isn't 0: to the very edge, it only prints on request.
    assert_eq!(hp.edges, Some([300, 300, 420, 300]));
    let order = Order {
        printer: HP.into(),
        title: "Boat\u{202e} weekend\n.txt".into(),
        copies: 3,
        sides: Some(Sides::ShortEdge),
        without_colors: true,
        sheet: Some("iso_a4_210x297mm".into()),
    };
    let pages = b"%PDF-1.5 << /Type /Page >> << /Type /Page >>";
    let number = cups.print(&order, pages).await.unwrap();
    let document = cups.document(number).await.unwrap();
    assert_eq!(document.title, "Boat weekend .txt");
    assert_eq!((document.stage, document.pages), (Stage::Prints, Some(2)));
    {
        let world = service.world();
        let wanted = &world.orders[0];
        assert_eq!(world.files[0], pages);
        assert_eq!(wanted.number("copies"), Some(3));
        let words = ["sides", "print-color-mode", "media", "print-scaling"];
        assert_eq!(
            words.map(|name| wanted.text(name).unwrap()),
            [
                "two-sided-short-edge",
                "monochrome",
                "iso_a4_210x297mm",
                "none"
            ]
        );
    }
    // What the printer can't do isn't in there at all.
    let plain = Order {
        sides: None,
        without_colors: false,
        sheet: None,
        title: " \n".into(),
        ..order
    };
    let number = cups.print(&plain, pages).await.unwrap();
    assert_eq!(cups.document(number).await.unwrap().title, "Document");
    let world = service.world();
    let wanted = &world.orders[1];
    assert!(
        ["sides", "print-color-mode", "media"]
            .iter()
            .all(|name| wanted.get(name).is_none())
    );
}

#[tokio::test]
async fn a_printer_with_a_driver_is_added_only_if_the_driver_is_there() {
    let (_folder, service, cups) = studio(World::studio());
    let address = "usb://Samsung/ML-1640%20Series?serial=3";
    let add = |description| cups.add_with_driver(address, "Samsung ML-1640", "Study", description);
    assert_eq!(add("samsung/ml1640.ppd").await, Err(Trouble::Refused));
    service.wish("drivers splix");
    assert_eq!(add("samsung/nothing.ppd").await, Err(Trouble::Refused));
    let id = add("samsung/ml1640.ppd").await.unwrap();
    let look = cups.look().await.unwrap();
    let new = look.printer(&id).unwrap();
    assert_eq!(
        (new.model.as_str(), new.place.as_str(), new.with_driver),
        ("Samsung ML-1640", "Study", true)
    );
    assert_eq!(
        doma_printing::drivers::of_printer(new).unwrap().name(),
        "splix"
    );
}
