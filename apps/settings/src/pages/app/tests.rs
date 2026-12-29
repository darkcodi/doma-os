use super::*;
use crate::testing::Bench;
use doma_permission_windows::fake::{Fake, pictures};
use doma_taskbar::installed::Places;

fn open(address: &str) -> (Bench, Fake) {
    let rights = Rights::Tabs;
    Trial {
        rights,
        ..Trial::default()
    }
    .choose();
    let fake = Fake::with(pictures(0));
    let folders = Folders {
        home: "/home/ana".into(),
        profile: "/home/ana/.config/doma".into(),
    };
    let faces = Faces::new(Places::default());
    let page = Properties::new(Arc::new(fake.clone()), faces, folders);
    let mut bench = Bench::start(
        crate::testing::Fake::new(),
        vec![Box::new(page)],
        None,
        &[address],
    );
    bench.settle();
    (bench, fake)
}

fn on(bench: &mut Bench, run: impl FnOnce(&mut Properties, &mut Cx<Msg>)) {
    bench.on::<Properties>(|page, _, cx| run(page, cx));
    bench.settle();
}

fn rows(bench: &Bench, app: &str) -> Vec<String> {
    let page: &Properties = bench.page();
    let one = |row: &Row| format!("{} | {}", row.what, row.answer());
    page.sheet(app).unwrap().rows().iter().map(one).collect()
}

#[test]
fn an_address_leads_to_an_app_and_a_tab() {
    assert_eq!(read_place("firefox"), Some(("firefox".into(), None)));
    assert_eq!(
        read_place("a%20b?programs"),
        Some(("a b".into(), Some(Tab::Programs)))
    );
    assert_eq!(read_place("%C3%B6?else"), Some(("ö".into(), None)));
    for bad in ["", "?internet", "a%", "a%zz", "a%0Ab", "%ff"] {
        assert_eq!(read_place(bad), None, "{bad}");
    }
}

#[test]
fn nothing_counts_before_apply() {
    let (mut bench, fake) = open("doma:settings/app/blender?internet");
    assert_eq!(
        rows(&bench, "blender"),
        [
            "*.ads.example.com | No",
            "*.blender.org | Yes",
            "github.com | Yes",
            "stats.example.com | No"
        ]
    );
    on(&mut bench, |page, _| {
        page.sheet_mut("blender").unwrap().typed = "*.example.org".into();
        page.add_address("blender", true);
    });
    let page: &Properties = bench.page();
    let sheet = page.sheet("blender").unwrap();
    assert!(sheet.is_changed());
    assert_eq!(sheet.row().unwrap().what, "*.example.org");
    assert!(fake.world().changed.is_empty());
    // An answer that arrives meanwhile takes nothing away.
    fake.tell();
    bench.settle();
    assert_eq!(rows(&bench, "blender").len(), 5);

    on(&mut bench, |page, cx| page.apply("blender", false, cx));
    assert_eq!(fake.world().changed.len(), 1);
    assert_eq!(fake.world().apps["blender"].addresses.len(), 5);
    let page: &Properties = bench.page();
    assert!(!page.sheet("blender").unwrap().is_changed());
}

#[test]
fn an_address_that_is_none_says_why() {
    let (mut bench, _) = open("doma:settings/app/blender?internet");
    on(&mut bench, |page, _| {
        page.sheet_mut("blender").unwrap().typed = "192.168.1.5".into();
        page.add_address("blender", true);
    });
    let page: &Properties = bench.page();
    let sheet = page.sheet("blender").unwrap();
    assert!(sheet.typed_problem.as_ref().unwrap().contains("at home"));
    assert!(!sheet.is_changed());
}

#[test]
fn ok_closes_and_a_refusal_stays() {
    let (mut bench, fake) = open("doma:settings/app/gimp");
    let level = Level::Yes;
    let kind = Kind::Camera;
    on(&mut bench, |page, cx| {
        page.change("gimp", Change::Level { kind, level }).unwrap();
        fake.world().refuse = Some("The disk is full.".into());
        page.apply("gimp", true, cx);
    });
    let page: &Properties = bench.page();
    let sheet = page.sheet("gimp").unwrap();
    assert_eq!(sheet.trouble.as_deref(), Some("The disk is full."));
    assert!(sheet.is_changed());
    on(&mut bench, |page, cx| page.apply("gimp", true, cx));
    let page: &Properties = bench.page();
    assert!(page.sheets().is_empty());
    assert_eq!(fake.world().apps["gimp"].level(kind), level);
    // Without a window, the page is over.
    assert_eq!(bench.frame.shown().count(), 0);
}

#[test]
fn a_restart_comes_before_the_window_closes() {
    let (mut bench, fake) = open("doma:settings/app/blender");
    fake.world().running.insert("blender".into());
    on(&mut bench, |page, cx| {
        page.change("blender", Change::Everything { on: true })
            .unwrap();
        page.apply("blender", true, cx);
    });
    let page: &Properties = bench.page();
    assert!(page.sheet("blender").unwrap().restart);
    on(&mut bench, |page, cx| {
        page.answer_restart("blender", true, cx)
    });
    let page: &Properties = bench.page();
    assert!(page.sheets().is_empty());
    assert_eq!(fake.world().restarted, ["blender"]);
}

#[test]
fn programs_without_an_answer_show_what_counts_for_them() {
    let (mut bench, _) = open("doma:settings/app/kdenlive?programs");
    let usual = ["bash | Yes", "ffmpeg | Yes", "firefox | No", "melt | Yes"];
    assert_eq!(rows(&bench, "kdenlive"), usual);
    on(&mut bench, |page, _| {
        let level = Level::Ask;
        page.change("kdenlive", Change::OwnPrograms { level })
            .unwrap();
        page.sheet_mut("kdenlive").unwrap().select(Some(1));
        page.answer_program("kdenlive", Level::No);
    });
    let asks = [
        "bash | Ask me",
        "ffmpeg | No",
        "firefox | No",
        "melt | Ask me",
    ];
    assert_eq!(rows(&bench, "kdenlive"), asks);
}

#[test]
fn what_was_changed_survives_a_new_control_panel() {
    let (mut bench, fake) = open("doma:settings/app/blender?folders");
    on(&mut bench, |page, _| {
        page.sheet_mut("blender").unwrap().select(Some(0));
        page.remove_row("blender");
    });
    let saved = bench.page::<Properties>().save();
    let folders = Folders {
        home: "/home/ana".into(),
        profile: "/".into(),
    };
    let faces = Faces::new(Places::default());
    let mut page = Properties::new(Arc::new(fake), faces, folders);
    page.restore(&saved);
    let mut again = Bench::of(page);
    again.settle();
    assert_eq!(rows(&again, "blender").len(), 3);
    let page: &Properties = again.page();
    let sheet = page.sheet("blender").unwrap();
    assert_eq!((sheet.tab, sheet.is_changed()), (Tab::Folders, true));
}
