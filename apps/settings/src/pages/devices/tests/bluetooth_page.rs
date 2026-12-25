use std::sync::Arc;

use doma_platform::bluetooth::Ask as Question;
use doma_platform::bluetooth::Sort;

use super::system::{Computer, device};
use crate::page::Page;
use crate::pages::devices::Body;
use crate::pages::devices::bluetooth::{Ask, Bluetooth, LOOK_FOR, Near};
use crate::pages::devices::bluetooth_page::BluetoothPage;
use crate::testing::{Bench, Fake};

fn bench(computer: &Computer) -> Bench {
    let page = BluetoothPage::new(Arc::new(computer.clone()));
    let mut bench = Bench::new(Fake::new(), vec![Box::new(page)]);
    bench.settle();
    bench
}

fn act(bench: &mut Bench, run: impl FnOnce(&mut Bluetooth) -> Vec<Ask>) {
    bench.on::<BluetoothPage>(|page, _, cx| page.act(cx, run));
    bench.settle();
}

fn model(bench: &Bench) -> &Bluetooth {
    &bench.page::<BluetoothPage>().model
}

fn near(bench: &Bench) -> Near {
    model(bench).near().expect("the box Near you")
}

fn rows(bench: &Bench) -> Vec<(String, String)> {
    match model(bench).body() {
        Body::Rows(rows) => rows.into_iter().map(|row| (row.name, row.status)).collect(),
        Body::Words { text, .. } => panic!("{text}"),
    }
}

fn is_looking(computer: &Computer) -> bool {
    use doma_platform::bluetooth::Bluetooth as _;
    computer.bluetooth.state().borrow().looking
}

#[tokio::test]
async fn shows_the_devices() {
    let computer = Computer::new().await;
    let mut bench = bench(&computer);
    assert_eq!(
        rows(&bench),
        [
            ("Desk keyboard".into(), "Connected".into()),
            ("Studio speaker".into(), "Connected".into()),
            ("Gamepad".into(), "Not connected".into())
        ]
    );
    act(&mut bench, |page| page.toggle());
    assert_eq!(rows(&bench)[0].1, "Last seen today");
}

#[tokio::test]
async fn pairs_with_a_code_on_both_sides() {
    let computer = Computer::new().await;
    let mut bench = bench(&computer);
    act(&mut bench, Bluetooth::add);
    assert!(is_looking(&computer));
    let mut phone = device("55", "Ana's phone", Sort::Phone, Some(71));
    phone.ask = Some(Question::Same("493021".into()));
    computer.bluetooth.device(phone);
    bench.settle();
    assert_eq!(near(&bench).found[0].name, "Ana's phone");
    act(&mut bench, Bluetooth::pair);
    assert_eq!(near(&bench).text, "Does Ana's phone show the code 493 021?");
    act(&mut bench, Bluetooth::yes);
    assert_eq!(model(&bench).near(), None);
    assert!(rows(&bench).contains(&("Ana's phone".into(), "Connected".into())));
    assert!(!is_looking(&computer));
}

#[tokio::test]
async fn a_no_leaves_the_device_alone() {
    let computer = Computer::new().await;
    let mut bench = bench(&computer);
    act(&mut bench, Bluetooth::add);
    let mut phone = device("55", "Ana's phone", Sort::Phone, None);
    phone.ask = Some(Question::Same("493021".into()));
    computer.bluetooth.device(phone);
    bench.settle();
    act(&mut bench, Bluetooth::pair);
    act(&mut bench, Bluetooth::no);
    assert_eq!(near(&bench).found.len(), 1);
    assert_eq!(near(&bench).trouble, None);
    // It can be tried again at once, and then it works.
    act(&mut bench, Bluetooth::pair);
    act(&mut bench, Bluetooth::yes);
    assert_eq!(rows(&bench).len(), 4);
}

#[tokio::test]
async fn a_wrong_code_is_said() {
    let computer = Computer::new().await;
    let mut bench = bench(&computer);
    act(&mut bench, Bluetooth::add);
    let mut printer = device("55", "Old printer", Sort::Other, None);
    printer.ask = Some(Question::TypeHere);
    printer.code = "0000".into();
    computer.bluetooth.device(printer);
    bench.settle();
    act(&mut bench, Bluetooth::pair);
    act(&mut bench, |page| {
        page.type_code("1234");
        page.yes()
    });
    let trouble = near(&bench).trouble.expect("trouble");
    assert!(trouble.contains("Old printer"), "{trouble}");
}

#[tokio::test]
async fn leaving_the_page_stops_looking_and_pairing() {
    let computer = Computer::new().await;
    let mut bench = bench(&computer);
    act(&mut bench, Bluetooth::add);
    let mut phone = device("55", "Ana's phone", Sort::Phone, None);
    phone.ask = Some(Question::Same("493021".into()));
    computer.bluetooth.device(phone);
    bench.settle();
    act(&mut bench, Bluetooth::pair);
    bench.act(|frame, _| frame.close());
    bench.settle();
    assert!(!is_looking(&computer));
    assert_eq!(bench.running(), 0);
}

#[tokio::test]
async fn looking_ends_by_itself() {
    let computer = Computer::new().await;
    let mut bench = bench(&computer);
    act(&mut bench, Bluetooth::add);
    assert_eq!(bench.pass(), [LOOK_FOR]);
    assert_eq!(model(&bench).near(), None);
    assert!(!is_looking(&computer));
}

#[tokio::test]
async fn the_service_can_stop_and_start() {
    let computer = Computer::new().await;
    let mut bench = bench(&computer);
    computer.bluetooth.stop();
    bench.settle();
    let Body::Words { text, again } = model(&bench).body() else {
        panic!("rows")
    };
    assert!(text.starts_with("Bluetooth isn't available."), "{text}");
    assert!(again);
    computer.bluetooth.start();
    bench.settle();
    assert_eq!(rows(&bench).len(), 3);
}

#[tokio::test]
async fn remembers_when_a_device_was_there() {
    let computer = Computer::new().await;
    let mut bench = bench(&computer);
    act(&mut bench, |page| page.toggle());
    let saved = Page::save(bench.page::<BluetoothPage>());
    assert_eq!(saved["last-seen"]["22"], "2026-12-24");
    let mut again = BluetoothPage::new(Arc::new(computer.clone()));
    Page::restore(&mut again, &saved);
    assert_eq!(Page::save(&again), saved);
}
